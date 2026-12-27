// Tonic Status is required by the generated service trait; boxing it would change the API.
#![allow(clippy::result_large_err)]

use std::time::Duration;

use access_control_application::{AccessControlServices, VerdictInput};
use access_control_domain::TopicKind;
use axum::http::{header::AUTHORIZATION, HeaderMap, HeaderValue};
use tokio_stream::wrappers::TcpListenerStream;
use tonic::{metadata::MetadataMap, transport::Server, Request, Response, Status};

use crate::AccessAuth;

pub mod chat_access_v1 {
    tonic::include_proto!("chat.access.v1");
}

use chat_access_v1::{
    access_verdicts_server::{AccessVerdicts, AccessVerdictsServer},
    VerdictReply, VerdictRequest,
};

#[derive(Clone)]
pub struct AccessVerdictsService {
    services: AccessControlServices,
    auth: AccessAuth,
}

impl AccessVerdictsService {
    pub fn new(services: AccessControlServices, auth: AccessAuth) -> Self {
        Self { services, auth }
    }

    fn authenticate(&self, metadata: &MetadataMap) -> Result<(), Status> {
        let mut values = metadata.get_all("authorization").iter();
        let Some(value) = values.next() else {
            return Err(Status::unauthenticated("machine bearer required"));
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
            .ok_or_else(|| Status::unauthenticated("invalid bearer"))?;
        if identity.bypass || !identity.is_service {
            return Err(Status::unauthenticated("service identity required"));
        }
        Ok(())
    }

    fn input(write: bool, request: &VerdictRequest) -> Result<VerdictInput<'_>, Status> {
        let kind = match request.topic_kind {
            None => None,
            Some(1) => Some(TopicKind::Question),
            Some(2) => Some(TopicKind::Card),
            Some(3) => Some(TopicKind::Thread),
            Some(_) => return Err(Status::invalid_argument("unknown or unspecified topicKind")),
        };
        Ok(VerdictInput {
            write,
            product: &request.product,
            role: &request.role,
            target: &request.target,
            topic_kind: kind,
            topic_id: request.topic_id.as_deref(),
            topic_product: request.topic_product.as_deref(),
            current_hour_count: request.current_hour_count,
            current_window_count: request.current_window_count,
            now: request.now,
        })
    }
}

#[tonic::async_trait]
impl AccessVerdicts for AccessVerdictsService {
    async fn can_read(
        &self,
        request: Request<VerdictRequest>,
    ) -> Result<Response<VerdictReply>, Status> {
        self.authenticate(request.metadata())?;
        let request = request.into_inner();
        let input = Self::input(false, &request)?;
        let view = self
            .services
            .queries
            .can_read(input)
            .await
            .map_err(|_| Status::unavailable("read store unavailable"))?;
        Ok(Response::new(VerdictReply {
            allowed: Some(view.allowed),
            reason: Some(view.reason),
            escalation_role: view.escalation_role,
        }))
    }

    async fn can_write(
        &self,
        request: Request<VerdictRequest>,
    ) -> Result<Response<VerdictReply>, Status> {
        self.authenticate(request.metadata())?;
        let request = request.into_inner();
        let input = Self::input(true, &request)?;
        let view = self
            .services
            .queries
            .can_write(input)
            .await
            .map_err(|_| Status::unavailable("read store unavailable"))?;
        Ok(Response::new(VerdictReply {
            allowed: Some(view.allowed),
            reason: Some(view.reason),
            escalation_role: view.escalation_role,
        }))
    }
}

pub fn access_verdicts_server(
    services: AccessControlServices,
    auth: AccessAuth,
) -> AccessVerdictsServer<AccessVerdictsService> {
    AccessVerdictsServer::new(AccessVerdictsService::new(services, auth))
        .max_decoding_message_size(16 * 1024)
}

pub async fn serve_grpc(
    listener: tokio::net::TcpListener,
    services: AccessControlServices,
    auth: AccessAuth,
) -> Result<(), tonic::transport::Error> {
    Server::builder()
        .timeout(Duration::from_secs(10))
        .add_service(access_verdicts_server(services, auth))
        .serve_with_incoming(TcpListenerStream::new(listener))
        .await
}
