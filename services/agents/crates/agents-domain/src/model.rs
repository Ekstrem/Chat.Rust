use dtf_seedworks::{uuid::Uuid, AnemicModel};

use crate::{AgentRoot, AgentState, SessionBinding};

#[derive(Debug, Clone, PartialEq, Eq, AnemicModel)]
#[bounded_context = "crate::Agents"]
#[anemic_model(empty = "is_default")]
pub struct AgentAnemicModel {
    pub id: Uuid,
    pub version: i64,
    pub command_name: String,
    pub subject_name: String,
    pub correlation_token: Uuid,
    #[vo(key = "Root")]
    pub root: AgentRoot,
    /// Empty VO represents .NET null SessionBinding in ChangedValueObjects.
    #[vo(key = "SessionBinding")]
    pub session_binding: SessionBinding,
    #[vo(key = "State")]
    pub state: AgentState,
    pub is_default: bool,
}

impl AgentAnemicModel {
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
            root: AgentRoot::empty(),
            session_binding: SessionBinding::empty(),
            state: AgentState::unbound(),
            is_default,
        }
    }

    pub fn binding(&self) -> Option<&SessionBinding> {
        (!self.session_binding.is_empty()).then_some(&self.session_binding)
    }
}

impl Default for AgentAnemicModel {
    fn default() -> Self {
        Self::new(Uuid::new_v4())
    }
}
