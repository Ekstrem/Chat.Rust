fn production_dependencies() -> Vec<String> {
    let manifest = include_str!("../Cargo.toml");
    let dependencies = manifest
        .split("[dependencies]")
        .nth(1)
        .expect("production dependencies section")
        .lines()
        .take_while(|line| !line.trim_start().starts_with('['));

    dependencies
        .filter_map(|line| line.split_once('='))
        .map(|(name, _)| {
            name.trim()
                .strip_suffix(".workspace")
                .unwrap_or(name.trim())
                .to_owned()
        })
        .filter(|name| !name.is_empty())
        .collect()
}

#[test]
fn domain_dependencies_exclude_infrastructure() {
    let dependencies = production_dependencies();
    for forbidden in [
        "axum",
        "sqlx",
        "tokio",
        "reqwest",
        "messages-api",
        "messages-application",
        "messages-storage",
        "messages-domain-services",
        "dtf-commandrepo-postgres",
        "dtf-readrepo-postgres",
        "dtf-eventbus-inmemory",
        "dtf-eventbus-kafka",
        "dtf-eventbus-postgres",
    ] {
        assert!(
            !dependencies.iter().any(|name| name == forbidden),
            "domain must not depend on {forbidden}"
        );
    }
}

#[test]
fn domain_dtf_dependencies_are_seedworks_only() {
    let dtf = production_dependencies()
        .into_iter()
        .filter(|name| name.starts_with("dtf-"))
        .collect::<Vec<_>>();
    assert_eq!(dtf, ["dtf-seedworks"]);
}
