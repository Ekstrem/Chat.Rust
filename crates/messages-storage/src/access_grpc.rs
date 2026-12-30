use std::{error::Error, fmt, time::Duration};

use async_trait::async_trait;
use messages_application::{AccessVerdict, AccessVerdictClient};
use tonic::{
    metadata::{Ascii, MetadataValue},
    transport::{Channel, ClientTlsConfig, Endpoint},
    Code, Request,
};

use crate::access_http::{bearer_header, deny, parse_base};

// Only generated RPC methods must return tonic::Status by value.
#[allow(clippy::result_large_err)]
mod wire {
    tonic::include_proto!("chat.access.v1");
}
use wire::{access_verdicts_client::AccessVerdictsClient, VerdictRequest};

const VERDICT_TIMEOUT: Duration = Duration::from_secs(10);
const MAX_VERDICT_BYTES: usize = 16 * 1024;

/// Opt-in adapter for the draft v1 AccessControl contract. It owns only a
/// gRPC channel and the machine credential, so it cannot fall back to HTTP.
#[derive(Clone)]
pub struct GrpcAccessVerdictClient {
    client: AccessVerdictsClient<Channel>,
    authorization: MetadataValue<Ascii>,
    timeout: Duration,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AccessGrpcConfigError {
    InvalidEndpoint,
    InvalidServiceToken,
    TlsInitialization,
}

impl fmt::Display for AccessGrpcConfigError {
    fn fmt(&self, out: &mut fmt::Formatter<'_>) -> fmt::Result {
        out.write_str(match self {
            Self::InvalidEndpoint => "access-control: gRPC endpoint must be an HTTP(S) origin",
            Self::InvalidServiceToken => "access-control: invalid gRPC machine bearer token",
            Self::TlsInitialization => "access-control: could not initialize gRPC TLS",
        })
    }
}

impl Error for AccessGrpcConfigError {}

impl GrpcAccessVerdictClient {
    /// Call inside the application's Tokio runtime. Dial lazily so dependency
    /// outages deny verdicts without preventing the Messages host from starting.
    pub fn new(origin: &str, service_token: &str) -> Result<Self, AccessGrpcConfigError> {
        Self::with_timeout(origin, service_token, VERDICT_TIMEOUT)
    }

    fn with_timeout(
        origin: &str,
        service_token: &str,
        timeout: Duration,
    ) -> Result<Self, AccessGrpcConfigError> {
        let origin = parse_base(origin).map_err(|_| AccessGrpcConfigError::InvalidEndpoint)?;
        if origin.path() != "/" {
            return Err(AccessGrpcConfigError::InvalidEndpoint);
        }
        let bearer =
            bearer_header(service_token).map_err(|_| AccessGrpcConfigError::InvalidServiceToken)?;
        let mut authorization = MetadataValue::try_from(bearer.as_bytes())
            .map_err(|_| AccessGrpcConfigError::InvalidServiceToken)?;
        authorization.set_sensitive(true);
        let mut endpoint = Endpoint::from_shared(origin.to_string())
            .map_err(|_| AccessGrpcConfigError::InvalidEndpoint)?
            .connect_timeout(timeout);
        if origin.scheme() == "https" {
            endpoint = endpoint
                .tls_config(ClientTlsConfig::new().with_native_roots())
                .map_err(|_| AccessGrpcConfigError::TlsInitialization)?;
        }
        let client = AccessVerdictsClient::new(endpoint.connect_lazy())
            .max_decoding_message_size(MAX_VERDICT_BYTES);
        Ok(Self {
            client,
            authorization,
            timeout,
        })
    }

    async fn ask(&self, write: bool, product: &str, role: &str, target: &str) -> AccessVerdict {
        let operation = if write { "CanWrite" } else { "CanRead" };
        let mut request = Request::new(VerdictRequest {
            product: product.to_owned(),
            role: role.to_owned(),
            target: target.to_owned(),
            // Same as the existing HTTP adapter: no trusted topic/counters
            // arrive at this port. Preserve absence and server defaults.
            ..Default::default()
        });
        request
            .metadata_mut()
            .insert("authorization", self.authorization.clone());
        request.set_timeout(self.timeout);
        let mut client = self.client.clone();
        let result = tokio::time::timeout(self.timeout, async {
            if write {
                client.can_write(request).await
            } else {
                client.can_read(request).await
            }
        })
        .await;
        let reply = match result {
            Ok(Ok(response)) => response.into_inner(),
            Err(_) => {
                tracing::warn!(
                    operation,
                    outcome = "deadline",
                    "AccessControl gRPC call failed"
                );
                return deny("access-control: gRPC timeout");
            }
            Ok(Err(status)) => {
                // Log only a bounded code, never a remote free-form message,
                // metadata, identities or credentials.
                let code = status.code();
                tracing::warn!(
                    operation,
                    ?code,
                    outcome = "rpc_error",
                    "AccessControl gRPC call failed"
                );
                let reason = if code == Code::DeadlineExceeded {
                    "access-control: gRPC timeout"
                } else {
                    "access-control: gRPC call failed"
                };
                return deny(reason);
            }
        };
        let Some(allowed) = reply.allowed else {
            tracing::warn!(
                operation,
                outcome = "invalid_reply",
                "AccessControl gRPC reply missing allowed"
            );
            return deny("access-control: invalid gRPC verdict");
        };
        tracing::debug!(
            operation,
            outcome = if allowed { "allow" } else { "policy_denial" },
            "AccessControl gRPC verdict"
        );
        let token = self
            .authorization
            .to_str()
            .expect("validated metadata")
            .strip_prefix("Bearer ")
            .expect("bearer metadata prefix");
        AccessVerdict {
            allowed,
            reason: reply
                .reason
                .unwrap_or_default()
                .replace(token, "[redacted]"),
            escalation_role: reply.escalation_role.filter(|value| !value.contains(token)),
        }
    }
}

#[async_trait]
impl AccessVerdictClient for GrpcAccessVerdictClient {
    async fn can_read(&self, product: &str, role: &str, target: &str) -> AccessVerdict {
        self.ask(false, product, role, target).await
    }

    async fn can_write(&self, product: &str, role: &str, target: &str) -> AccessVerdict {
        self.ask(true, product, role, target).await
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use tokio::net::TcpListener;
    use tokio_stream::wrappers::TcpListenerStream;
    use tonic::{transport::Server, Response, Status};
    use wire::{
        access_verdicts_server::{AccessVerdicts, AccessVerdictsServer},
        VerdictReply,
    };

    const TOKEN: &str = "fixture.bearer.token";

    struct Peer;

    #[async_trait]
    impl AccessVerdicts for Peer {
        async fn can_read(
            &self,
            request: Request<VerdictRequest>,
        ) -> Result<Response<VerdictReply>, Status> {
            let request = check_wire(request);
            match request.target.as_str() {
                "omitted" => Ok(Response::new(VerdictReply::default())),
                "identity" => Err(Status::unauthenticated(TOKEN)),
                "scope" => Err(Status::permission_denied(TOKEN)),
                "slow" => {
                    tokio::time::sleep(Duration::from_secs(5)).await;
                    Ok(Response::new(reply(true, "too late")))
                }
                "oversized" => Ok(Response::new(reply(true, &"x".repeat(MAX_VERDICT_BYTES)))),
                _ => Ok(Response::new(reply(true, "allowed"))),
            }
        }

        async fn can_write(
            &self,
            request: Request<VerdictRequest>,
        ) -> Result<Response<VerdictReply>, Status> {
            let request = check_wire(request);
            assert_eq!(request.target, "@DO@Peer");
            Ok(Response::new(VerdictReply {
                escalation_role: Some("@LM".into()),
                ..reply(false, "policy denied")
            }))
        }
    }

    fn reply(allowed: bool, reason: &str) -> VerdictReply {
        VerdictReply {
            allowed: Some(allowed),
            reason: Some(reason.into()),
            escalation_role: None,
        }
    }

    fn check_wire(request: Request<VerdictRequest>) -> VerdictRequest {
        assert_eq!(
            request.metadata().get("authorization").unwrap(),
            format!("Bearer {TOKEN}").as_str()
        );
        assert!(request.metadata().contains_key("grpc-timeout"));
        let body = request.into_inner();
        assert_eq!(body.product, "Chat");
        assert_eq!(body.role, "@BE");
        assert_eq!(
            (
                body.topic_kind,
                body.topic_id.as_deref(),
                body.topic_product.as_deref()
            ),
            (None, None, None)
        );
        assert_eq!(
            (body.current_hour_count, body.current_window_count, body.now),
            (0, 0, 0)
        );
        body
    }

    #[tokio::test]
    async fn uses_both_rpcs_and_fails_closed_over_real_h2() {
        let socket = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let base = format!("http://{}", socket.local_addr().unwrap());
        let (stop, closed) = tokio::sync::oneshot::channel();
        let peer = tokio::spawn(async move {
            Server::builder()
                .add_service(AccessVerdictsServer::new(Peer))
                .serve_with_incoming_shutdown(TcpListenerStream::new(socket), async {
                    let _ = closed.await;
                })
                .await
                .unwrap();
        });
        let client =
            GrpcAccessVerdictClient::with_timeout(&base, TOKEN, Duration::from_secs(1)).unwrap();
        assert!(client.can_read("Chat", "@BE", "Peer").await.allowed);
        let denied = client.can_write("Chat", "@BE", "@DO@Peer").await;
        assert!(!denied.allowed);
        assert_eq!(denied.reason, "policy denied");
        assert_eq!(denied.escalation_role.as_deref(), Some("@LM"));
        assert_eq!(
            client.can_read("Chat", "@BE", "omitted").await.reason,
            "access-control: invalid gRPC verdict"
        );
        for target in ["identity", "scope", "oversized", "slow"] {
            let error = client.can_read("Chat", "@BE", target).await;
            assert!(!error.allowed);
            assert!(error.reason.starts_with("access-control: gRPC"));
            assert!(!error.reason.contains(TOKEN));
            assert!(error.escalation_role.is_none());
        }
        stop.send(()).unwrap();
        peer.await.unwrap();
        let error = client.can_read("Chat", "@BE", "Peer").await;
        assert!(!error.allowed);
        assert!(error.reason.starts_with("access-control: gRPC"));
    }

    #[test]
    fn rejects_credentials_prefix_and_malformed_bearer_without_echoing_them() {
        assert_eq!(
            GrpcAccessVerdictClient::new("https://user:secret@example.invalid", TOKEN).err(),
            Some(AccessGrpcConfigError::InvalidEndpoint)
        );
        assert_eq!(
            GrpcAccessVerdictClient::new("https://example.invalid/path", TOKEN).err(),
            Some(AccessGrpcConfigError::InvalidEndpoint)
        );
        assert_eq!(
            GrpcAccessVerdictClient::new("https://example.invalid", "a b").err(),
            Some(AccessGrpcConfigError::InvalidServiceToken)
        );
    }
}
