use std::{error::Error, fmt, time::Duration};

use agents_application::{RecipientAccess, RecipientAccessOutcome};
use async_trait::async_trait;
use reqwest::{
    header::{HeaderValue, ACCEPT, AUTHORIZATION},
    redirect::Policy,
    StatusCode, Url,
};
use serde::Deserialize;

const REQUEST_TIMEOUT: Duration = Duration::from_secs(4);
const MAX_VERDICT_BYTES: usize = 16 * 1024;
const CONSISTENCY_HEADER: &str = "x-chat-recipient-consistency";
const CONSISTENCY_VALUE: &str = "projected";

pub struct HttpRecipientAccessClient {
    client: reqwest::Client,
    endpoint: Url,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RecipientAccessConfigError {
    InvalidBaseUrl,
    ClientInitialization,
}

impl fmt::Display for RecipientAccessConfigError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(match self {
            Self::InvalidBaseUrl => {
                "access-control: expected HTTP(S) base URL without credentials, query or fragment"
            }
            Self::ClientInitialization => "access-control: HTTP client initialization failed",
        })
    }
}

impl Error for RecipientAccessConfigError {}

impl HttpRecipientAccessClient {
    pub fn new(base_url: &str) -> Result<Self, RecipientAccessConfigError> {
        Self::with_timeout(base_url, REQUEST_TIMEOUT)
    }

    pub fn with_timeout(
        base_url: &str,
        timeout: Duration,
    ) -> Result<Self, RecipientAccessConfigError> {
        let mut endpoint = parse_base(base_url)?;
        endpoint
            .path_segments_mut()
            .map_err(|()| RecipientAccessConfigError::InvalidBaseUrl)?
            .pop_if_empty()
            .extend(["access", "can-write"]);
        let client = reqwest::Client::builder()
            .redirect(Policy::none())
            .timeout(timeout)
            .user_agent(concat!("chat-agents/", env!("CARGO_PKG_VERSION")))
            .build()
            .map_err(|_| RecipientAccessConfigError::ClientInitialization)?;
        Ok(Self { client, endpoint })
    }
}

#[async_trait]
impl RecipientAccess for HttpRecipientAccessClient {
    async fn can_write(
        &self,
        sender_product: &str,
        sender_role: &str,
        target: &str,
        bearer: &str,
    ) -> RecipientAccessOutcome {
        let mut endpoint = self.endpoint.clone();
        endpoint.query_pairs_mut().extend_pairs([
            ("product", sender_product),
            ("role", sender_role),
            ("target", target),
            ("consistency", "recipient-preflight"),
        ]);
        let mut authorization = match HeaderValue::from_str(&format!("Bearer {bearer}")) {
            Ok(value) => value,
            Err(_) => return RecipientAccessOutcome::Unavailable,
        };
        authorization.set_sensitive(true);
        let mut response = match self
            .client
            .get(endpoint)
            .header(ACCEPT, "application/json")
            .header(AUTHORIZATION, authorization)
            .send()
            .await
        {
            Ok(response) => response,
            Err(_) => return RecipientAccessOutcome::Unavailable,
        };
        if response.status() != StatusCode::OK || !has_projected_marker(response.headers()) {
            return RecipientAccessOutcome::Unavailable;
        }
        if response
            .content_length()
            .is_some_and(|length| length > MAX_VERDICT_BYTES as u64)
        {
            return RecipientAccessOutcome::Unavailable;
        }
        let mut body = Vec::new();
        loop {
            match response.chunk().await {
                Ok(Some(chunk)) if chunk.len() <= MAX_VERDICT_BYTES - body.len() => {
                    body.extend_from_slice(&chunk)
                }
                Ok(Some(_)) | Err(_) => return RecipientAccessOutcome::Unavailable,
                Ok(None) => break,
            }
        }
        match serde_json::from_slice::<WireVerdict>(&body) {
            Ok(verdict) if verdict.allowed => RecipientAccessOutcome::Allowed,
            Ok(_) => RecipientAccessOutcome::Denied,
            Err(_) => RecipientAccessOutcome::Unavailable,
        }
    }
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct WireVerdict {
    allowed: bool,
    #[serde(default)]
    #[allow(dead_code)]
    reason: Option<String>,
    #[serde(default)]
    #[allow(dead_code)]
    escalation_role: Option<String>,
}

fn has_projected_marker(headers: &reqwest::header::HeaderMap) -> bool {
    let mut values = headers.get_all(CONSISTENCY_HEADER).iter();
    let Some(value) = values.next() else {
        return false;
    };
    values.next().is_none() && value.as_bytes() == CONSISTENCY_VALUE.as_bytes()
}

fn parse_base(input: &str) -> Result<Url, RecipientAccessConfigError> {
    let input = input.trim();
    let authority = input
        .split_once("://")
        .and_then(|(_, rest)| rest.split(['/', '?', '#']).next())
        .ok_or(RecipientAccessConfigError::InvalidBaseUrl)?;
    if authority.is_empty()
        || authority.contains('@')
        || input
            .chars()
            .any(|character| character.is_control() || character == '\\')
    {
        return Err(RecipientAccessConfigError::InvalidBaseUrl);
    }
    let url = Url::parse(input).map_err(|_| RecipientAccessConfigError::InvalidBaseUrl)?;
    if !matches!(url.scheme(), "http" | "https")
        || url.host_str().is_none()
        || !url.username().is_empty()
        || url.password().is_some()
        || url.query().is_some()
        || url.fragment().is_some()
    {
        return Err(RecipientAccessConfigError::InvalidBaseUrl);
    }
    Ok(url)
}

#[cfg(test)]
mod tests {
    use axum::{
        extract::Query,
        http::{header, HeaderMap, StatusCode as AxumStatusCode},
        response::{IntoResponse, Redirect, Response},
        routing::get,
        Router,
    };
    use serde_json::json;
    use tokio::{net::TcpListener, task::JoinHandle};

    use super::*;

    const TOKEN: &str = "sender.jwt-token";

    #[derive(Deserialize)]
    struct VerdictQuery {
        product: String,
        role: String,
        target: String,
        consistency: String,
    }

    struct Loopback {
        base_url: String,
        task: JoinHandle<()>,
    }

    impl Loopback {
        async fn start() -> Self {
            let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
            let base_url = format!("http://{}/prefix", listener.local_addr().unwrap());
            let app = Router::new()
                .route("/prefix/access/can-write", get(mock_verdict))
                .route("/unsolicited", get(|| async { r#"{"allowed":true}"# }));
            let task = tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
            Self { base_url, task }
        }

        fn client(&self) -> HttpRecipientAccessClient {
            HttpRecipientAccessClient::with_timeout(&self.base_url, Duration::from_millis(100))
                .unwrap()
        }
    }

    impl Drop for Loopback {
        fn drop(&mut self) {
            self.task.abort();
        }
    }

    // A deliberately branchy fake endpoint: every arm is a distinct wire shape.
    #[allow(clippy::needless_return)]
    async fn mock_verdict(Query(query): Query<VerdictQuery>, headers: HeaderMap) -> Response {
        assert_eq!(query.product, "XDiary");
        assert_eq!(query.role, "@BE");
        assert_eq!(query.consistency, "recipient-preflight");
        assert_eq!(
            headers[header::AUTHORIZATION].to_str().unwrap(),
            format!("Bearer {TOKEN}")
        );
        assert_eq!(headers[header::ACCEPT], "application/json");
        assert!(!headers.contains_key(header::COOKIE));
        let marker = [(CONSISTENCY_HEADER, CONSISTENCY_VALUE)];
        match query.target.as_str() {
            "allow" => {
                return (marker, json!({"allowed":true,"reason":"ok"}).to_string()).into_response()
            }
            "deny" => {
                return (
                    marker,
                    json!({"allowed":false,"reason":"denied"}).to_string(),
                )
                    .into_response()
            }
            "bad-request" => return AxumStatusCode::BAD_REQUEST.into_response(),
            "unauthorized" => return AxumStatusCode::UNAUTHORIZED.into_response(),
            "forbidden" => return AxumStatusCode::FORBIDDEN.into_response(),
            "server-error" => return AxumStatusCode::INTERNAL_SERVER_ERROR.into_response(),
            "redirect" => return Redirect::temporary("/unsolicited").into_response(),
            "missing-marker" => return r#"{"allowed":true}"#.into_response(),
            "wrong-marker" => {
                return ([(CONSISTENCY_HEADER, "eventual")], r#"{"allowed":true}"#).into_response()
            }
            "empty" => return (marker, AxumStatusCode::OK).into_response(),
            "malformed" => return (marker, r#"{"allowed":"#).into_response(),
            "missing-allowed" => return (marker, r#"{"reason":"missing"}"#).into_response(),
            "string-allowed" => return (marker, r#"{"allowed":"true"}"#).into_response(),
            "duplicate-allowed" => {
                return (marker, r#"{"allowed":true,"allowed":false}"#).into_response()
            }
            "unknown-field" => return (marker, r#"{"allowed":true,"extra":true}"#).into_response(),
            "oversized" => {
                return (
                    marker,
                    format!(
                        "{{\"allowed\":true,\"reason\":\"{}\"}}",
                        "x".repeat(MAX_VERDICT_BYTES)
                    ),
                )
                    .into_response()
            }
            "timeout" => {
                tokio::time::sleep(Duration::from_millis(250)).await;
                return (marker, r#"{"allowed":true}"#).into_response();
            }
            _ => panic!("unexpected target"),
        }
    }

    #[tokio::test]
    async fn access_client_distinguishes_only_well_formed_allow_and_deny() {
        let server = Loopback::start().await;
        let client = server.client();
        assert_eq!(
            client.can_write("XDiary", "@BE", "allow", TOKEN).await,
            RecipientAccessOutcome::Allowed
        );
        assert_eq!(
            client.can_write("XDiary", "@BE", "deny", TOKEN).await,
            RecipientAccessOutcome::Denied
        );
    }

    #[tokio::test]
    async fn access_client_maps_dependency_and_protocol_failures_to_unavailable() {
        let server = Loopback::start().await;
        let client = server.client();
        for target in [
            "bad-request",
            "unauthorized",
            "forbidden",
            "server-error",
            "redirect",
            "missing-marker",
            "wrong-marker",
            "empty",
            "malformed",
            "missing-allowed",
            "string-allowed",
            "duplicate-allowed",
            "unknown-field",
            "oversized",
            "timeout",
        ] {
            assert_eq!(
                client.can_write("XDiary", "@BE", target, TOKEN).await,
                RecipientAccessOutcome::Unavailable,
                "{target}"
            );
        }
    }

    #[tokio::test]
    async fn access_client_maps_transport_failure_to_unavailable() {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let address = listener.local_addr().unwrap();
        drop(listener);
        let client = HttpRecipientAccessClient::with_timeout(
            &format!("http://{address}"),
            Duration::from_millis(50),
        )
        .unwrap();
        assert_eq!(
            client.can_write("XDiary", "@BE", "allow", TOKEN).await,
            RecipientAccessOutcome::Unavailable
        );
    }

    #[test]
    fn access_client_rejects_unsafe_or_ambiguous_base_urls() {
        for base_url in [
            "",
            "//127.0.0.1",
            "http:///localhost",
            "file:///tmp",
            "http://sensitive:secret@localhost/",
            "https://@localhost/",
            "http://localhost/?secret=1",
            "http://localhost/#secret",
            "http://localhost\\evil",
        ] {
            assert_eq!(
                HttpRecipientAccessClient::new(base_url).err(),
                Some(RecipientAccessConfigError::InvalidBaseUrl),
                "{base_url}"
            );
        }
    }
}
