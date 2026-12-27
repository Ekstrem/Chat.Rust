#![allow(clippy::result_large_err)]

use std::time::Duration;

use agents_application::AgentServices;
use axum::http::{header::AUTHORIZATION, HeaderMap, HeaderValue};
use tokio_stream::wrappers::TcpListenerStream;
use tonic::{metadata::MetadataMap, transport::Server, Request, Response, Status};

use crate::AgentsAuth;

pub mod chat_agents_v1 {
    tonic::include_proto!("chat.agents.v1");
}

use chat_agents_v1::{
    agents_query_service_server::{AgentsQueryService, AgentsQueryServiceServer},
    CurrentSessionRequest, SessionView,
};

#[derive(Clone)]
pub struct AgentsQueryServiceImpl {
    services: AgentServices,
    auth: AgentsAuth,
}

impl AgentsQueryServiceImpl {
    pub fn new(services: AgentServices, auth: AgentsAuth) -> Self {
        Self { services, auth }
    }

    fn authenticate(&self, metadata: &MetadataMap) -> Result<(), Status> {
        let mut values = metadata.get_all("authorization").iter();
        let Some(value) = values.next() else {
            return Err(Status::unauthenticated("service JWT required"));
        };
        if values.next().is_some() {
            return Err(Status::unauthenticated("multiple bearer credentials"));
        }
        let value = value
            .to_str()
            .map_err(|_| Status::unauthenticated("invalid bearer"))?;
        let mut headers = HeaderMap::new();
        headers.insert(
            AUTHORIZATION,
            HeaderValue::from_str(value).map_err(|_| Status::unauthenticated("invalid bearer"))?,
        );
        let identity = self
            .auth
            .identify(&headers)
            .ok_or_else(|| Status::unauthenticated("service JWT required"))?;
        if identity.bypass || !identity.is_service {
            return Err(Status::permission_denied("kind=service required"));
        }
        Ok(())
    }
}

#[tonic::async_trait]
impl AgentsQueryService for AgentsQueryServiceImpl {
    async fn current_session(
        &self,
        request: Request<CurrentSessionRequest>,
    ) -> Result<Response<SessionView>, Status> {
        self.authenticate(request.metadata())?;
        let request = request.into_inner();
        let view = self
            .services
            .queries
            .current_session(&request.product, &request.role)
            .await
            .map_err(|_| Status::unavailable("read store unavailable"))?
            .ok_or_else(|| Status::not_found("session not found"))?;
        Ok(Response::new(SessionView {
            product: view.product,
            role: view.role,
            session_id: view.session_id,
            registered_at: view.registered_at,
        }))
    }
}

pub fn agents_query_server(
    services: AgentServices,
    auth: AgentsAuth,
) -> AgentsQueryServiceServer<AgentsQueryServiceImpl> {
    AgentsQueryServiceServer::new(AgentsQueryServiceImpl::new(services, auth))
        .max_decoding_message_size(16 * 1024)
}

pub async fn serve_grpc(
    listener: tokio::net::TcpListener,
    services: AgentServices,
    auth: AgentsAuth,
) -> Result<(), tonic::transport::Error> {
    Server::builder()
        .timeout(Duration::from_secs(10))
        .add_service(agents_query_server(services, auth))
        .serve_with_incoming(TcpListenerStream::new(listener))
        .await
}

pub fn pilot_port(
    environment: &str,
    enabled: bool,
    auth_mode: &str,
    signing_key: &str,
    port: u16,
) -> Result<Option<u16>, String> {
    if !enabled || environment != "Development" {
        return Ok(None);
    }
    if !auth_mode.eq_ignore_ascii_case("required") || signing_key.trim().is_empty() {
        return Err("Dev gRPC pilot требует AuthMode=required и Jwt:SigningKey".into());
    }
    Ok(Some(port))
}

pub fn pilot_port_from_env() -> Result<Option<u16>, String> {
    let environment = std::env::var("CHAT_ENVIRONMENT")
        .or_else(|_| std::env::var("ASPNETCORE_ENVIRONMENT"))
        .unwrap_or_default();
    let enabled =
        std::env::var("GrpcPilot__Enabled").is_ok_and(|value| value.eq_ignore_ascii_case("true"));
    let auth_mode = std::env::var("AuthMode").unwrap_or_default();
    let key = std::env::var("CHAT_JWT_SIGNING_KEY")
        .or_else(|_| std::env::var("Jwt__SigningKey"))
        .unwrap_or_default();
    let port = std::env::var("GrpcPilot__Port")
        .ok()
        .and_then(|value| value.parse().ok())
        .unwrap_or(18_091);
    pilot_port(&environment, enabled, &auth_mode, &key, port)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pilot_is_development_only_and_fails_closed_for_insecure_auth() {
        assert_eq!(
            pilot_port("Development", true, "required", "key", 18_091).unwrap(),
            Some(18_091)
        );
        assert_eq!(
            pilot_port("Production", true, "required", "key", 18_091).unwrap(),
            None
        );
        assert_eq!(
            pilot_port("Development", false, "bypass", "", 18_091).unwrap(),
            None
        );
        assert_eq!(
            pilot_port("Production", true, "bypass", "", 18_091).unwrap(),
            None
        );
        assert!(pilot_port("Development", true, "bypass", "", 18_091)
            .unwrap_err()
            .contains("AuthMode=required"));
        assert!(pilot_port("Development", true, "required", "", 18_091).is_err());
    }
}
