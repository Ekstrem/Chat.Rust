use agents_domain::{AgentAggregate, AgentAnemicModel, Aggregate};
use agents_domain_services::{agents_value_object_serializer, rehydrate, AgentReplayEvent};
use agents_internal_contracts::{agent_id, AgentOperationResult, AgentView, SessionView};
use dtf_seedworks::CommandToAggregate;
use serde::Deserialize;
use uuid::Uuid;

const VO_GOLDEN: &str =
    include_str!("../../../../../docs/Discovery/Agents/golden/vo-envelope.json");
const EVENTS_GOLDEN: &str =
    include_str!("../../../../../docs/Discovery/Agents/golden/domain-events.json");
const DTO_GOLDEN: &str = include_str!("../../../../../docs/Discovery/Agents/golden/api-dto.json");

#[test]
fn dotnet_vo_envelope_roundtrip_and_unknown_alias_rejection() {
    let serializer = agents_value_object_serializer();
    let values = serializer.deserialize(VO_GOLDEN).unwrap();
    assert_eq!(values.len(), 3);
    let encoded = serializer.serialize(&values).unwrap();
    let mut actual: Vec<serde_json::Value> = serde_json::from_str(&encoded).unwrap();
    let mut expected: Vec<serde_json::Value> = serde_json::from_str(VO_GOLDEN).unwrap();
    actual.sort_by_key(|entry| entry["key"].as_str().unwrap().to_owned());
    expected.sort_by_key(|entry| entry["key"].as_str().unwrap().to_owned());
    assert_eq!(actual, expected);
    assert!(serializer
        .deserialize(r#"[{"key":"State","type":"Arbitrary.State","payload":{"value":"Bound"}}]"#)
        .is_err());
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct EntryJson {
    id: Uuid,
    version: i64,
    correlation_token: Uuid,
    command_name: String,
    subject_name: String,
    changed_value_objects_json: String,
}

fn replay_events() -> (Uuid, Vec<AgentReplayEvent>) {
    let entries = serde_json::from_str::<Vec<EntryJson>>(EVENTS_GOLDEN).unwrap();
    let id = entries[0].id;
    let events = entries
        .into_iter()
        .map(|entry| AgentReplayEvent {
            version: entry.version,
            command_name: entry.command_name,
            subject_name: entry.subject_name,
            correlation_token: entry.correlation_token,
            changed_value_objects_json: entry.changed_value_objects_json,
        })
        .collect();
    (id, events)
}

fn sorted_envelope(payload: &str) -> serde_json::Value {
    let mut entries: Vec<serde_json::Value> = serde_json::from_str(payload).unwrap();
    entries.sort_by_key(|entry| entry["key"].as_str().unwrap().to_owned());
    serde_json::Value::Array(entries)
}

#[test]
fn rust_lifecycle_emits_the_same_changed_vo_envelopes_as_dotnet() {
    let golden = serde_json::from_str::<Vec<EntryJson>>(EVENTS_GOLDEN).unwrap();
    let first =
        Aggregate::create_instance(AgentAnemicModel::default_empty(agent_id("Chat", "@BE")))
            .register_session(
                &CommandToAggregate::commit(
                    golden[0].correlation_token,
                    "RegisterSession",
                    "@BE@Chat",
                    1_000,
                ),
                "Chat",
                "@BE",
                "session-a",
            );
    let second = Aggregate::create_instance(first.business_operation_data().model().clone())
        .deregister_session(&CommandToAggregate::commit(
            golden[1].correlation_token,
            "DeregisterSession",
            "@BE@Chat",
            2_000,
        ));
    let third = Aggregate::create_instance(second.business_operation_data().model().clone())
        .remove_agent(&CommandToAggregate::commit(
            golden[2].correlation_token,
            "RemoveAgent",
            "@EX@Chat",
            3_000,
        ));
    let serializer = agents_value_object_serializer();
    for (result, expected) in [&first, &second, &third].into_iter().zip(&golden) {
        assert_eq!(
            result.result(),
            agents_domain::DomainOperationResult::Success
        );
        let actual = serializer
            .serialize(&result.changed_value_objects())
            .unwrap();
        assert_eq!(
            sorted_envelope(&actual),
            sorted_envelope(&expected.changed_value_objects_json)
        );
    }
}

#[test]
fn replays_dotnet_full_lifecycle_and_exact_guid_layout() {
    assert_eq!(
        agent_id("Chat", "@BE").to_string(),
        "76d34eb4-1cff-966e-26d1-01791c1a5258"
    );
    let (id, events) = replay_events();
    assert_eq!(id, agent_id("Chat", "@BE"));
    let model = rehydrate(id, &events).unwrap().unwrap();
    assert_eq!(model.version, 3_000);
    assert!(model.state.is_removed());
    assert!(model.binding().is_none());
    assert_eq!(model.root.product, "Chat");
    assert_eq!(model.root.role, "@BE");
    assert_eq!(
        model.correlation_token.to_string(),
        "33333333-3333-3333-3333-333333333333"
    );
    assert!(rehydrate(id, &[]).unwrap().is_none());
}

#[test]
fn api_dto_null_omission_and_result_shape_match_dotnet() {
    let golden: serde_json::Value = serde_json::from_str(DTO_GOLDEN).unwrap();
    let id = agent_id("Chat", "@BE");
    let success = serde_json::to_value(AgentOperationResult {
        success: true,
        agent_id: id,
        reasons: vec![],
    })
    .unwrap();
    let bound = serde_json::to_value(AgentView {
        product: "Chat".into(),
        role: "@BE".into(),
        registered: true,
        session_id: Some("session-a".into()),
        registered_at: Some(1_000),
    })
    .unwrap();
    let unbound = serde_json::to_value(AgentView {
        product: "Chat".into(),
        role: "@BE".into(),
        registered: false,
        session_id: None,
        registered_at: None,
    })
    .unwrap();
    let session = serde_json::to_value(SessionView {
        product: "Chat".into(),
        role: "@BE".into(),
        session_id: "session-a".into(),
        registered_at: 1_000,
    })
    .unwrap();
    assert_eq!(success, golden["commandSuccess"]);
    assert_eq!(bound, golden["bound"]);
    assert_eq!(unbound, golden["unbound"]);
    assert_eq!(session, golden["currentSession"]);
    assert!(unbound.get("sessionId").is_none());
}
