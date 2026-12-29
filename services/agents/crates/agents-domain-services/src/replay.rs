use agents_domain::{AgentAnemicModel, AgentRoot, AgentState, SessionBinding};
use uuid::Uuid;

#[derive(Debug, Clone)]
pub struct AgentReplayEvent {
    pub version: i64,
    pub command_name: String,
    pub subject_name: String,
    pub correlation_token: Uuid,
    pub changed_value_objects_json: String,
}

pub fn rehydrate(
    id: Uuid,
    events: &[AgentReplayEvent],
) -> Result<Option<AgentAnemicModel>, String> {
    if events.is_empty() {
        return Ok(None);
    }
    let mut ordered = events.to_vec();
    ordered.sort_by_key(|event| event.version);
    let serializer = super::agents_value_object_serializer();
    let mut root = AgentRoot::empty();
    let mut binding = SessionBinding::empty();
    let mut state = AgentState::unbound();
    for event in &ordered {
        if event.changed_value_objects_json.trim().is_empty() {
            continue;
        }
        let values = serializer
            .deserialize(&event.changed_value_objects_json)
            .map_err(|error| error.to_string())?;
        if let Some(value) = values
            .get("Root")
            .and_then(|value| value.downcast_ref::<AgentRoot>())
        {
            root = value.clone();
        }
        if let Some(value) = values
            .get("SessionBinding")
            .and_then(|value| value.downcast_ref::<SessionBinding>())
        {
            binding = value.clone();
        }
        if let Some(value) = values
            .get("State")
            .and_then(|value| value.downcast_ref::<AgentState>())
        {
            state = value.clone();
        }
    }
    let last = ordered.last().unwrap();
    Ok(Some(AgentAnemicModel {
        id,
        version: last.version,
        command_name: last.command_name.clone(),
        subject_name: last.subject_name.clone(),
        correlation_token: last.correlation_token,
        root,
        session_binding: binding,
        state,
        is_default: false,
    }))
}
