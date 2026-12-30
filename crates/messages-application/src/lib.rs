//! Chat application services. Commands use the domain; queries use only Read Store.

mod access;
mod authorize;
mod commands;
mod operation_result;
mod queries;
mod scan_secrets;

pub use access::{AccessVerdict, AccessVerdictClient};
pub use authorize::{prepare_recipients, require_write_verdicts, AuthorizedRecipients};
pub use commands::{
    AddAttachmentCommand, ApplicationError, ChatCommands, ReadMessageCommand, SendMessageCommand,
};
pub use operation_result::ChatOperationResult;
pub use queries::{ChatQueries, ChatQueryRepository, InboxPage, SearchQuery};
pub use scan_secrets::{ScanRange, SecretFinding, SecretScanReport};
