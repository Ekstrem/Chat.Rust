use serde::{Deserialize, Serialize};
use thiserror::Error;

use crate::{
    AnemicModel, BoundedContext, BusinessOperationData, CommandToAggregate, DomainEventData,
    ValueObjectMap,
};

/// Business outcome; discriminants match DigiTFactory.Libraries.SeedWorks.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[repr(i32)]
pub enum DomainOperationResult {
    Success = 0,
    WithWarnings = 1,
    Exception = 2,
}

#[derive(Debug, Error)]
#[error("an Exception result has no publishable event (QG-021/QG-112)")]
pub struct EventUnavailable;

pub struct AggregateResultSuccess<BC: BoundedContext, M: AnemicModel<BC>> {
    pub(crate) data: BusinessOperationData<BC, M>,
}

pub struct AggregateResultWithWarnings<BC: BoundedContext, M: AnemicModel<BC>> {
    pub(crate) data: BusinessOperationData<BC, M>,
    pub(crate) reasons: Vec<String>,
}

pub struct AggregateResultException<BC: BoundedContext, M: AnemicModel<BC>> {
    pub(crate) data: BusinessOperationData<BC, M>,
    pub(crate) reasons: Vec<String>,
}

pub enum AggregateResult<BC: BoundedContext, M: AnemicModel<BC>> {
    Success(AggregateResultSuccess<BC, M>),
    WithWarnings(AggregateResultWithWarnings<BC, M>),
    Exception(AggregateResultException<BC, M>),
}

impl<BC, M> AggregateResult<BC, M>
where
    BC: BoundedContext,
    M: AnemicModel<BC>,
{
    pub fn success(data: BusinessOperationData<BC, M>) -> Self {
        Self::Success(AggregateResultSuccess { data })
    }

    pub fn with_warnings(data: BusinessOperationData<BC, M>, reasons: Vec<String>) -> Self {
        assert!(
            !reasons.is_empty(),
            "WithWarnings requires at least one reason (QG-018)"
        );
        Self::WithWarnings(AggregateResultWithWarnings { data, reasons })
    }

    pub fn exception(data: BusinessOperationData<BC, M>, reasons: Vec<String>) -> Self {
        assert!(
            !reasons.is_empty(),
            "Exception requires at least one reason (QG-018)"
        );
        Self::Exception(AggregateResultException { data, reasons })
    }

    pub fn result(&self) -> DomainOperationResult {
        match self {
            Self::Success(_) => DomainOperationResult::Success,
            Self::WithWarnings(_) => DomainOperationResult::WithWarnings,
            Self::Exception(_) => DomainOperationResult::Exception,
        }
    }

    pub fn reasons(&self) -> &[String] {
        match self {
            Self::Success(_) => &[],
            Self::WithWarnings(result) => &result.reasons,
            Self::Exception(result) => &result.reasons,
        }
    }

    pub fn business_operation_data(&self) -> &BusinessOperationData<BC, M> {
        match self {
            Self::Success(result) => &result.data,
            Self::WithWarnings(result) => &result.data,
            Self::Exception(result) => &result.data,
        }
    }

    pub fn changed_value_objects(&self) -> ValueObjectMap {
        self.business_operation_data().changed_value_objects()
    }

    pub fn is_publishable(&self) -> bool {
        self.result() != DomainOperationResult::Exception
    }

    pub fn try_event(&self) -> std::result::Result<DomainEventData<BC>, EventUnavailable> {
        if !self.is_publishable() {
            return Err(EventUnavailable);
        }
        let data = self.business_operation_data();
        let aggregate = data.aggregate();
        let model = data.model();
        Ok(DomainEventData::new(
            aggregate.id(),
            aggregate.version(),
            CommandToAggregate::commit(
                model.correlation_token(),
                model.command_name(),
                model.subject_name(),
                model.version(),
            ),
            data.changed_value_objects(),
            self.result(),
            self.reasons().first().cloned().unwrap_or_default(),
        ))
    }

    /// Compatibility helper matching the .NET property. Prefer `try_event`.
    pub fn event(&self) -> DomainEventData<BC> {
        self.try_event()
            .expect("Exception has no publishable event")
    }
}

/// Minimal success/failure monad used by application services.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Result<S, F> {
    Success(S),
    Failure(F),
}

impl<S, F> Result<S, F> {
    pub fn is_success(&self) -> bool {
        matches!(self, Self::Success(_))
    }

    pub fn match_with<T>(self, success: impl FnOnce(S) -> T, failure: impl FnOnce(F) -> T) -> T {
        match self {
            Self::Success(value) => success(value),
            Self::Failure(error) => failure(error),
        }
    }

    pub fn into_success(self) -> Option<S> {
        match self {
            Self::Success(value) => Some(value),
            Self::Failure(_) => None,
        }
    }
}
