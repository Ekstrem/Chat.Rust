use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct SessionAccessRevision {
    pub source_commit: String,
    pub schema_version: u32,
    pub mapping_version: u64,
    pub sha256: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SessionAccessBinding {
    pub session_name: String,
    pub product: String,
    pub role: String,
}
