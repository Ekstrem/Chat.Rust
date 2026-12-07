//! Storage-neutral data-access primitives. Database-specific implementations live
//! in the corresponding DTF adapter crates.

use async_trait::async_trait;
use dtf_seedworks::RepositoryError;

pub use dtf_seedworks::{PageRequest, PagedResult};

#[async_trait]
pub trait Transaction: Send {
    async fn commit(self: Box<Self>) -> Result<(), RepositoryError>;
    async fn rollback(self: Box<Self>) -> Result<(), RepositoryError>;
}

#[async_trait]
pub trait UnitOfWork: Send {
    type Transaction: Transaction;

    async fn begin(&self) -> Result<Self::Transaction, RepositoryError>;
}

/// Deterministic in-memory pagination helper used by query services and tests.
pub fn paginate<T: Clone>(items: &[T], page: PageRequest) -> PagedResult<T> {
    let total = items.len() as u64;
    let offset = usize::try_from(page.offset).unwrap_or(usize::MAX);
    let limit = usize::try_from(page.limit).unwrap_or(usize::MAX);
    let slice = items.get(offset..).unwrap_or_default();
    let items = slice.iter().take(limit).cloned().collect();
    PagedResult {
        items,
        total,
        offset: page.offset,
        limit: page.limit,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn paginates_without_overflow() {
        let page = paginate(
            &[1, 2, 3, 4],
            PageRequest {
                offset: 1,
                limit: 2,
            },
        );
        assert_eq!(page.items, vec![2, 3]);
        assert_eq!(page.total, 4);
        assert_eq!(page.offset, 1);
        assert_eq!(page.limit, 2);
    }

    struct MockTransaction;

    #[async_trait]
    impl Transaction for MockTransaction {
        async fn commit(self: Box<Self>) -> Result<(), RepositoryError> {
            Ok(())
        }
        async fn rollback(self: Box<Self>) -> Result<(), RepositoryError> {
            Ok(())
        }
    }

    struct MockUnitOfWork;

    #[async_trait]
    impl UnitOfWork for MockUnitOfWork {
        type Transaction = MockTransaction;

        async fn begin(&self) -> Result<MockTransaction, RepositoryError> {
            Ok(MockTransaction)
        }
    }

    #[tokio::test]
    async fn unit_of_work_owns_transaction_boundary() {
        let transaction = MockUnitOfWork.begin().await.unwrap();
        Box::new(transaction).commit().await.unwrap();
    }
}
