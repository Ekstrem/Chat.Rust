use std::marker::PhantomData;

use crate::{
    AggregateResult, AnemicModel, BoundedContext, BusinessOperationAssertion,
    BusinessOperationData, BusinessOperationValidator, DomainOperationResult,
};

/// Typed entry point for a business operation (the Journal-style SeedWorks API).
pub struct AggregateOperation<BC: BoundedContext>(PhantomData<BC>);

impl<BC: BoundedContext> AggregateOperation<BC> {
    pub fn commit<M>(aggregate: &M, candidate: M) -> CommandValidationBuilder<BC, M>
    where
        M: AnemicModel<BC> + Clone,
    {
        CommandValidationBuilder {
            data: BusinessOperationData::new(aggregate.clone(), candidate),
            validators: Vec::new(),
        }
    }
}

pub struct CommandValidationBuilder<BC: BoundedContext, M: AnemicModel<BC>> {
    data: BusinessOperationData<BC, M>,
    validators: Vec<Box<dyn BusinessOperationValidator<BC, M>>>,
}

impl<BC, M> CommandValidationBuilder<BC, M>
where
    BC: BoundedContext,
    M: AnemicModel<BC>,
{
    pub fn validate_command<V>(mut self) -> Self
    where
        V: BusinessOperationValidator<BC, M> + Default + 'static,
    {
        self.validators.push(Box::new(V::default()));
        self
    }

    pub fn with_command_validator<V>(mut self, validator: V) -> Self
    where
        V: BusinessOperationValidator<BC, M> + 'static,
    {
        self.validators.push(Box::new(validator));
        self
    }

    pub fn without_command_validation(self) -> StateValidationBuilder<BC, M> {
        assert!(
            self.validators.is_empty(),
            "WithoutCommandValidation is only valid before validators"
        );
        StateValidationBuilder {
            data: self.data,
            validators: self.validators,
            assertions: Vec::new(),
        }
    }

    pub fn validate_state<A>(self) -> StateValidationBuilder<BC, M>
    where
        A: BusinessOperationAssertion<BC, M> + Default + 'static,
    {
        assert!(
            !self.validators.is_empty(),
            "register a command validator or call without_command_validation first"
        );
        StateValidationBuilder {
            data: self.data,
            validators: self.validators,
            assertions: vec![Box::new(A::default())],
        }
    }

    pub fn without_state_assertions(self) -> AggregateResult<BC, M> {
        assert!(
            !self.validators.is_empty(),
            "use without_command_validation first, or without_validation when no rules exist"
        );
        evaluate(self.data, self.validators, Vec::new())
    }

    pub fn without_validation(self) -> AggregateResult<BC, M> {
        assert!(
            self.validators.is_empty(),
            "without_validation cannot discard registered validators"
        );
        AggregateResult::success(self.data)
    }
}

pub struct StateValidationBuilder<BC: BoundedContext, M: AnemicModel<BC>> {
    data: BusinessOperationData<BC, M>,
    validators: Vec<Box<dyn BusinessOperationValidator<BC, M>>>,
    assertions: Vec<Box<dyn BusinessOperationAssertion<BC, M>>>,
}

impl<BC, M> StateValidationBuilder<BC, M>
where
    BC: BoundedContext,
    M: AnemicModel<BC>,
{
    pub fn validate_state<A>(mut self) -> Self
    where
        A: BusinessOperationAssertion<BC, M> + Default + 'static,
    {
        self.assertions.push(Box::new(A::default()));
        self
    }

    pub fn to_aggregate_result(self) -> AggregateResult<BC, M> {
        assert!(
            !self.assertions.is_empty(),
            "no state assertions registered; use without_state_assertions explicitly"
        );
        evaluate(self.data, self.validators, self.assertions)
    }

    pub fn without_state_assertions(self) -> AggregateResult<BC, M> {
        assert!(
            self.assertions.is_empty(),
            "without_state_assertions cannot discard registered assertions"
        );
        evaluate(self.data, self.validators, self.assertions)
    }
}

fn evaluate<BC, M>(
    data: BusinessOperationData<BC, M>,
    validators: Vec<Box<dyn BusinessOperationValidator<BC, M>>>,
    assertions: Vec<Box<dyn BusinessOperationAssertion<BC, M>>>,
) -> AggregateResult<BC, M>
where
    BC: BoundedContext,
    M: AnemicModel<BC>,
{
    let mut failures: Vec<(String, DomainOperationResult)> = Vec::new();
    let mut blocking_command = false;

    for validator in &validators {
        if validator.is_satisfied_by(&data) {
            continue;
        }
        ensure_business_result(validator.domain_result());
        blocking_command |= validator.domain_result() == DomainOperationResult::Exception;
        failures.push((validator.reason().to_owned(), validator.domain_result()));
    }

    if !blocking_command {
        for assertion in &assertions {
            if assertion.is_satisfied_by(&data) {
                continue;
            }
            ensure_business_result(assertion.domain_result());
            failures.push((assertion.reason().to_owned(), assertion.domain_result()));
        }
    }

    let exceptions = failures
        .iter()
        .filter(|(_, result)| *result == DomainOperationResult::Exception)
        .map(|(reason, _)| reason.clone())
        .collect::<Vec<_>>();
    if !exceptions.is_empty() {
        return AggregateResult::exception(data, exceptions);
    }
    if !failures.is_empty() {
        return AggregateResult::with_warnings(
            data,
            failures.into_iter().map(|(reason, _)| reason).collect(),
        );
    }
    AggregateResult::success(data)
}

fn ensure_business_result(result: DomainOperationResult) {
    assert_ne!(
        result,
        DomainOperationResult::Success,
        "a failed specification cannot declare Success; use Exception or WithWarnings (QG-018)"
    );
}
