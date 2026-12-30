use std::{collections::BTreeMap, sync::Arc};

use dtf_seedworks::{
    Aggregate as AggregateContract, AnemicModel, CommandToAggregate, ValueObjectMap,
};
use messages_domain::{Chat, ChatAggregate, ChatAnemicModel, ChatResult};
use uuid::Uuid;

use crate::AggregateObserver;

/// Decorating proxy: delegates every business operation, then notifies observers.
pub struct Notifier {
    aggregate: Arc<dyn ChatAggregate>,
    observers: Vec<Arc<dyn AggregateObserver<Chat, ChatAnemicModel>>>,
}

impl Notifier {
    pub fn create(
        aggregate: Arc<dyn ChatAggregate>,
        observers: Vec<Arc<dyn AggregateObserver<Chat, ChatAnemicModel>>>,
    ) -> Self {
        Self {
            aggregate,
            observers,
        }
    }

    fn notify(&self, result: ChatResult) -> ChatResult {
        for observer in &self.observers {
            observer.on_next(&result);
        }
        result
    }
}

impl AnemicModel<Chat> for Notifier {
    fn id(&self) -> Uuid {
        self.aggregate.id()
    }
    fn version(&self) -> i64 {
        self.aggregate.version()
    }
    fn correlation_token(&self) -> Uuid {
        self.aggregate.correlation_token()
    }
    fn command_name(&self) -> &str {
        self.aggregate.command_name()
    }
    fn subject_name(&self) -> &str {
        self.aggregate.subject_name()
    }
    fn value_objects(&self) -> ValueObjectMap {
        self.aggregate.value_objects()
    }
}

impl AggregateContract<Chat> for Notifier {}

impl ChatAggregate for Notifier {
    fn model(&self) -> &ChatAnemicModel {
        self.aggregate.model()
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
        self.notify(self.aggregate.send_message(
            command,
            product,
            role,
            to,
            text,
            attachments,
            reply_to,
            extended_fields,
        ))
    }

    fn add_attachment(&self, command: &CommandToAggregate, attachment_id: Uuid) -> ChatResult {
        self.notify(self.aggregate.add_attachment(command, attachment_id))
    }

    fn read_message(&self, command: &CommandToAggregate, addressee: &str) -> ChatResult {
        self.notify(self.aggregate.read_message(command, addressee))
    }
}
