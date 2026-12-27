use agents_domain::{AgentRoot, SessionBinding};
use agents_internal_contracts::{deterministic_id, AgentRegistryEvent};
use dtf_commandrepo_postgres::DomainEventEntry;
use dtf_readrepo_postgres::map_sqlx_error;
use dtf_seedworks::{JsonEnvelopeValueObjectSerializer, RepositoryError, SerializationError};
use sqlx::{types::Json, PgPool};
use uuid::Uuid;

use crate::RegistryEventHub;

pub struct AgentRegistryFactory;

impl AgentRegistryFactory {
    pub fn from_entry(
        entry: &DomainEventEntry,
        serializer: &JsonEnvelopeValueObjectSerializer,
        existing_product: Option<&str>,
    ) -> Result<Option<AgentRegistryEvent>, SerializationError> {
        if entry.command_name != "RegisterSession" {
            return Ok(None);
        }
        if entry.changed_value_objects_json.trim().is_empty() {
            return Ok(None);
        }

        let values = serializer.deserialize(&entry.changed_value_objects_json)?;
        let root = values
            .get("Root")
            .and_then(|value| value.downcast_ref::<AgentRoot>());
        let binding = values
            .get("SessionBinding")
            .and_then(|value| value.downcast_ref::<SessionBinding>());
        let Some(binding) = binding.filter(|binding| !binding.session_id.trim().is_empty()) else {
            return Ok(None);
        };
        let product = match root {
            Some(root) => Some(root.product.as_str()),
            None => existing_product,
        };
        let Some(product) = product.filter(|product| !product.trim().is_empty()) else {
            return Ok(None);
        };

        Ok(Some(AgentRegistryEvent {
            event_id: registry_event_id(AgentRegistryEvent::REGISTERED_TYPE, entry),
            event_type: AgentRegistryEvent::REGISTERED_TYPE.to_owned(),
            occurred_at: entry.version,
            version: entry.version,
            product: product.to_owned(),
            role: root
                .map(|root| root.role.clone())
                .unwrap_or_else(|| entry.subject_name.clone()),
            session_id: Some(binding.session_id.clone()),
            registered_at: Some(binding.registered_at),
            correlation_id: Some(entry.correlation_token),
        }))
    }

    pub fn from_deregister(entry: &DomainEventEntry, product: &str) -> Option<AgentRegistryEvent> {
        if entry.command_name != "DeregisterSession" {
            return None;
        }

        Some(AgentRegistryEvent {
            event_id: registry_event_id(AgentRegistryEvent::DEREGISTERED_TYPE, entry),
            event_type: AgentRegistryEvent::DEREGISTERED_TYPE.to_owned(),
            occurred_at: entry.version,
            version: entry.version,
            product: product.to_owned(),
            role: entry.subject_name.clone(),
            session_id: None,
            registered_at: None,
            correlation_id: Some(entry.correlation_token),
        })
    }
}

fn registry_event_id(event_type: &str, entry: &DomainEventEntry) -> Uuid {
    let id = entry.id.simple().to_string();
    let version = entry.version.to_string();
    deterministic_id(&[event_type, &id, &version])
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RegistryStoredEvent {
    pub sequence: i64,
    pub event: AgentRegistryEvent,
}

/// Durable registry journal, idempotent by the deterministic event ID.
#[derive(Clone)]
pub struct RegistryEventLog {
    pool: PgPool,
    hub: RegistryEventHub,
}

impl RegistryEventLog {
    pub fn new(pool: PgPool) -> Self {
        Self::with_hub(pool, RegistryEventHub::new(256))
    }

    pub fn with_hub(pool: PgPool, hub: RegistryEventHub) -> Self {
        Self { pool, hub }
    }

    pub async fn append(
        &self,
        event: &AgentRegistryEvent,
    ) -> Result<RegistryStoredEvent, RepositoryError> {
        let payload = serde_json::to_value(event).map_err(|error| {
            RepositoryError::Failure(format!("serialize Agent registry event: {error}"))
        })?;
        let sequence = sqlx::query_scalar::<_, i64>(
            r#"INSERT INTO "ReadModel"."registry_events" ("Id", "Payload")
               VALUES ($1, $2)
               ON CONFLICT ("Id") DO NOTHING
               RETURNING "Sequence""#,
        )
        .bind(event.event_id)
        .bind(payload)
        .fetch_optional(&self.pool)
        .await
        .map_err(|error| map_sqlx_error("append Agent registry event", error))?;

        if let Some(sequence) = sequence {
            let stored = RegistryStoredEvent {
                sequence,
                event: event.clone(),
            };
            self.hub.publish(stored.clone());
            return Ok(stored);
        }

        self.get(event.event_id).await?.ok_or_else(|| {
            RepositoryError::Failure(format!(
                "Agent registry event {} disappeared during idempotent append",
                event.event_id
            ))
        })
    }

    pub async fn replay_after(
        &self,
        after: Option<i64>,
        product: &str,
    ) -> Result<Vec<RegistryStoredEvent>, RepositoryError> {
        let rows = sqlx::query_as::<_, (i64, Json<AgentRegistryEvent>)>(
            r#"SELECT "Sequence", "Payload"
               FROM "ReadModel"."registry_events"
               WHERE "Sequence" > $1 AND "Payload"->>'product' = $2
               ORDER BY "Sequence" ASC"#,
        )
        .bind(after.unwrap_or(0))
        .bind(product)
        .fetch_all(&self.pool)
        .await
        .map_err(|error| map_sqlx_error("replay Agent registry events", error))?;
        Ok(rows
            .into_iter()
            .map(|(sequence, Json(event))| RegistryStoredEvent { sequence, event })
            .collect())
    }

    pub async fn get(&self, id: Uuid) -> Result<Option<RegistryStoredEvent>, RepositoryError> {
        let row = sqlx::query_as::<_, (i64, Json<AgentRegistryEvent>)>(
            r#"SELECT "Sequence", "Payload"
               FROM "ReadModel"."registry_events"
               WHERE "Id" = $1"#,
        )
        .bind(id)
        .fetch_optional(&self.pool)
        .await
        .map_err(|error| map_sqlx_error("load Agent registry event", error))?;
        Ok(row.map(|(sequence, Json(event))| RegistryStoredEvent { sequence, event }))
    }

    pub async fn count(&self) -> Result<i64, RepositoryError> {
        sqlx::query_scalar::<_, i64>(r#"SELECT COUNT(*) FROM "ReadModel"."registry_events""#)
            .fetch_one(&self.pool)
            .await
            .map_err(|error| map_sqlx_error("count Agent registry events", error))
    }

    pub async fn find_product_by_reserved_session(
        &self,
        role: &str,
        session_id: &str,
    ) -> Result<Option<String>, RepositoryError> {
        sqlx::query_scalar(
            r#"SELECT "Product" FROM "ReadModel"."agent_session_reservations"
               WHERE "Role" = $1 AND "SessionId" = $2"#,
        )
        .bind(role)
        .bind(session_id)
        .fetch_optional(&self.pool)
        .await
        .map_err(|error| map_sqlx_error("find Agent product by reserved session", error))
    }

    pub async fn find_product_by_agent_id(
        &self,
        id: Uuid,
    ) -> Result<Option<String>, RepositoryError> {
        sqlx::query_scalar(r#"SELECT "Product" FROM "ReadModel"."agents" WHERE "Id" = $1"#)
            .bind(id)
            .fetch_optional(&self.pool)
            .await
            .map_err(|error| map_sqlx_error("find Agent product by id", error))
    }
}

#[cfg(test)]
mod tests {
    use agents_domain_services::agents_value_object_serializer;
    use chrono::Utc;
    use dtf_seedworks::ValueObjectMap;

    use super::*;

    fn entry(command_name: &str, changed_value_objects_json: String) -> DomainEventEntry {
        DomainEventEntry {
            id: Uuid::parse_str("10000000-0000-0000-0000-000000000001").unwrap(),
            version: 42,
            correlation_token: Uuid::parse_str("20000000-0000-0000-0000-000000000002").unwrap(),
            bounded_context: "Agents".to_owned(),
            command_name: command_name.to_owned(),
            subject_name: "@Subject".to_owned(),
            changed_value_objects_json,
            result: "Success".to_owned(),
            created_at: Utc::now(),
        }
    }

    fn envelope(root: Option<AgentRoot>, binding: Option<SessionBinding>) -> String {
        let serializer = agents_value_object_serializer();
        let mut values = ValueObjectMap::new();
        if let Some(root) = root {
            values.insert("Root".to_owned(), Box::new(root));
        }
        if let Some(binding) = binding {
            values.insert("SessionBinding".to_owned(), Box::new(binding));
        }
        serializer.serialize(&values).unwrap()
    }

    #[test]
    fn register_uses_diff_identity_binding_and_deterministic_id() {
        let serializer = agents_value_object_serializer();
        let entry = entry(
            "RegisterSession",
            envelope(
                Some(AgentRoot::create_instance("Chat", "@Root")),
                Some(SessionBinding::create_instance("session-1", 1234)),
            ),
        );

        let event = AgentRegistryFactory::from_entry(&entry, &serializer, Some("Ignored"))
            .unwrap()
            .unwrap();

        assert_eq!(
            event.event_id,
            deterministic_id(&[
                AgentRegistryEvent::REGISTERED_TYPE,
                "10000000000000000000000000000001",
                "42",
            ])
        );
        assert_eq!(event.event_type, AgentRegistryEvent::REGISTERED_TYPE);
        assert_eq!(event.occurred_at, 42);
        assert_eq!(event.version, 42);
        assert_eq!(event.product, "Chat");
        assert_eq!(event.role, "@Root");
        assert_eq!(event.session_id.as_deref(), Some("session-1"));
        assert_eq!(event.registered_at, Some(1234));
        assert_eq!(event.correlation_id, Some(entry.correlation_token));
    }

    #[test]
    fn rebind_uses_existing_product_and_subject_without_root_in_diff() {
        let serializer = agents_value_object_serializer();
        let entry = entry(
            "RegisterSession",
            envelope(
                None,
                Some(SessionBinding::create_instance("session-2", 5678)),
            ),
        );

        assert!(AgentRegistryFactory::from_entry(&entry, &serializer, None)
            .unwrap()
            .is_none());
        let event = AgentRegistryFactory::from_entry(&entry, &serializer, Some("Chat"))
            .unwrap()
            .unwrap();
        assert_eq!(event.product, "Chat");
        assert_eq!(event.role, "@Subject");
    }

    #[test]
    fn register_requires_nonempty_binding_and_product() {
        let serializer = agents_value_object_serializer();
        let blank_binding = entry(
            "RegisterSession",
            envelope(None, Some(SessionBinding::create_instance("  ", 1234))),
        );
        assert!(
            AgentRegistryFactory::from_entry(&blank_binding, &serializer, Some("Chat"))
                .unwrap()
                .is_none()
        );

        let missing_product = entry(
            "RegisterSession",
            envelope(
                None,
                Some(SessionBinding::create_instance("session-1", 1234)),
            ),
        );
        assert!(
            AgentRegistryFactory::from_entry(&missing_product, &serializer, Some("  "))
                .unwrap()
                .is_none()
        );
    }

    #[test]
    fn deregister_has_no_session_fields_and_other_commands_are_ignored() {
        let serializer = agents_value_object_serializer();
        let deregister = entry("DeregisterSession", "not deserialized".to_owned());
        let event = AgentRegistryFactory::from_deregister(&deregister, "Chat").unwrap();

        assert_eq!(event.event_type, AgentRegistryEvent::DEREGISTERED_TYPE);
        assert_eq!(event.occurred_at, deregister.version);
        assert_eq!(event.version, deregister.version);
        assert_eq!(event.product, "Chat");
        assert_eq!(event.role, "@Subject");
        assert_eq!(event.session_id, None);
        assert_eq!(event.registered_at, None);
        assert_eq!(event.correlation_id, Some(deregister.correlation_token));

        let remove = entry("Remove", "not json".to_owned());
        assert!(
            AgentRegistryFactory::from_entry(&remove, &serializer, Some("Chat"))
                .unwrap()
                .is_none()
        );
        assert!(AgentRegistryFactory::from_deregister(&remove, "Chat").is_none());
    }

    #[test]
    fn register_propagates_envelope_deserialization_errors() {
        let serializer = agents_value_object_serializer();
        let entry = entry("RegisterSession", "not json".to_owned());
        assert!(AgentRegistryFactory::from_entry(&entry, &serializer, Some("Chat")).is_err());
    }
}
