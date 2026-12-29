use board_contracts::{BoardOptions, BoardProjectOptions, BoardSourceCard};
use board_indexer::{BoardCardParser, BoardRulesVersion};

const PARSER_GOLDEN: &str =
    include_str!("../../../../../docs/Discovery/Board/golden/parser-cards.json");
const RULES_GOLDEN: &str =
    include_str!("../../../../../docs/Discovery/Board/golden/rules-version.json");

fn roles() -> Vec<String> {
    ["@LM", "@BE", "@AR"].into_iter().map(Into::into).collect()
}

#[test]
fn dotnet_parser_cards_and_rejections_match_exactly() {
    let golden: serde_json::Value = serde_json::from_str(PARSER_GOLDEN).unwrap();
    let parser = BoardCardParser;
    let inputs = [
        ("work", "cards/BE-001.md", "# BE-001 — Работа\n**Статус:** В работе\n**Исполнитель:** @BE\n"),
        ("review", "cards/BE-002.md", "# BE-002 — Проверка\n**Статус:** На проверке\n**Проверяет:** @AR\n"),
        ("bareAcceptedVerdict", "cards/BE-003.md", "# BE-003 — Вердикт\n**Статус:** На проверке\n**Проверяет:** @AR\n**Вердикт:** принято\n"),
        ("pause", "cards/BE-004.md", "# BE-004 — Пауза\n**Статус:** В паузе\n**Пауза:** ожидание\n**Разблокирует:** @LM\n"),
        ("todo", "cards/BE-005.md", "# BE-005 — Свободна\n**Статус:** ToDo\n"),
        ("closed", "cards/BE-006.md", "# BE-006 — Закрыта\n**Статус:** Закрыта\n"),
    ];
    for (name, path, markdown) in inputs {
        let expected: BoardSourceCard =
            serde_json::from_value(golden["cases"][name].clone()).unwrap();
        assert_eq!(
            parser.parse(path, markdown, Some("@LM"), &roles()).unwrap(),
            expected,
            "{name}"
        );
    }
    let invalid = [
        ("plainStatus", "# BE-001 — Legacy\nСтатус: ToDo\n"),
        ("nonCanonicalBold", "# BE-001 — Legacy\n**Статус**: ToDo\n"),
        ("unknownStatus", "# BE-001 — Legacy\n**Статус:** Неверный\n"),
        ("badFilename", "# BE-999 — Legacy\n**Статус:** ToDo\n"),
    ];
    for (name, markdown) in invalid {
        let error = parser
            .parse("cards/BE-001.md", markdown, Some("@LM"), &roles())
            .unwrap_err();
        assert_eq!(
            error.to_string(),
            golden["invalid"][name].as_str().unwrap(),
            "{name}"
        );
    }
}

#[test]
fn dotnet_rules_version_is_byte_compatible_and_epoch_is_not_hashed() {
    let golden: serde_json::Value = serde_json::from_str(RULES_GOLDEN).unwrap();
    let options = BoardOptions {
        projects: Default::default(),
        poll_seconds: 30,
        max_age_seconds: 120,
        parser_version: golden["parser"].as_str().unwrap().into(),
        next_action_version: golden["nextAction"].as_str().unwrap().into(),
    };
    let project = BoardProjectOptions {
        repository_path: golden["fullPath"].as_str().unwrap().into(),
        branch: golden["branch"].as_str().unwrap().into(),
        card_paths: serde_json::from_value(golden["paths"].clone()).unwrap(),
        rules_epoch: golden["epoch"].as_i64().unwrap(),
        known_roles: serde_json::from_value(golden["knownRoles"].clone()).unwrap(),
        coordinator_role: golden["coordinator"].as_str().map(Into::into),
    };
    let expected = golden["rulesVersion"].as_str().unwrap();
    assert_eq!(BoardRulesVersion::compute(&options, &project), expected);
    let mut new_epoch = project;
    new_epoch.rules_epoch += 1;
    assert_eq!(BoardRulesVersion::compute(&options, &new_epoch), expected);
}

#[test]
fn unknown_role_and_both_bare_verdicts_keep_safe_diagnostics() {
    let parser = BoardCardParser;
    let unknown = parser
        .parse(
            "cards/BE-001.md",
            "# BE-001 — Работа\n**Статус:** В работе\n**Исполнитель:** @UNKNOWN\n",
            Some("@LM"),
            &roles(),
        )
        .unwrap();
    assert_eq!(unknown.next_role, None);
    assert!(unknown.diagnostic.is_some());
    let known = parser
        .parse(
            "cards/BE-001.md",
            "# BE-001 — Работа\n**Статус:** В работе\n**Исполнитель:** @BE\n",
            Some("@LM"),
            &roles(),
        )
        .unwrap();
    assert_eq!(known.next_role.as_deref(), Some("@BE"));
    for verdict in ["принято", "доработка"] {
        let card = parser.parse(
            "cards/BE-001.md",
            &format!("# BE-001 — Поставка\n**Статус:** На проверке\n**Исполнитель:** @BE\n**Проверяет:** @AR\n**Вердикт:** {verdict}\n"),
            Some("@LM"), &roles(),
        ).unwrap();
        assert_eq!(card.next_role, None);
        assert!(card.diagnostic.is_some());
    }
}
