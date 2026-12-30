use std::{
    collections::BTreeMap,
    sync::Arc,
    time::{SystemTime, UNIX_EPOCH},
};

use dtf_seedworks::{AnemicModel, AnemicModelRepository, CommandToAggregate, RepositoryError};
use messages_domain::{Chat, ChatAnemicModel, DomainOperationResult};
use messages_domain_services::{AggregateCompletion, AggregateProvider};
use thiserror::Error;
use uuid::Uuid;

use crate::ChatOperationResult;

#[derive(Debug, Error)]
pub enum ApplicationError {
    #[error("repository: {0}")]
    Repository(#[from] RepositoryError),
    #[error("command completion: {0}")]
    Completion(String),
}

#[derive(Debug, Clone)]
pub struct SendMessageCommand {
    pub correlation_token: Uuid,
    pub product: String,
    pub role: String,
    pub to: String,
    pub text: String,
    pub attachments: Option<Vec<Uuid>>,
    pub reply_to: Option<Uuid>,
    pub extended_fields: Option<BTreeMap<String, String>>,
}

#[derive(Debug, Clone)]
pub struct AddAttachmentCommand {
    pub correlation_token: Uuid,
    pub message_id: Uuid,
    pub attachment_id: Uuid,
    pub role: String,
}

#[derive(Debug, Clone)]
pub struct ReadMessageCommand {
    pub correlation_token: Uuid,
    pub message_id: Uuid,
    pub addressee: String,
}

/// Explicit replacement for MediatR handlers; construction wires all ports once.
pub struct ChatCommands {
    provider: Arc<AggregateProvider>,
    repository: Arc<dyn AnemicModelRepository<Chat, ChatAnemicModel>>,
}

impl ChatCommands {
    pub fn new(
        provider: Arc<AggregateProvider>,
        repository: Arc<dyn AnemicModelRepository<Chat, ChatAnemicModel>>,
    ) -> Self {
        Self {
            provider,
            repository,
        }
    }

    pub async fn send_message(
        &self,
        request: SendMessageCommand,
    ) -> Result<ChatOperationResult, ApplicationError> {
        if let Some(existing) = self
            .repository
            .get_by_correlation_token(request.correlation_token)
            .await?
        {
            return Ok(ChatOperationResult::ok(existing.id(), std::iter::empty()));
        }

        let (aggregate, completion) = self
            .provider
            .get_aggregate_with_completion(Uuid::new_v4())
            .await?;
        let (command, version_warning) = resolve_command_version(
            aggregate.version(),
            request.correlation_token,
            "SendMessage",
            &request.role,
            0,
        );
        let result = aggregate.send_message(
            &command,
            &request.product,
            &request.role,
            &request.to,
            &request.text,
            request.attachments.as_deref(),
            request.reply_to,
            request.extended_fields.as_ref(),
        );
        self.complete_result(
            completion,
            request.correlation_token,
            result,
            version_warning,
        )
        .await
    }

    pub async fn add_attachment(
        &self,
        request: AddAttachmentCommand,
    ) -> Result<ChatOperationResult, ApplicationError> {
        if let Some(existing) = self
            .repository
            .get_by_correlation_token(request.correlation_token)
            .await?
        {
            return Ok(ChatOperationResult::ok(existing.id(), std::iter::empty()));
        }
        if self
            .repository
            .get_by_id(request.message_id)
            .await?
            .is_empty()
        {
            return Ok(ChatOperationResult::not_found(format!(
                "messageId: сообщение {} не найдено",
                request.message_id
            )));
        }
        let (aggregate, completion) = self
            .provider
            .get_aggregate_with_completion(request.message_id)
            .await?;
        let (command, version_warning) = resolve_command_version(
            aggregate.version(),
            request.correlation_token,
            "AddAttachment",
            &request.role,
            0,
        );
        let result = aggregate.add_attachment(&command, request.attachment_id);
        self.complete_result(
            completion,
            request.correlation_token,
            result,
            version_warning,
        )
        .await
    }

    pub async fn read_message(
        &self,
        request: ReadMessageCommand,
    ) -> Result<ChatOperationResult, ApplicationError> {
        self.read_message_as(request, None).await
    }

    /// Subject for protected requests is derived from the verified identity,
    /// independently of the address of the read receipt.
    pub async fn read_message_as(
        &self,
        request: ReadMessageCommand,
        verified_subject: Option<&str>,
    ) -> Result<ChatOperationResult, ApplicationError> {
        if let Some(existing) = self
            .repository
            .get_by_correlation_token(request.correlation_token)
            .await?
        {
            return Ok(ChatOperationResult::ok(existing.id(), std::iter::empty()));
        }
        if self
            .repository
            .get_by_id(request.message_id)
            .await?
            .is_empty()
        {
            return Ok(ChatOperationResult::not_found(format!(
                "messageId: сообщение {} не найдено",
                request.message_id
            )));
        }
        let (aggregate, completion) = self
            .provider
            .get_aggregate_with_completion(request.message_id)
            .await?;
        let (command, version_warning) = resolve_command_version(
            aggregate.version(),
            request.correlation_token,
            "ReadMessage",
            verified_subject.unwrap_or(&request.addressee),
            0,
        );
        let result = aggregate.read_message(&command, &request.addressee);
        self.complete_result(
            completion,
            request.correlation_token,
            result,
            version_warning,
        )
        .await
    }

    async fn complete_result(
        &self,
        completion: AggregateCompletion,
        correlation_token: Uuid,
        result: messages_domain::ChatResult,
        version_warning: Option<String>,
    ) -> Result<ChatOperationResult, ApplicationError> {
        if let Err(error) = completion.wait().await {
            // A concurrent retry may have committed the token under a different
            // aggregate ID. Acknowledge the persisted event, not this candidate.
            if let Some(persisted) = self
                .repository
                .get_by_correlation_token(correlation_token)
                .await?
            {
                return Ok(ChatOperationResult::ok(persisted.id(), std::iter::empty()));
            }
            return Err(ApplicationError::Completion(error.to_string()));
        }
        Ok(map_result(result, version_warning))
    }
}

fn resolve_command_version(
    previous_version: i64,
    correlation_token: Uuid,
    command_name: &str,
    subject_name: &str,
    requested_version: i64,
) -> (CommandToAggregate, Option<String>) {
    let requested = if requested_version > 0 {
        requested_version
    } else {
        SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .expect("system clock must be after Unix epoch")
            .as_millis()
            .try_into()
            .unwrap_or(i64::MAX)
    };
    let adjusted = requested.max(previous_version.saturating_add(1));
    let warning = (adjusted != requested).then(|| {
        format!(
            "version: входная метка {requested} не монотонна; использована {adjusted} (previous+1)"
        )
    });
    (
        CommandToAggregate::commit(correlation_token, command_name, subject_name, adjusted),
        warning,
    )
}

fn map_result(
    result: messages_domain::ChatResult,
    version_warning: Option<String>,
) -> ChatOperationResult {
    let mut reasons = result.reasons().to_vec();
    if let Some(warning) = version_warning {
        if !reasons.contains(&warning) {
            reasons.push(warning);
        }
    }
    match result.result() {
        DomainOperationResult::Success | DomainOperationResult::WithWarnings => {
            ChatOperationResult::ok(result.business_operation_data().model().id(), reasons)
        }
        DomainOperationResult::Exception => ChatOperationResult::fail(reasons),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use dtf_seedworks::{AggregateResult, BusinessOperationData};
    use messages_domain::ChatAnemicModel;

    #[test]
    fn result_mapper_preserves_success_empty_reasons_and_warnings() {
        let model = ChatAnemicModel::default_empty(Uuid::new_v4());
        let success = map_result(
            AggregateResult::success(BusinessOperationData::new(model.clone(), model.clone()))
                .into(),
            None,
        );
        assert!(success.success);
        assert!(!success.message_id.is_nil());
        assert!(success.reasons.is_empty());
        let warning = map_result(
            AggregateResult::with_warnings(
                BusinessOperationData::new(model.clone(), model),
                vec!["version: previous+1".into()],
            )
            .into(),
            None,
        );
        assert!(warning.success);
        assert_eq!(warning.reasons, ["version: previous+1"]);
    }
}
