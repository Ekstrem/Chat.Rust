use access_control_domain_services::access_control_value_object_serializer;
use access_control_internal_contracts::agent_access_id;
use access_control_storage::{AccessEventSerializer, AccessProjectionWriter};
use chrono::{DateTime, Utc};
use dtf_commandrepo_postgres::DomainEventEntry;
use serde::Deserialize;
use uuid::Uuid;

const VO_GOLDEN: &str =
    include_str!("../../../../../docs/Discovery/AccessControl/golden/vo-envelope.json");
const EVENTS_GOLDEN: &str =
    include_str!("../../../../../docs/Discovery/AccessControl/golden/domain-events.json");

#[test]
fn reads_and_rewrites_dotnet_value_object_envelope() {
    let serializer = access_control_value_object_serializer();
    let values = serializer.deserialize(VO_GOLDEN).unwrap();
    assert_eq!(values.len(), 5);
    let encoded = serializer.serialize(&values).unwrap();
    let mut actual: Vec<serde_json::Value> = serde_json::from_str(&encoded).unwrap();
    let mut expected: Vec<serde_json::Value> = serde_json::from_str(VO_GOLDEN).unwrap();
    actual.sort_by_key(|entry| entry["key"].as_str().unwrap().to_owned());
    expected.sort_by_key(|entry| entry["key"].as_str().unwrap().to_owned());
    assert_eq!(actual, expected);
}

#[test]
fn rejects_unknown_value_object_aliases() {
    let error = access_control_value_object_serializer()
        .deserialize(r#"[{"key":"Root","type":"Arbitrary.Type","payload":{}}]"#)
        .unwrap_err();
    assert!(error.to_string().contains("Arbitrary.Type"));
}

#[derive(Debug, Deserialize)]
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

#[test]
fn replays_full_dotnet_domain_event_sequence() {
    let entries = serde_json::from_str::<Vec<EntryJson>>(EVENTS_GOLDEN)
        .unwrap()
        .into_iter()
        .map(DomainEventEntry::from)
        .collect::<Vec<_>>();
    let states = AccessEventSerializer::rehydrate_states(
        &entries,
        &access_control_value_object_serializer(),
    )
    .unwrap();
    assert_eq!(states.len(), 3);
    assert_eq!(states[0].version, 1_796_700_000_000);
    assert_eq!(states[2].version, 1_796_700_000_020);
    let model =
        AccessEventSerializer::rehydrate(&entries, &access_control_value_object_serializer())
            .unwrap()
            .unwrap();
    assert_eq!(model.id, agent_access_id("Chat", "@BE"));
    assert_eq!(model.root.product, "Chat");
    assert_eq!(model.root.role, "@BE");
    assert_eq!(model.write_access.targets.len(), 1);
    assert_eq!(model.read_access.targets.len(), 1);
    assert_eq!(model.delegations.items.len(), 1);
    assert_eq!(model.managers.items.len(), 2);
    assert_eq!(model.version, 1_796_700_000_020);
    assert_eq!(model.command_name, "GrantReadAccess");
    assert_eq!(
        model.correlation_token.to_string(),
        "33333333-3333-3333-3333-333333333333"
    );
    assert!(!model.is_default);
}

#[test]
fn empty_event_list_has_no_state() {
    assert!(
        AccessEventSerializer::rehydrate(&[], &access_control_value_object_serializer())
            .unwrap()
            .is_none()
    );
}

#[test]
fn incremental_projection_matches_clean_rebuild_and_emits_audit_once() {
    let entries = serde_json::from_str::<Vec<EntryJson>>(EVENTS_GOLDEN)
        .unwrap()
        .into_iter()
        .map(DomainEventEntry::from)
        .collect::<Vec<_>>();
    let serializer = access_control_value_object_serializer();
    let mut current = None;
    let mut audit = Vec::new();
    for entry in &entries {
        let (row, mut changes) =
            AccessProjectionWriter::apply(entry, &serializer, current.as_ref())
                .unwrap()
                .unwrap();
        assert!(changes.len() <= 1);
        audit.append(&mut changes);
        current = Some(row);
    }
    let mut rebuilt = None;
    for entry in &entries {
        rebuilt = AccessProjectionWriter::apply(entry, &serializer, rebuilt.as_ref())
            .unwrap()
            .map(|(row, _)| row);
    }
    assert_eq!(current, rebuilt);
    let current = current.unwrap();
    assert_eq!(current.product, "Chat");
    assert_eq!(current.role, "@BE");
    assert_eq!(current.version, 1_796_700_000_020);
    assert_eq!(audit.len(), 1);
    assert_eq!(audit[0].action, "delegated");
    assert_eq!(audit[0].delegation.topic_id, "MRD-001");
}

#[test]
fn empty_first_event_does_not_create_a_projection_row() {
    let mut source = serde_json::from_str::<Vec<EntryJson>>(EVENTS_GOLDEN)
        .unwrap()
        .remove(0);
    source.changed_value_objects_json.clear();
    assert!(AccessProjectionWriter::apply(
        &DomainEventEntry::from(source),
        &access_control_value_object_serializer(),
        None
    )
    .unwrap()
    .is_none());
}
