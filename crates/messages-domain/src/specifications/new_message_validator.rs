use dtf_seedworks::{
    BusinessOperationData, BusinessOperationSpecification, BusinessOperationValidator,
    DomainOperationResult,
};

use crate::{Chat, ChatAnemicModel};

#[derive(Default)]
pub struct NewMessageValidator;

impl BusinessOperationSpecification<Chat, ChatAnemicModel> for NewMessageValidator {
    fn is_satisfied_by(&self, data: &BusinessOperationData<Chat, ChatAnemicModel>) -> bool {
        data.aggregate().text.value.is_empty()
    }

    fn reason(&self) -> &str {
        "message: сообщение уже создано"
    }

    fn domain_result(&self) -> DomainOperationResult {
        DomainOperationResult::Exception
    }
}

impl BusinessOperationValidator<Chat, ChatAnemicModel> for NewMessageValidator {}
