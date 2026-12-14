//! Chat application services. Commands use the domain; queries use only Read Store.

mod commands;
mod operation_result;
mod queries;

pub use commands::{
    AddAttachmentCommand, ApplicationError, ChatCommands, ReadMessageCommand, SendMessageCommand,
};
pub use operation_result::ChatOperationResult;
pub use queries::{ChatQueries, ChatQueryRepository, InboxPage, SearchQuery};
