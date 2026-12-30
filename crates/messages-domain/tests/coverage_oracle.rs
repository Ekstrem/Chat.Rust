use std::{
    collections::BTreeSet,
    fs,
    path::{Path, PathBuf},
};

use regex::Regex;

fn manifest_path(relative: &str) -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join(relative)
}

fn read(relative: &str) -> String {
    fs::read_to_string(manifest_path(relative))
        .unwrap_or_else(|error| panic!("failed to read coverage oracle source {relative}: {error}"))
}

fn sorted(values: impl IntoIterator<Item = String>) -> Vec<String> {
    values
        .into_iter()
        .collect::<BTreeSet<_>>()
        .into_iter()
        .collect()
}

fn business_operations() -> Vec<String> {
    let aggregate = read("src/implementation/aggregate.rs");
    let contract = aggregate
        .split("pub trait ChatAggregate")
        .nth(1)
        .expect("ChatAggregate trait")
        .split("/// Message aggregate")
        .next()
        .expect("trait body");
    let signature = Regex::new(r"fn\s+([a-z_]+)\s*\([^;]*?\)\s*->\s*ChatResult\s*;").unwrap();
    sorted(
        signature
            .captures_iter(contract)
            .map(|capture| capture[1].to_owned()),
    )
}

fn invariants() -> Vec<String> {
    let specification = Regex::new(
        r"impl\s+BusinessOperationSpecification<Chat,\s*ChatAnemicModel>\s+for\s+([A-Za-z0-9_]+)",
    )
    .unwrap();
    let mut names = Vec::new();
    for entry in fs::read_dir(manifest_path("src/specifications")).unwrap() {
        let path = entry.unwrap().path();
        if path.extension().and_then(|value| value.to_str()) != Some("rs") {
            continue;
        }
        let source = fs::read_to_string(&path).unwrap();
        names.extend(
            specification
                .captures_iter(&source)
                .map(|capture| capture[1].to_owned()),
        );
    }
    sorted(names)
}

fn test_names() -> BTreeSet<String> {
    let attribute = Regex::new(r"#\[test\]\s*fn\s+([a-z0-9_]+)\s*\(").unwrap();
    let mut names = BTreeSet::new();
    for entry in fs::read_dir(manifest_path("tests")).unwrap() {
        let path = entry.unwrap().path();
        if path.extension().and_then(|value| value.to_str()) != Some("rs") {
            continue;
        }
        let source = fs::read_to_string(path).unwrap();
        names.extend(
            attribute
                .captures_iter(&source)
                .map(|capture| capture[1].to_owned()),
        );
    }
    names
}

#[test]
fn business_methods_and_invariants_have_mapped_tests() {
    let tests = test_names();
    let operations = [
        (
            "send_message",
            "valid_send_creates_event_and_all_value_objects",
            "cannot_send_over_an_existing_message",
        ),
        (
            "add_attachment",
            "attachment_and_read_success_include_result_role_and_no_warnings",
            "operations_on_missing_message_and_invalid_ids_fail",
        ),
        (
            "read_message",
            "attachment_and_read_success_include_result_role_and_no_warnings",
            "operations_on_missing_message_and_invalid_ids_fail",
        ),
    ];
    assert_eq!(
        business_operations(),
        sorted(operations.map(|(name, _, _)| name.to_owned()))
    );
    for (operation, happy, rejection) in operations {
        assert_ne!(happy, rejection, "{operation} needs distinct tests");
        assert!(
            tests.contains(happy),
            "missing {operation} happy test {happy}"
        );
        assert!(
            tests.contains(rejection),
            "missing {operation} rejection test {rejection}"
        );
    }

    let invariant_tests = [
        ("AddresseeValidator", "invalid_addressee_returns_to_reason"),
        (
            "ExistingMessageValidator",
            "operations_on_missing_message_and_invalid_ids_fail",
        ),
        (
            "MessageRootValidator",
            "send_message_rejects_missing_root_product_and_role",
        ),
        ("MessageTextValidator", "text_rules_match_dotnet_contract"),
        (
            "NewMessageValidator",
            "cannot_send_over_an_existing_message",
        ),
        (
            "SecretFreeSpecification",
            "send_message_rejects_all_dotnet_secret_vectors",
        ),
    ];
    assert_eq!(
        invariants(),
        sorted(invariant_tests.map(|(name, _)| name.to_owned()))
    );
    for (invariant, rejection) in invariant_tests {
        assert!(
            tests.contains(rejection),
            "missing {invariant} rejection test {rejection}"
        );
    }
}
