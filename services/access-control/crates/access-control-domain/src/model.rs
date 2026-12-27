use dtf_seedworks::{uuid::Uuid, AnemicModel};

use crate::{AccessManagerList, AgentAccessRoot, ReadAccess, TopicDelegationList, WriteAccess};

/// Complete immutable AgentAccess snapshot plus DTF command metadata.
#[derive(Debug, Clone, AnemicModel)]
#[bounded_context = "crate::AccessControl"]
#[anemic_model(empty = "is_default")]
pub struct AgentAccessAnemicModel {
    pub id: Uuid,
    pub version: i64,
    pub command_name: String,
    pub subject_name: String,
    pub correlation_token: Uuid,
    #[vo(key = "Root")]
    pub root: AgentAccessRoot,
    #[vo(key = "WriteAccess")]
    pub write_access: WriteAccess,
    #[vo(key = "ReadAccess")]
    pub read_access: ReadAccess,
    #[vo(key = "Delegations")]
    pub delegations: TopicDelegationList,
    #[vo(key = "Managers")]
    pub managers: AccessManagerList,
    /// Provider fallback must not emit a fictitious diff of empty VOs.
    pub is_default: bool,
}

impl AgentAccessAnemicModel {
    pub fn default_empty(id: Uuid) -> Self {
        Self::build(id, true)
    }

    pub fn empty(id: Uuid) -> Self {
        Self::default_empty(id)
    }

    pub fn create_instance(id: Uuid) -> Self {
        Self::new(id)
    }

    pub fn new(id: Uuid) -> Self {
        Self::build(id, false)
    }

    fn build(id: Uuid, is_default: bool) -> Self {
        Self {
            id,
            version: 0,
            command_name: String::new(),
            subject_name: String::new(),
            correlation_token: Uuid::nil(),
            root: AgentAccessRoot::empty(),
            write_access: WriteAccess::empty(),
            read_access: ReadAccess::empty(),
            delegations: TopicDelegationList::empty(),
            managers: AccessManagerList::empty(),
            is_default,
        }
    }
}

impl Default for AgentAccessAnemicModel {
    fn default() -> Self {
        Self::new(Uuid::new_v4())
    }
}
