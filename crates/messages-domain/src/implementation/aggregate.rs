use std::{
    collections::BTreeMap,
    ops::Deref,
    time::{SystemTime, UNIX_EPOCH},
};

use dtf_seedworks::{
    Aggregate as AggregateContract, AggregateOperation, AggregateResult, AnemicModel,
    BusinessOperationData, BusinessOperationSpecification, CommandToAggregate, ValueObjectMap,
};
use uuid::Uuid;

use crate::{
    specifications::{
        AddresseeValidator, ExistingMessageValidator, MessageRootValidator, MessageTextValidator,
        NewMessageValidator, SecretFreeSpecification,
    },
    Chat, ChatAnemicModel, MessageAddressee, MessageAttachments, MessageExtendedFields,
    MessageReadReceipt, MessageReceipts, MessageReply, MessageRoot, MessageText,
};

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum ChatContractMode {
    #[default]
    Split,
    Legacy,
}

impl ChatContractMode {
    pub const ENV_VAR: &'static str = "CHAT_CONTRACT_MODE";

    pub fn parse(value: Option<&str>) -> Result<Self, String> {
        match value {
            None => Ok(Self::Split),
            Some("split") => Ok(Self::Split),
            Some("legacy") => Ok(Self::Legacy),
            Some(value) => Err(format!(
                "{} must be exactly 'split' or 'legacy', got {value:?}",
                Self::ENV_VAR
            )),
        }
    }

    pub fn from_env() -> Result<Self, String> {
        match std::env::var(Self::ENV_VAR) {
            Ok(value) => Self::parse(Some(&value)),
            Err(std::env::VarError::NotPresent) => Ok(Self::Split),
            Err(std::env::VarError::NotUnicode(_)) => Err(format!(
                "{} must contain UTF-8 'split' or 'legacy'",
                Self::ENV_VAR
            )),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ArgumentException {
    reason: String,
}

impl ArgumentException {
    pub fn reason(&self) -> &str {
        &self.reason
    }
}

/// Chat result with an optional typed split ArgumentException channel.
/// Deref preserves the existing AggregateResult API and observer boundary.
pub struct ChatResult {
    result: AggregateResult<Chat, ChatAnemicModel>,
    argument_exception: Option<ArgumentException>,
}

impl ChatResult {
    fn with_argument_exception(
        result: AggregateResult<Chat, ChatAnemicModel>,
        reason: String,
    ) -> Self {
        Self {
            result,
            argument_exception: Some(ArgumentException { reason }),
        }
    }

    pub fn argument_exception(&self) -> Option<&ArgumentException> {
        self.argument_exception.as_ref()
    }
}

impl From<AggregateResult<Chat, ChatAnemicModel>> for ChatResult {
    fn from(result: AggregateResult<Chat, ChatAnemicModel>) -> Self {
        Self {
            result,
            argument_exception: None,
        }
    }
}

impl Deref for ChatResult {
    type Target = AggregateResult<Chat, ChatAnemicModel>;

    fn deref(&self) -> &Self::Target {
        &self.result
    }
}

/// Commands accepted by the Message aggregate.
pub trait ChatAggregate: AggregateContract<Chat> {
    fn model(&self) -> &ChatAnemicModel;

    #[allow(clippy::too_many_arguments)]
    fn send_message(
        &self,
        command: &CommandToAggregate,
        product: &str,
        role: &str,
        to: &str,
        text: &str,
        attachments: Option<&[Uuid]>,
        reply_to: Option<Uuid>,
        extended_fields: Option<&BTreeMap<String, String>>,
    ) -> ChatResult;

    fn add_attachment(&self, command: &CommandToAggregate, attachment_id: Uuid) -> ChatResult;

    fn read_message(&self, command: &CommandToAggregate, addressee: &str) -> ChatResult;
}

/// Message aggregate. Every business operation creates a new candidate model.
pub struct Aggregate {
    model: ChatAnemicModel,
    contract_mode: ChatContractMode,
}

impl Aggregate {
    pub fn create_instance(model: ChatAnemicModel) -> Self {
        Self::create_instance_with_mode(model, ChatContractMode::Split)
    }

    pub fn create_legacy_instance(model: ChatAnemicModel) -> Self {
        Self::create_instance_with_mode(model, ChatContractMode::Legacy)
    }

    pub fn create_instance_with_mode(
        model: ChatAnemicModel,
        contract_mode: ChatContractMode,
    ) -> Self {
        Self {
            model,
            contract_mode,
        }
    }

    pub fn contract_mode(&self) -> ChatContractMode {
        self.contract_mode
    }

    fn success(
        data: BusinessOperationData<Chat, ChatAnemicModel>,
        warning: Option<String>,
    ) -> ChatResult {
        match warning {
            Some(reason) => AggregateResult::with_warnings(data, vec![reason]).into(),
            None => AggregateResult::success(data).into(),
        }
    }

    fn fail(&self, reason: impl Into<String>) -> ChatResult {
        AggregateResult::exception(
            BusinessOperationData::new(self.model.clone(), self.model.clone()),
            vec![reason.into()],
        )
        .into()
    }

    fn read_failure(&self, reason: impl Into<String>) -> ChatResult {
        let reason = reason.into();
        let result = AggregateResult::exception(
            BusinessOperationData::new(self.model.clone(), self.model.clone()),
            vec![reason.clone()],
        );
        match self.contract_mode {
            ChatContractMode::Split => ChatResult::with_argument_exception(result, reason),
            ChatContractMode::Legacy => result.into(),
        }
    }

    fn apply_command(
        &self,
        mut candidate: ChatAnemicModel,
        command: &CommandToAggregate,
        version: i64,
    ) -> ChatAnemicModel {
        candidate.version = version;
        candidate.command_name = command.command_name.clone();
        candidate.subject_name = command.subject_name.clone();
        candidate.correlation_token = command.correlation_token;
        candidate.is_default = false;
        candidate
    }

    fn resolve_version(&self, command: &CommandToAggregate) -> (i64, Option<String>) {
        let requested = if command.version > 0 {
            command.version
        } else {
            SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .expect("system clock must be after Unix epoch")
                .as_millis()
                .try_into()
                .unwrap_or(i64::MAX)
        };
        let previous = self.model.version;
        if previous == 0 || requested > previous {
            return (requested, None);
        }
        assert_ne!(
            previous,
            i64::MAX,
            "version: достигнут максимум DTF Version, previous+1 невозможен"
        );
        let adjusted = previous + 1;
        let warning = (self.contract_mode == ChatContractMode::Legacy).then(|| {
            format!(
                "version: входная метка {requested} не монотонна; использована {adjusted} (previous+1)"
            )
        });
        (adjusted, warning)
    }
}

impl AnemicModel<Chat> for Aggregate {
    fn id(&self) -> Uuid {
        self.model.id()
    }

    fn version(&self) -> i64 {
        self.model.version()
    }

    fn correlation_token(&self) -> Uuid {
        self.model.correlation_token()
    }

    fn command_name(&self) -> &str {
        self.model.command_name()
    }

    fn subject_name(&self) -> &str {
        self.model.subject_name()
    }

    fn value_objects(&self) -> ValueObjectMap {
        self.model.value_objects()
    }
}

impl AggregateContract<Chat> for Aggregate {}

impl ChatAggregate for Aggregate {
    fn model(&self) -> &ChatAnemicModel {
        &self.model
    }

    fn send_message(
        &self,
        command: &CommandToAggregate,
        product: &str,
        role: &str,
        to: &str,
        text: &str,
        attachments: Option<&[Uuid]>,
        reply_to: Option<Uuid>,
        extended_fields: Option<&BTreeMap<String, String>>,
    ) -> ChatResult {
        let text = match MessageText::try_create(Some(text)) {
            Ok(value) => value,
            Err(error) => return self.fail(error.0),
        };
        let addressee = match MessageAddressee::try_create(Some(to), product) {
            Ok(value) => value,
            Err(error) => return self.fail(error.0),
        };
        let (version, version_warning) = self.resolve_version(command);
        let id = if self.model.id == Uuid::nil() {
            Uuid::new_v4()
        } else {
            self.model.id
        };
        let mut candidate = ChatAnemicModel::new(id);
        candidate.root = MessageRoot::create_instance(product, role, version);
        candidate.text = text;
        candidate.addressee = addressee;
        candidate.attachments = MessageAttachments::create_instance(attachments);
        candidate.reply = MessageReply::new(reply_to);
        candidate.extended_fields = MessageExtendedFields::create_instance(extended_fields);
        candidate.read_receipts = MessageReceipts::empty();
        let candidate = self.apply_command(candidate, command, version);

        let result = AggregateOperation::<Chat>::commit(&self.model, candidate)
            .validate_command::<MessageRootValidator>()
            .validate_command::<MessageTextValidator>()
            .validate_command::<AddresseeValidator>()
            .validate_command::<NewMessageValidator>()
            .validate_command::<SecretFreeSpecification>()
            .without_state_assertions();
        if result.is_publishable() {
            Self::success(result.business_operation_data().clone(), version_warning)
        } else {
            result.into()
        }
    }

    fn add_attachment(&self, command: &CommandToAggregate, attachment_id: Uuid) -> ChatResult {
        let probe = BusinessOperationData::new(self.model.clone(), self.model.clone());
        if !ExistingMessageValidator.is_satisfied_by(&probe) {
            return self.fail(ExistingMessageValidator.reason());
        }
        if attachment_id == Uuid::nil() {
            return self.fail("attachmentId: идентификатор вложения обязателен");
        }

        let mut items = self.model.attachments.items.clone();
        if !items.contains(&attachment_id) {
            items.push(attachment_id);
        }
        let (version, warning) = self.resolve_version(command);
        let mut candidate = self.model.clone();
        candidate.attachments = MessageAttachments::create_instance(Some(&items));
        let candidate = self.apply_command(candidate, command, version);
        Self::success(
            BusinessOperationData::new(self.model.clone(), candidate),
            warning,
        )
    }

    fn read_message(&self, command: &CommandToAggregate, addressee: &str) -> ChatResult {
        let probe = BusinessOperationData::new(self.model.clone(), self.model.clone());
        if !ExistingMessageValidator.is_satisfied_by(&probe) {
            return self.read_failure(ExistingMessageValidator.reason());
        }

        let reader_value =
            match MessageAddressee::try_create(Some(addressee), &self.model.root.product) {
                Ok(value) => value,
                Err(error) => return self.read_failure(error.0),
            };
        if reader_value.items.len() != 1 || reader_value.items[0].role.eq_ignore_ascii_case("ALL") {
            return self
                .read_failure("addressee: требуется один конкретный адресат @role[@product]");
        }
        let reader = &reader_value.items[0];
        let (moment, warning) = self.resolve_version(command);
        let mut receipts = self
            .model
            .read_receipts
            .items
            .iter()
            .filter(|receipt| {
                !(receipt.product.eq_ignore_ascii_case(&reader.product)
                    && receipt.role.eq_ignore_ascii_case(&reader.role))
            })
            .cloned()
            .collect::<Vec<_>>();
        receipts.push(MessageReadReceipt::create_instance(
            &reader.product,
            &reader.role,
            moment,
        ));

        let mut candidate = self.model.clone();
        candidate.read_receipts = MessageReceipts::new(receipts);
        let candidate = self.apply_command(candidate, command, moment);
        Self::success(
            BusinessOperationData::new(self.model.clone(), candidate),
            warning,
        )
    }
}
