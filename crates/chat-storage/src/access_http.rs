use std::{error::Error, fmt, time::Duration};

use async_trait::async_trait;
use chat_application::{AccessVerdict, AccessVerdictClient};
use dtf_crosscutting::{HttpClient, HttpClientConfig};
use reqwest::{
    header::{HeaderValue, ACCEPT, AUTHORIZATION},
    Url,
};
use serde::Deserialize;

const VERDICT_TIMEOUT: Duration = Duration::from_secs(10);
const MAX_VERDICT_BYTES: usize = 16 * 1024;
const INVALID_VERDICT: &str = "access-control: некорректный вердикт";
const UNAVAILABLE: &str = "access-control: сервис недоступен";

/// HTTP implementation of Messages' verdict port. The bearer is configured by
/// the composition root and never sourced from the incoming user request.
pub struct HttpAccessVerdictClient {
    client: HttpClient,
    read_url: Url,
    write_url: Url,
    authorization: HeaderValue,
}

/// Restricted startup errors; no configured URLs, secrets or transport causes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AccessHttpConfigError {
    InvalidBaseUrl,
    InvalidServiceToken,
    ClientInitialization,
}

impl fmt::Display for AccessHttpConfigError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(match self {
            Self::InvalidBaseUrl => "access-control: требуется корректный HTTP(S) base URL без учётных данных, query или fragment",
            Self::InvalidServiceToken => "access-control: требуется корректный машинный bearer token",
            Self::ClientInitialization => "access-control: не удалось создать HTTP-клиент",
        })
    }
}

impl Error for AccessHttpConfigError {}

impl HttpAccessVerdictClient {
    pub fn new(base_url: &str, service_token: &str) -> Result<Self, AccessHttpConfigError> {
        let base = parse_base(base_url)?;
        let mut read_url = base.clone();
        let mut write_url = base;
        for (endpoint, operation) in [(&mut read_url, "can-read"), (&mut write_url, "can-write")] {
            endpoint
                .path_segments_mut()
                .map_err(|()| AccessHttpConfigError::InvalidBaseUrl)?
                .pop_if_empty()
                .extend(["access", operation]);
        }

        let mut authorization = bearer_header(service_token)?;
        authorization.set_sensitive(true);
        let client =
            HttpClient::new(HttpClientConfig::new("chat-messages").with_timeout(VERDICT_TIMEOUT))
                .map_err(|_| AccessHttpConfigError::ClientInitialization)?;
        Ok(Self {
            client,
            read_url,
            write_url,
            authorization,
        })
    }

    async fn ask(
        &self,
        mut endpoint: Url,
        product: &str,
        role: &str,
        target: &str,
    ) -> AccessVerdict {
        endpoint.query_pairs_mut().extend_pairs([
            ("product", product),
            ("role", role),
            ("target", target),
        ]);
        let mut response = match self
            .client
            .get(endpoint.clone())
            .header(ACCEPT, "application/json")
            .header(AUTHORIZATION, self.authorization.clone())
            .send()
            .await
        {
            Ok(response) => response,
            Err(_) => return deny(UNAVAILABLE),
        };
        // The DTF client's redirect policy is not configurable. Only accept
        // decisions from the exact URL this adapter asked, not a redirect target.
        if response.url() != &endpoint {
            return deny(INVALID_VERDICT);
        }
        if !response.status().is_success() {
            return deny(format!(
                "access-control: HTTP {}",
                response.status().as_u16()
            ));
        }
        if response
            .content_length()
            .is_some_and(|length| length > MAX_VERDICT_BYTES as u64)
        {
            return deny(INVALID_VERDICT);
        }
        let mut body = Vec::new();
        loop {
            match response.chunk().await {
                Ok(Some(chunk)) if chunk.len() <= MAX_VERDICT_BYTES - body.len() => {
                    body.extend_from_slice(&chunk)
                }
                Ok(Some(_)) => return deny(INVALID_VERDICT),
                Ok(None) => break,
                Err(_) => return deny(UNAVAILABLE),
            }
        }
        let Ok(verdict) = serde_json::from_slice::<WireVerdict>(&body) else {
            return deny(INVALID_VERDICT);
        };
        let token = self
            .authorization
            .to_str()
            .expect("validated bearer header")
            .strip_prefix("Bearer ")
            .expect("bearer header prefix");
        AccessVerdict {
            allowed: verdict.allowed,
            reason: verdict
                .reason
                .unwrap_or_default()
                .replace(token, "[redacted]"),
            escalation_role: verdict.escalation_role.filter(|role| !role.contains(token)),
        }
    }
}

#[async_trait]
impl AccessVerdictClient for HttpAccessVerdictClient {
    async fn can_read(&self, product: &str, role: &str, target: &str) -> AccessVerdict {
        self.ask(self.read_url.clone(), product, role, target).await
    }

    async fn can_write(&self, product: &str, role: &str, target: &str) -> AccessVerdict {
        self.ask(self.write_url.clone(), product, role, target)
            .await
    }
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct WireVerdict {
    allowed: bool,
    reason: Option<String>,
    escalation_role: Option<String>,
}

pub(crate) fn parse_base(input: &str) -> Result<Url, AccessHttpConfigError> {
    let input = input.trim();
    // Reject even empty user info and missing authority before URL normalization.
    let authority = input
        .split_once("://")
        .and_then(|(_, rest)| rest.split(['/', '?', '#']).next())
        .ok_or(AccessHttpConfigError::InvalidBaseUrl)?;
    if authority.is_empty()
        || authority.contains('@')
        || input
            .chars()
            .any(|character| character.is_control() || character == '\\')
    {
        return Err(AccessHttpConfigError::InvalidBaseUrl);
    }
    let url = Url::parse(input).map_err(|_| AccessHttpConfigError::InvalidBaseUrl)?;
    if !matches!(url.scheme(), "http" | "https")
        || url.host_str().is_none()
        || !url.username().is_empty()
        || url.password().is_some()
        || url.query().is_some()
        || url.fragment().is_some()
    {
        return Err(AccessHttpConfigError::InvalidBaseUrl);
    }
    Ok(url)
}

pub(crate) fn bearer_header(service_token: &str) -> Result<HeaderValue, AccessHttpConfigError> {
    // RFC 6750 b64token; the caller provides the raw token, not a header value.
    let token = service_token.trim_end_matches('=');
    if token.is_empty()
        || !token.bytes().all(|byte| {
            byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'.' | b'_' | b'~' | b'+' | b'/')
        })
    {
        return Err(AccessHttpConfigError::InvalidServiceToken);
    }
    HeaderValue::from_str(&format!("Bearer {service_token}"))
        .map_err(|_| AccessHttpConfigError::InvalidServiceToken)
}

pub(crate) fn deny(reason: impl Into<String>) -> AccessVerdict {
    AccessVerdict {
        allowed: false,
        reason: reason.into(),
        escalation_role: None,
    }
}

#[cfg(test)]
mod tests {
    use axum::{
        extract::{Path, Query},
        http::{header, HeaderMap, Method, StatusCode},
        response::{IntoResponse, Redirect, Response},
        routing::get,
        Router,
    };
    use tokio::{net::TcpListener, task::JoinHandle};

    use super::*;

    const TOKEN: &str = "fixture-service-token.ABC-1";
    const PRODUCT: &str = "Chat & Тест";
    const ROLE: &str = "@Role+2";
    const READ_TARGET: &str = "News+Ops & Root";
    const WRITE_TARGET: &str = "@DÓ@Space & Ops/#?";

    #[derive(Deserialize)]
    struct VerdictQuery {
        product: String,
        role: String,
        target: String,
    }

    struct Loopback {
        base_url: String,
        task: JoinHandle<()>,
    }

    impl Loopback {
        async fn start() -> Self {
            let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
            // No trailing slash: the configured /prefix directory must still be retained.
            let base_url = format!("http://{}/prefix", listener.local_addr().unwrap());
            let router = Router::new()
                .route("/prefix/access/{operation}", get(mock_verdict))
                .route("/unsolicited", get(|| async { r#"{"allowed":true}"# }));
            let task = tokio::spawn(async move { axum::serve(listener, router).await.unwrap() });
            Self { base_url, task }
        }

        fn client(&self) -> HttpAccessVerdictClient {
            HttpAccessVerdictClient::new(&self.base_url, TOKEN).unwrap()
        }
    }

    impl Drop for Loopback {
        fn drop(&mut self) {
            self.task.abort();
        }
    }

    async fn mock_verdict(
        Path(operation): Path<String>,
        Query(query): Query<VerdictQuery>,
        method: Method,
        headers: HeaderMap,
    ) -> Response {
        assert_eq!(method, Method::GET);
        assert_eq!(query.product, PRODUCT);
        assert_eq!(query.role, ROLE);
        assert_eq!(
            headers[header::AUTHORIZATION].to_str().unwrap(),
            format!("Bearer {TOKEN}")
        );
        assert_eq!(headers[header::ACCEPT], "application/json");
        assert!(!headers.contains_key(header::COOKIE));
        let output =
            match query.target.as_str() {
                READ_TARGET => {
                    assert_eq!(operation, "can-read");
                    r#"{"allowed":true,"reason":"permitted"}"#
                }
                WRITE_TARGET => {
                    assert_eq!(operation, "can-write");
                    r#"{"allowed":false,"reason":"write denied","escalationRole":"@LM"}"#
                }
                "missing" => r#"{"reason":"must not grant"}"#,
                "invalid" => r#"{"allowed":"true"}"#,
                "invalid-json" => r#"{"allowed":true,"reason":"#,
                "duplicate" => r#"{"allowed":true,"allowed":false}"#,
                "empty-body" => return StatusCode::NO_CONTENT.into_response(),
                "non-success" => {
                    return (StatusCode::SERVICE_UNAVAILABLE, r#"{"allowed":true}"#).into_response()
                }
                "oversized" => {
                    return (
                        StatusCode::OK,
                        [(header::CONTENT_TYPE, "application/json")],
                        format!(
                            "{{\"allowed\":true,\"reason\":\"{}\"}}",
                            "x".repeat(MAX_VERDICT_BYTES)
                        ),
                    )
                        .into_response();
                }
                "redirect" => return Redirect::temporary("/unsolicited").into_response(),
                "echo" => return (
                    StatusCode::OK,
                    format!(
                        r#"{{"allowed":false,"reason":"echo {TOKEN}","escalationRole":"{TOKEN}"}}"#
                    ),
                )
                    .into_response(),
                _ => panic!("unexpected mock target"),
            };
        ([(header::CONTENT_TYPE, "application/json")], output).into_response()
    }

    #[tokio::test]
    async fn uses_configured_prefix_machine_bearer_and_decoded_query_values() {
        let server = Loopback::start().await;
        let client = server.client();
        assert_eq!(
            client.can_read(PRODUCT, ROLE, READ_TARGET).await,
            AccessVerdict {
                allowed: true,
                reason: "permitted".into(),
                escalation_role: None,
            }
        );
        assert_eq!(
            client.can_write(PRODUCT, ROLE, WRITE_TARGET).await,
            AccessVerdict {
                allowed: false,
                reason: "write denied".into(),
                escalation_role: Some("@LM".into()),
            }
        );
    }

    #[tokio::test]
    async fn fails_closed_on_invalid_or_oversized_verdict_and_unexpected_status() {
        let server = Loopback::start().await;
        let client = server.client();
        for target in [
            "missing",
            "invalid",
            "invalid-json",
            "duplicate",
            "empty-body",
            "oversized",
            "redirect",
        ] {
            assert_eq!(
                client.can_write(PRODUCT, ROLE, target).await,
                deny(INVALID_VERDICT),
                "{target}"
            );
        }
        assert_eq!(
            client.can_read(PRODUCT, ROLE, "non-success").await,
            deny("access-control: HTTP 503")
        );
        assert_eq!(
            client.can_read(PRODUCT, ROLE, "echo").await,
            deny("echo [redacted]")
        );
    }

    #[tokio::test]
    async fn unavailable_service_returns_safe_denial() {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let peer = tokio::spawn(async move {
            let (socket, _) = listener.accept().await.unwrap();
            drop(socket);
        });
        let client = HttpAccessVerdictClient::new(&format!("http://{addr}"), TOKEN).unwrap();
        assert_eq!(
            client.can_read(PRODUCT, ROLE, READ_TARGET).await,
            deny(UNAVAILABLE)
        );
        peer.abort();
    }

    #[test]
    fn rejects_invalid_endpoint_or_bearer_without_echoing_configuration() {
        for base_url in [
            "",
            "//127.0.0.1",
            "http:///localhost",
            "file:///tmp",
            "http://sensitive:secret@localhost/",
            "https://@localhost/",
            "http://localhost/?secret=1",
            "http://localhost/#secret",
        ] {
            assert_eq!(
                HttpAccessVerdictClient::new(base_url, TOKEN).err(),
                Some(AccessHttpConfigError::InvalidBaseUrl)
            );
        }
        for token in [
            "",
            " ",
            "Bearer token",
            "tok\r\nAuthorization: value",
            "ab=c",
            "=",
            "токен",
        ] {
            let error = HttpAccessVerdictClient::new("http://localhost/", token).err();
            assert_eq!(error, Some(AccessHttpConfigError::InvalidServiceToken));
        }
    }
}
