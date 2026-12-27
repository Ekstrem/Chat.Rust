use agents_domain::{AgentRoot, AgentState, SessionBinding};
use agents_internal_contracts::AgentReadModel;
use dtf_commandrepo_postgres::DomainEventEntry;
use dtf_seedworks::{JsonEnvelopeValueObjectSerializer, SerializationError, ValueObjectMap};

pub struct AgentProjectionWriter;

impl AgentProjectionWriter {
    pub fn apply(
        entry: &DomainEventEntry,
        serializer: &JsonEnvelopeValueObjectSerializer,
        existing: Option<&AgentReadModel>,
    ) -> Result<Option<AgentReadModel>, SerializationError> {
        let values = if entry.changed_value_objects_json.trim().is_empty() {
            ValueObjectMap::default()
        } else {
            serializer.deserialize(&entry.changed_value_objects_json)?
        };
        if existing.is_none() && values.is_empty() {
            return Ok(None);
        }
        Ok(Some(Self::build(
            entry.id,
            entry.version,
            &values,
            existing,
        )))
    }

    pub fn build(
        id: uuid::Uuid,
        version: i64,
        values: &ValueObjectMap,
        existing: Option<&AgentReadModel>,
    ) -> AgentReadModel {
        let root = values
            .get("Root")
            .and_then(|value| value.downcast_ref::<AgentRoot>());
        let binding = values
            .get("SessionBinding")
            .and_then(|value| value.downcast_ref::<SessionBinding>());
        let state = values
            .get("State")
            .and_then(|value| value.downcast_ref::<AgentState>())
            .map(|value| value.value.clone())
            .or_else(|| existing.map(|value| value.state.clone()))
            .unwrap_or_else(|| "Unbound".into());
        let (session_id, registered_at) = if state != "Bound" {
            (None, None)
        } else if let Some(binding) = binding {
            if binding.session_id.trim().is_empty() {
                (None, None)
            } else {
                (
                    Some(binding.session_id.clone()),
                    Some(binding.registered_at),
                )
            }
        } else {
            (
                existing.and_then(|value| value.session_id.clone()),
                existing.and_then(|value| value.registered_at),
            )
        };
        AgentReadModel {
            id,
            product: root
                .map(|value| value.product.clone())
                .or_else(|| existing.map(|value| value.product.clone()))
                .unwrap_or_default(),
            role: root
                .map(|value| value.role.clone())
                .or_else(|| existing.map(|value| value.role.clone()))
                .unwrap_or_default(),
            session_id,
            registered_at,
            state,
            version,
        }
    }
}
