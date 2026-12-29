use access_control_domain::{
    AccessManagerList, AgentAccessAnemicModel, AgentAccessRoot, ReadAccess, TopicDelegationList,
    WriteAccess,
};
use dtf_commandrepo_postgres::DomainEventEntry;
use dtf_seedworks::{JsonEnvelopeValueObjectSerializer, SerializationError};

pub struct AccessEventSerializer;

impl AccessEventSerializer {
    pub fn rehydrate(
        entries: &[DomainEventEntry],
        serializer: &JsonEnvelopeValueObjectSerializer,
    ) -> Result<Option<AgentAccessAnemicModel>, SerializationError> {
        Self::rehydrate_states(entries, serializer).map(|mut states| states.pop())
    }

    pub fn rehydrate_states(
        entries: &[DomainEventEntry],
        serializer: &JsonEnvelopeValueObjectSerializer,
    ) -> Result<Vec<AgentAccessAnemicModel>, SerializationError> {
        let Some(first) = entries.first() else {
            return Ok(Vec::new());
        };
        let mut model = AgentAccessAnemicModel::default_empty(first.id);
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
                    .and_then(|value| value.downcast_ref::<AgentAccessRoot>())
                {
                    model.root = value.clone();
                }
                if let Some(value) = changed
                    .get("WriteAccess")
                    .and_then(|value| value.downcast_ref::<WriteAccess>())
                {
                    model.write_access = value.clone();
                }
                if let Some(value) = changed
                    .get("ReadAccess")
                    .and_then(|value| value.downcast_ref::<ReadAccess>())
                {
                    model.read_access = value.clone();
                }
                if let Some(value) = changed
                    .get("Delegations")
                    .and_then(|value| value.downcast_ref::<TopicDelegationList>())
                {
                    model.delegations = value.clone();
                }
                if let Some(value) = changed
                    .get("Managers")
                    .and_then(|value| value.downcast_ref::<AccessManagerList>())
                {
                    model.managers = value.clone();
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
