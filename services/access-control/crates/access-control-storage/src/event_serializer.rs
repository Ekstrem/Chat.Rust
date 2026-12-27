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
        let Some(last) = entries.iter().max_by_key(|entry| entry.version) else {
            return Ok(None);
        };
        let mut model = AgentAccessAnemicModel::default_empty(last.id);
        let mut ordered = entries.iter().collect::<Vec<_>>();
        ordered.sort_by_key(|entry| entry.version);
        for entry in ordered {
            if entry.changed_value_objects_json.trim().is_empty() {
                continue;
            }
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
        }
        model.version = last.version;
        model.command_name = last.command_name.clone();
        model.subject_name = last.subject_name.clone();
        model.correlation_token = last.correlation_token;
        model.is_default = false;
        Ok(Some(model))
    }
}
