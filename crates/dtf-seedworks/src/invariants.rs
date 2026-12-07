use std::marker::PhantomData;

use crate::{AnemicModel, BoundedContext, DomainOperationResult, ValueObjectMap};

/// Old and candidate states of one business operation.
pub struct BusinessOperationData<BC: BoundedContext, M: AnemicModel<BC>> {
    aggregate: M,
    model: M,
    bounded_context: PhantomData<BC>,
}

impl<BC, M> Clone for BusinessOperationData<BC, M>
where
    BC: BoundedContext,
    M: AnemicModel<BC> + Clone,
{
    fn clone(&self) -> Self {
        Self::new(self.aggregate.clone(), self.model.clone())
    }
}

impl<BC, M> BusinessOperationData<BC, M>
where
    BC: BoundedContext,
    M: AnemicModel<BC>,
{
    pub fn new(aggregate: M, model: M) -> Self {
        Self {
            aggregate,
            model,
            bounded_context: PhantomData,
        }
    }

    pub fn aggregate(&self) -> &M {
        &self.aggregate
    }

    pub fn model(&self) -> &M {
        &self.model
    }

    /// Returns only candidate VOs that differ from the aggregate state.
    pub fn changed_value_objects(&self) -> ValueObjectMap {
        let aggregate = self.aggregate.value_objects();
        let model = self.model.value_objects();
        model
            .into_iter()
            .filter(|(key, candidate)| {
                aggregate
                    .get(key)
                    .is_none_or(|current| !current.equals(candidate.as_ref()))
            })
            .collect()
    }
}

/// Common specification contract used for both command and state validation.
pub trait BusinessOperationSpecification<BC, M>: Send + Sync
where
    BC: BoundedContext,
    M: AnemicModel<BC>,
{
    fn is_satisfied_by(&self, data: &BusinessOperationData<BC, M>) -> bool;
    fn reason(&self) -> &str;
    fn domain_result(&self) -> DomainOperationResult;
}

/// Validates whether a command may be executed on the current aggregate.
pub trait BusinessOperationValidator<BC, M>: BusinessOperationSpecification<BC, M>
where
    BC: BoundedContext,
    M: AnemicModel<BC>,
{
}

/// Validates whether the candidate state is internally consistent.
pub trait BusinessOperationAssertion<BC, M>: BusinessOperationSpecification<BC, M>
where
    BC: BoundedContext,
    M: AnemicModel<BC>,
{
}
