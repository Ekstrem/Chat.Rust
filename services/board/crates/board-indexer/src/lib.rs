//! Read-only Git snapshot indexing and strict Board card parser.

mod git;
mod indexer;
mod parser;
mod rules;

pub use git::{validate_path, GitSnapshotReader};
pub use indexer::{poll_once, BoardIndexer, GitRead};
pub use parser::BoardCardParser;
pub use rules::BoardRulesVersion;

#[derive(Debug, thiserror::Error)]
pub enum BoardIndexError {
    #[error("{0}")]
    InvalidData(String),
    #[error("{0}")]
    InvalidArgument(String),
    #[error("{0}")]
    Git(String),
    #[error(transparent)]
    Board(#[from] board_storage::BoardError),
}
