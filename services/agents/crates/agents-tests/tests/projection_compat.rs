use agents_domain_services::agents_value_object_serializer;
use agents_internal_contracts::AgentReadModel;
use agents_storage::AgentProjectionWriter;
use chrono::{DateTime, Utc};
use dtf_commandrepo_postgres::DomainEventEntry;
use serde::Deserialize;
use uuid::Uuid;

const EVENTS_GOLDEN: &str =
    include_str!("../../../../../docs/Discovery/Agents/golden/domain-events.json");

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct EntryJson {
    id: Uuid,
    version: i64,
    correlation_token: Uuid,
    bounded_context: String,
    command_name: String,
    subject_name: String,
    changed_value_objects_json: String,
    result: String,
    created_at: DateTime<Utc>,
}

impl From<EntryJson> for DomainEventEntry {
    fn from(value: EntryJson) -> Self {
        Self {
            id: value.id,
            version: value.version,
            correlation_token: value.correlation_token,
            bounded_context: value.bounded_context,
            command_name: value.command_name,
            subject_name: value.subject_name,
            changed_value_objects_json: value.changed_value_objects_json,
            result: value.result,
            created_at: value.created_at,
        }
    }
}

fn entries() -> Vec<DomainEventEntry> {
    serde_json::from_str::<Vec<EntryJson>>(EVENTS_GOLDEN)
        .unwrap()
        .into_iter()
        .map(Into::into)
        .collect()
}

#[test]
fn lifecycle_projection_matches_clean_rebuild_and_clears_non_bound_sessions() {
    let serializer = agents_value_object_serializer();
    let mut current: Option<AgentReadModel> = None;
    let mut observed = Vec::new();
    for entry in entries() {
        current = AgentProjectionWriter::apply(&entry, &serializer, current.as_ref()).unwrap();
        observed.push(current.clone().unwrap());
    }
    assert_eq!(observed[0].state, "Bound");
    assert_eq!(observed[0].session_id.as_deref(), Some("session-a"));
    assert_eq!(observed[0].registered_at, Some(1_000));
    assert_eq!(observed[1].state, "Unbound");
    assert_eq!(observed[1].session_id, None);
    assert_eq!(observed[2].state, "Removed");
    assert_eq!(observed[2].session_id, None);
    assert_eq!(observed[2].version, 3_000);

    let mut rebuilt = None;
    for entry in entries() {
        rebuilt = AgentProjectionWriter::apply(&entry, &serializer, rebuilt.as_ref()).unwrap();
    }
    assert_eq!(current, rebuilt);
}

#[test]
fn empty_first_event_does_not_create_a_projection_row() {
    let mut entry = entries().remove(0);
    entry.changed_value_objects_json.clear();
    assert!(
        AgentProjectionWriter::apply(&entry, &agents_value_object_serializer(), None)
            .unwrap()
            .is_none()
    );
}
