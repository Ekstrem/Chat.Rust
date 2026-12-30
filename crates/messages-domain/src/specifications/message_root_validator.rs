use dtf_seedworks::{
    BusinessOperationData, BusinessOperationSpecification, BusinessOperationValidator,
    DomainOperationResult,
};

use crate::{Chat, ChatAnemicModel};

#[derive(Default)]
pub struct MessageRootValidator;

impl BusinessOperationSpecification<Chat, ChatAnemicModel> for MessageRootValidator {
    fn is_satisfied_by(&self, data: &BusinessOperationData<Chat, ChatAnemicModel>) -> bool {
        !data.model().root.product.trim().is_empty() && !data.model().root.role.trim().is_empty()
    }

    fn reason(&self) -> &str {
        "product/role: проект и роль автора обязательны и не могут быть whitespace"
    }

    fn domain_result(&self) -> DomainOperationResult {
        DomainOperationResult::Exception
    }
}

impl BusinessOperationValidator<Chat, ChatAnemicModel> for MessageRootValidator {}
