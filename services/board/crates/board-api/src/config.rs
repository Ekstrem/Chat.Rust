use std::collections::BTreeMap;

use board_contracts::{BoardOptions, BoardProjectOptions};

pub struct StandaloneConfig {
    pub database_url: String,
    pub jwt_signing_key: String,
    pub options: BoardOptions,
    pub enable_poller: bool,
    pub bind_addr: String,
}

impl StandaloneConfig {
    pub fn from_env() -> Result<Self, String> {
        let env = std::env::vars().collect::<BTreeMap<_, _>>();
        let database_url = normalize_database_url(&required(
            &env,
            &["CHAT_BOARD_POSTGRES_URL", "ConnectionStrings__BoardDb"],
        )?)?;
        let jwt_signing_key = required(&env, &["CHAT_JWT_SIGNING_KEY", "Jwt__SigningKey"])?;
        let mut projects = BTreeMap::<String, BTreeMap<String, String>>::new();
        for (key, value) in &env {
            let Some(rest) = key.strip_prefix("Board__Projects__") else {
                continue;
            };
            let mut segments = rest.split("__");
            let Some(product) = segments.next() else {
                continue;
            };
            let Some(field) = segments.next() else {
                continue;
            };
            let index = segments.next();
            if segments.next().is_some() {
                continue;
            }
            let field = index.map_or_else(|| field.to_owned(), |index| format!("{field}__{index}"));
            projects
                .entry(product.to_owned())
                .or_default()
                .insert(field, value.clone());
        }
        let projects = projects
            .into_iter()
            .map(|(product, values)| {
                let project = BoardProjectOptions {
                    repository_path: values.get("RepositoryPath").cloned().unwrap_or_default(),
                    branch: values.get("Branch").cloned().unwrap_or_default(),
                    card_paths: indexed(&values, "CardPaths"),
                    rules_epoch: parse(values.get("RulesEpoch"), 0, "Board RulesEpoch")?,
                    known_roles: indexed(&values, "KnownRoles"),
                    coordinator_role: values.get("CoordinatorRole").cloned(),
                };
                Ok((product, project))
            })
            .collect::<Result<BTreeMap<_, _>, String>>()?;
        let options = BoardOptions {
            projects,
            poll_seconds: parse(env.get("Board__PollSeconds"), 30, "Board PollSeconds")?,
            max_age_seconds: parse(env.get("Board__MaxAgeSeconds"), 120, "Board MaxAgeSeconds")?,
            parser_version: env
                .get("Board__ParserVersion")
                .cloned()
                .unwrap_or_else(|| "board-card-v1".into()),
            next_action_version: env
                .get("Board__NextActionVersion")
                .cloned()
                .unwrap_or_else(|| "board-next-v1".into()),
        };
        let enable_poller = match env.get("Board__EnablePoller").map(String::as_str) {
            None | Some("true" | "1") => true,
            Some("false" | "0") => false,
            Some(_) => return Err("Board EnablePoller must be boolean".into()),
        };
        Ok(Self {
            database_url,
            jwt_signing_key,
            options,
            enable_poller,
            bind_addr: env
                .get("CHAT_BIND_ADDR")
                .cloned()
                .unwrap_or_else(|| "0.0.0.0:8080".into()),
        })
    }
}

fn required(env: &BTreeMap<String, String>, names: &[&str]) -> Result<String, String> {
    names
        .iter()
        .find_map(|name| env.get(*name))
        .cloned()
        .ok_or_else(|| format!("Missing required config {}", names[0]))
}

fn indexed(values: &BTreeMap<String, String>, name: &str) -> Vec<String> {
    let mut result = Vec::new();
    for index in 0.. {
        let Some(value) = values.get(&format!("{name}__{index}")) else {
            break;
        };
        result.push(value.clone());
    }
    result
}

fn parse(value: Option<&String>, default: i64, name: &str) -> Result<i64, String> {
    value.map_or(Ok(default), |value| {
        value.parse().map_err(|_| format!("{name} must be integer"))
    })
}

fn normalize_database_url(value: &str) -> Result<String, String> {
    if value.contains("://") {
        return Ok(value.to_owned());
    }
    let values = value
        .split(';')
        .filter(|part| !part.trim().is_empty())
        .map(|part| {
            let (key, value) = part
                .split_once('=')
                .ok_or_else(|| "Invalid BoardDb connection string".to_owned())?;
            Ok((key.trim().to_ascii_lowercase(), value.trim().to_owned()))
        })
        .collect::<Result<BTreeMap<_, _>, String>>()?;
    let get = |key: &str| values.get(key).map(String::as_str);
    let host = get("host").ok_or_else(|| "BoardDb Host is required".to_owned())?;
    let database = get("database").ok_or_else(|| "BoardDb Database is required".to_owned())?;
    let username = get("username").ok_or_else(|| "BoardDb Username is required".to_owned())?;
    let port = get("port").unwrap_or("5432");
    let ssl = match get("ssl mode")
        .unwrap_or("Prefer")
        .to_ascii_lowercase()
        .as_str()
    {
        "disable" => "disable",
        "prefer" => "prefer",
        "require" => "require",
        "verifyca" | "verify-ca" => "verify-ca",
        "verifyfull" | "verify-full" => "verify-full",
        _ => return Err("Unsupported BoardDb SSL Mode".into()),
    };
    let host = if host.contains(':') && !host.starts_with('[') {
        format!("[{host}]")
    } else {
        host.to_owned()
    };
    let encode =
        |value: &str| url::form_urlencoded::byte_serialize(value.as_bytes()).collect::<String>();
    let password = get("password")
        .map(|password| format!(":{}", encode(password)))
        .unwrap_or_default();
    Ok(format!(
        "postgres://{}{password}@{host}:{port}/{}?sslmode={ssl}",
        encode(username),
        encode(database)
    ))
}

#[cfg(test)]
mod tests {
    use super::normalize_database_url;

    #[test]
    fn accepts_dotnet_npgsql_and_preserves_url() {
        assert_eq!(
            normalize_database_url(
                "Host=db;Port=5433;Database=BoardDb;Username=board;Password=p@ss;SSL Mode=Disable"
            )
            .unwrap(),
            "postgres://board:p%40ss@db:5433/BoardDb?sslmode=disable"
        );
        let url = "postgres://board@db/BoardDb?sslmode=disable";
        assert_eq!(normalize_database_url(url).unwrap(), url);
    }
}
