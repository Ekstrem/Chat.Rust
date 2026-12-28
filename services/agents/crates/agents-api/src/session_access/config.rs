use std::{
    collections::{HashMap, HashSet},
    env::VarError,
    sync::Arc,
};

use agents_domain::AgentRoot;
use agents_internal_contracts::AgentRegistrationReceipt;
use serde::Deserialize;
use sha2::{Digest, Sha256};

use super::{
    IssuedSessionAccess, SessionAccessBinding, SessionAccessIssuerError, SessionAccessRevision,
    SessionCredentialIssuer, SessionTokenIssuer, DEFAULT_SESSION_ACCESS_TTL_SECONDS,
};

const KNOWN_SESSION_ROLES: &[&str] = &[
    "@PO", "@AR", "@BE", "@MRD", "@PD", "@FE", "@DO", "@TE", "@TL", "@DR", "@LM", "@EX",
];

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SessionAccessConfigError(String);

impl SessionAccessConfigError {
    fn new(message: impl Into<String>) -> Self {
        Self(message.into())
    }
}

impl std::fmt::Display for SessionAccessConfigError {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.write_str(&self.0)
    }
}

impl std::error::Error for SessionAccessConfigError {}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct InvalidSessionMapping;

#[derive(Clone)]
pub struct SessionAccess {
    mapping: Arc<SessionAccessMap>,
    issuer: Arc<dyn SessionCredentialIssuer>,
}

impl SessionAccess {
    pub fn new(mapping: SessionAccessMap, issuer: Arc<dyn SessionCredentialIssuer>) -> Self {
        Self {
            mapping: Arc::new(mapping),
            issuer,
        }
    }

    pub fn from_env() -> Result<Option<Self>, SessionAccessConfigError> {
        if !issuer_enabled(std::env::var("CHAT_SESSION_ACCESS_ISSUER"))? {
            return Ok(None);
        }
        let mapping_path = required_env("CHAT_SESSION_ACCESS_MAP")?;
        let revision_path = required_env("CHAT_SESSION_ACCESS_REVISION")?;
        let bytes = std::fs::read(&mapping_path)
            .map_err(|_| SessionAccessConfigError::new("cannot read session access mapping"))?;
        let revision_bytes = std::fs::read(&revision_path)
            .map_err(|_| SessionAccessConfigError::new("cannot read session access revision"))?;
        let revision: SessionAccessRevision = serde_json::from_slice(&revision_bytes)
            .map_err(|_| SessionAccessConfigError::new("invalid session access revision JSON"))?;
        let mapping = SessionAccessMap::from_bytes(&bytes, revision)?;
        let key = std::env::var("CHAT_JWT_SIGNING_KEY")
            .or_else(|_| std::env::var("Jwt__SigningKey"))
            .map_err(|_| SessionAccessConfigError::new("session access signing key is required"))?;
        let ttl = std::env::var("CHAT_SESSION_ACCESS_TOKEN_TTL_SECONDS")
            .ok()
            .map(|value| {
                value
                    .parse::<u64>()
                    .map_err(|_| SessionAccessConfigError::new("invalid session access token TTL"))
            })
            .transpose()?
            .unwrap_or(DEFAULT_SESSION_ACCESS_TTL_SECONDS);
        let issuer = SessionTokenIssuer::new(&key, ttl)
            .map_err(|_| SessionAccessConfigError::new("invalid session access issuer"))?;
        Ok(Some(Self::new(mapping, Arc::new(issuer))))
    }

    pub fn resolve(
        &self,
        session_name: &str,
        product: &str,
        role: &str,
        session_id: &str,
    ) -> Result<SessionAccessBinding, InvalidSessionMapping> {
        self.mapping
            .resolve(session_name, product, role, session_id)
    }

    pub fn issue(
        &self,
        receipt: &AgentRegistrationReceipt,
    ) -> Result<IssuedSessionAccess, SessionAccessIssuerError> {
        self.issuer.issue(receipt)
    }
}

#[derive(Clone)]
pub struct SessionAccessMap {
    revision: SessionAccessRevision,
    sessions: HashMap<String, SessionAccessBinding>,
}

impl SessionAccessMap {
    pub fn from_bytes(
        bytes: &[u8],
        revision: SessionAccessRevision,
    ) -> Result<Self, SessionAccessConfigError> {
        let document = parse_document(bytes)?;
        validate_revision(&revision, &document, bytes)?;
        let mut sessions = HashMap::new();
        let mut identities = HashSet::new();
        for entry in document.sessions {
            if !valid_text(&entry.session_name)
                || !valid_text(&entry.product)
                || !KNOWN_SESSION_ROLES.contains(&entry.role.as_str())
                || !AgentRoot::create_instance(&entry.product, &entry.role).is_valid()
                || !identities.insert((entry.product.clone(), entry.role.clone()))
            {
                return Err(SessionAccessConfigError::new(
                    "invalid or duplicate session access entry",
                ));
            }
            let binding = SessionAccessBinding {
                session_name: entry.session_name.clone(),
                product: entry.product,
                role: entry.role,
            };
            if sessions.insert(entry.session_name, binding).is_some() {
                return Err(SessionAccessConfigError::new(
                    "duplicate session access name",
                ));
            }
        }
        Ok(Self { revision, sessions })
    }

    pub fn revision(&self) -> &SessionAccessRevision {
        &self.revision
    }

    pub fn resolve(
        &self,
        session_name: &str,
        product: &str,
        role: &str,
        session_id: &str,
    ) -> Result<SessionAccessBinding, InvalidSessionMapping> {
        if session_name.trim().is_empty()
            || session_id.trim().is_empty()
            || session_id.trim() != session_id
            || session_id.chars().any(char::is_control)
        {
            return Err(InvalidSessionMapping);
        }
        self.sessions
            .get(session_name)
            .filter(|binding| binding.product == product && binding.role == role)
            .cloned()
            .ok_or(InvalidSessionMapping)
    }
}

impl SessionAccessRevision {
    pub fn from_slice(bytes: &[u8]) -> Result<Self, SessionAccessConfigError> {
        serde_json::from_slice(bytes)
            .map_err(|_| SessionAccessConfigError::new("invalid session access revision JSON"))
    }

    pub fn for_mapping(
        source_commit: impl Into<String>,
        mapping_bytes: &[u8],
    ) -> Result<Self, SessionAccessConfigError> {
        let document = parse_document(mapping_bytes)?;
        let revision = Self {
            source_commit: source_commit.into(),
            schema_version: document.schema_version,
            mapping_version: document.mapping_version,
            sha256: sha256(mapping_bytes),
        };
        validate_revision(&revision, &document, mapping_bytes)?;
        Ok(revision)
    }
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct SessionAccessDocument {
    schema_version: u32,
    mapping_version: u64,
    sessions: Vec<SessionAccessEntry>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct SessionAccessEntry {
    session_name: String,
    product: String,
    role: String,
}

fn parse_document(bytes: &[u8]) -> Result<SessionAccessDocument, SessionAccessConfigError> {
    let document: SessionAccessDocument = serde_json::from_slice(bytes)
        .map_err(|_| SessionAccessConfigError::new("invalid session access mapping JSON"))?;
    if document.schema_version != 1 || document.mapping_version == 0 {
        return Err(SessionAccessConfigError::new(
            "unsupported session access mapping version",
        ));
    }
    Ok(document)
}

fn validate_revision(
    revision: &SessionAccessRevision,
    document: &SessionAccessDocument,
    bytes: &[u8],
) -> Result<(), SessionAccessConfigError> {
    if !is_lower_hex(&revision.source_commit, 40)
        || !is_lower_hex(&revision.sha256, 64)
        || revision.schema_version != 1
        || revision.schema_version != document.schema_version
        || revision.mapping_version != document.mapping_version
        || revision.sha256 != sha256(bytes)
    {
        return Err(SessionAccessConfigError::new(
            "session access revision does not match exact mapping",
        ));
    }
    Ok(())
}

fn sha256(bytes: &[u8]) -> String {
    format!("{:x}", Sha256::digest(bytes))
}

fn is_lower_hex(value: &str, length: usize) -> bool {
    value.len() == length
        && value
            .bytes()
            .all(|byte| byte.is_ascii_digit() || (b'a'..=b'f').contains(&byte))
}

fn valid_text(value: &str) -> bool {
    !value.is_empty()
        && !value
            .chars()
            .any(|character| character.is_whitespace() || character.is_control())
}

fn required_env(name: &str) -> Result<String, SessionAccessConfigError> {
    std::env::var(name)
        .ok()
        .filter(|value| !value.trim().is_empty())
        .ok_or_else(|| SessionAccessConfigError::new(format!("{name} is required")))
}

fn issuer_enabled(value: Result<String, VarError>) -> Result<bool, SessionAccessConfigError> {
    match value {
        Err(VarError::NotPresent) => Ok(false),
        Ok(value) if value == "true" => Ok(true),
        Ok(value) if value == "false" => Ok(false),
        _ => Err(SessionAccessConfigError::new(
            "CHAT_SESSION_ACCESS_ISSUER must be exactly true or false",
        )),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const SOURCE_COMMIT: &str = "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa";
    const MAPPING: &str = r#"{
      "schemaVersion":1,
      "mappingVersion":7,
      "sessions":[
        {"sessionName":"mrd-plans","product":"Chat","role":"@MRD"},
        {"sessionName":"pd-client","product":"Chat","role":"@PD"}
      ]
    }"#;

    fn revision() -> SessionAccessRevision {
        SessionAccessRevision::for_mapping(SOURCE_COMMIT, MAPPING.as_bytes()).unwrap()
    }

    fn mapping() -> SessionAccessMap {
        SessionAccessMap::from_bytes(MAPPING.as_bytes(), revision()).unwrap()
    }

    #[test]
    fn exact_mapping_accepts_only_canonical_identity_and_runtime_id() {
        let mapping = mapping();
        assert_eq!(
            mapping
                .resolve("mrd-plans", "Chat", "@MRD", "runtime-1")
                .unwrap()
                .session_name,
            "mrd-plans"
        );
        for (name, product, role, session) in [
            ("MRD-PLANS", "Chat", "@MRD", "runtime-1"),
            ("mrd-plan", "Chat", "@MRD", "runtime-1"),
            ("unknown", "Chat", "@MRD", "runtime-1"),
            ("mrd-plans", "XDiary", "@MRD", "runtime-1"),
            ("mrd-plans", "Chat", "@PD", "runtime-1"),
            ("mrd-plans", "Chat", "@MRD", ""),
            ("mrd-plans", "Chat", "@MRD", " runtime-1"),
        ] {
            assert!(mapping.resolve(name, product, role, session).is_err());
        }
    }

    #[test]
    fn mapping_rejects_duplicates_whitespace_unknown_and_composite_roles() {
        for sessions in [
            r#"[{"sessionName":"same","product":"Chat","role":"@MRD"},{"sessionName":"same","product":"Chat","role":"@PD"}]"#,
            r#"[{"sessionName":"one","product":"Chat","role":"@MRD"},{"sessionName":"two","product":"Chat","role":"@MRD"}]"#,
            r#"[{"sessionName":"bad name","product":"Chat","role":"@MRD"}]"#,
            r#"[{"sessionName":"one","product":"Chat","role":"@UNKNOWN"}]"#,
            r#"[{"sessionName":"one","product":"Chat","role":"@MRD@Chat"}]"#,
        ] {
            let bytes =
                format!(r#"{{"schemaVersion":1,"mappingVersion":1,"sessions":{sessions}}}"#);
            let revision = SessionAccessRevision::for_mapping(SOURCE_COMMIT, bytes.as_bytes())
                .unwrap_or_else(|_| SessionAccessRevision {
                    source_commit: SOURCE_COMMIT.into(),
                    schema_version: 1,
                    mapping_version: 1,
                    sha256: sha256(bytes.as_bytes()),
                });
            assert!(SessionAccessMap::from_bytes(bytes.as_bytes(), revision).is_err());
        }
    }

    #[test]
    fn revision_binds_source_schema_version_and_exact_file_hash() {
        let mapping = mapping();
        assert_eq!(mapping.revision().schema_version, 1);
        assert_eq!(mapping.revision().mapping_version, 7);
        assert_eq!(mapping.revision().source_commit, SOURCE_COMMIT);
        assert!(
            SessionAccessMap::from_bytes(MAPPING.as_bytes(), mapping.revision().clone()).is_ok()
        );
        assert!(SessionAccessMap::from_bytes(
            format!("{MAPPING}\n").as_bytes(),
            mapping.revision().clone()
        )
        .is_err());
        for invalid in [
            SessionAccessRevision {
                source_commit: "short".into(),
                ..mapping.revision().clone()
            },
            SessionAccessRevision {
                schema_version: 2,
                ..mapping.revision().clone()
            },
            SessionAccessRevision {
                mapping_version: 8,
                ..mapping.revision().clone()
            },
            SessionAccessRevision {
                sha256: "0".repeat(64),
                ..mapping.revision().clone()
            },
        ] {
            assert!(SessionAccessMap::from_bytes(MAPPING.as_bytes(), invalid).is_err());
        }
    }

    #[test]
    fn shipped_v1_mapping_has_a_valid_derivable_revision() {
        let bytes = include_bytes!("../../../../config/session-access.v1.json");
        let revision = SessionAccessRevision::for_mapping(SOURCE_COMMIT, bytes).unwrap();
        let mapping = SessionAccessMap::from_bytes(bytes, revision).unwrap();
        assert!(mapping
            .resolve("mrd-plans", "Chat", "@MRD", "runtime")
            .is_ok());
        assert!(mapping
            .resolve("pd-client", "Chat", "@PD", "runtime")
            .is_ok());
    }

    #[test]
    fn issuer_is_disabled_by_default_and_opt_in_is_exact() {
        assert!(!issuer_enabled(Err(VarError::NotPresent)).unwrap());
        assert!(!issuer_enabled(Ok("false".into())).unwrap());
        assert!(issuer_enabled(Ok("true".into())).unwrap());
        for invalid in ["TRUE", "1", "yes", ""] {
            assert!(issuer_enabled(Ok(invalid.into())).is_err());
        }
        assert!(issuer_enabled(Err(VarError::NotUnicode("x".into()))).is_err());
    }
}
