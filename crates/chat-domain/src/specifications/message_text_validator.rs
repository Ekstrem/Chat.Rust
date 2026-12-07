use dtf_seedworks::{
    BusinessOperationData, BusinessOperationSpecification, BusinessOperationValidator,
    DomainOperationResult,
};

use crate::{Chat, ChatAnemicModel, MessageText};

#[derive(Default)]
pub struct MessageTextValidator;

impl BusinessOperationSpecification<Chat, ChatAnemicModel> for MessageTextValidator {
    fn is_satisfied_by(&self, data: &BusinessOperationData<Chat, ChatAnemicModel>) -> bool {
        MessageText::try_create(Some(&data.model().text.value)).is_ok()
    }

    fn reason(&self) -> &str {
        "text: текст обязателен, ≤ 32 КБ UTF-8, без BOM и символов-заменителей"
    }

    fn domain_result(&self) -> DomainOperationResult {
        DomainOperationResult::Exception
    }
}

impl BusinessOperationValidator<Chat, ChatAnemicModel> for MessageTextValidator {}
