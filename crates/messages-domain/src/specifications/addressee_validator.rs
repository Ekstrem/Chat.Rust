use dtf_seedworks::{
    BusinessOperationData, BusinessOperationSpecification, BusinessOperationValidator,
    DomainOperationResult,
};

use crate::{Chat, ChatAnemicModel};

#[derive(Default)]
pub struct AddresseeValidator;

impl BusinessOperationSpecification<Chat, ChatAnemicModel> for AddresseeValidator {
    fn is_satisfied_by(&self, data: &BusinessOperationData<Chat, ChatAnemicModel>) -> bool {
        data.model().addressee.is_valid().is_ok()
    }

    fn reason(&self) -> &str {
        "to: невалидная адресация (product, role)"
    }

    fn domain_result(&self) -> DomainOperationResult {
        DomainOperationResult::Exception
    }
}

impl BusinessOperationValidator<Chat, ChatAnemicModel> for AddresseeValidator {}
