use agents_domain::{AgentAnemicModel, AgentRoot, AgentState, SessionBinding};
use dtf_commandrepo_postgres::DomainEventEntry;
use dtf_seedworks::{JsonEnvelopeValueObjectSerializer, SerializationError};

pub struct AgentEventSerializer;

impl AgentEventSerializer {
    pub fn rehydrate(
        entries: &[DomainEventEntry],
        serializer: &JsonEnvelopeValueObjectSerializer,
    ) -> Result<Option<AgentAnemicModel>, SerializationError> {
        Self::rehydrate_states(entries, serializer).map(|mut states| states.pop())
    }

    pub fn rehydrate_states(
        entries: &[DomainEventEntry],
        serializer: &JsonEnvelopeValueObjectSerializer,
    ) -> Result<Vec<AgentAnemicModel>, SerializationError> {
        let Some(first) = entries.first() else {
            return Ok(Vec::new());
        };
        let mut model = AgentAnemicModel::default_empty(first.id);
        let mut ordered = entries.iter().collect::<Vec<_>>();
        ordered.sort_by_key(|entry| entry.version);
        let mut states = Vec::with_capacity(ordered.len());
        for entry in ordered {
            if entry.changed_value_objects_json.trim().is_empty() {
                model.is_default = false;
            } else {
                let changed = serializer.deserialize(&entry.changed_value_objects_json)?;
                if let Some(value) = changed
                    .get("Root")
                    .and_then(|value| value.downcast_ref::<AgentRoot>())
                {
                    model.root = value.clone();
                }
                if let Some(value) = changed
                    .get("SessionBinding")
                    .and_then(|value| value.downcast_ref::<SessionBinding>())
                {
                    model.session_binding = value.clone();
                }
                if let Some(value) = changed
                    .get("State")
                    .and_then(|value| value.downcast_ref::<AgentState>())
                {
                    model.state = value.clone();
                }
                model.is_default = false;
            }
            model.version = entry.version;
            model.command_name = entry.command_name.clone();
            model.subject_name = entry.subject_name.clone();
            model.correlation_token = entry.correlation_token;
            states.push(model.clone());
        }
        Ok(states)
    }
}
