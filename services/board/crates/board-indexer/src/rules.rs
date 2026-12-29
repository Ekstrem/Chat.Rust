use std::path::{Component, Path, PathBuf};

use board_contracts::{dotnet_json_string, BoardOptions, BoardProjectOptions};
use sha2::{Digest, Sha256};

pub struct BoardRulesVersion;

impl BoardRulesVersion {
    pub fn compute(options: &BoardOptions, project: &BoardProjectOptions) -> String {
        let repository = full_path(&project.repository_path);
        Self::compute_with_repository(options, project, &repository)
    }

    pub fn compute_with_repository(
        options: &BoardOptions,
        project: &BoardProjectOptions,
        repository: &str,
    ) -> String {
        let mut paths = project.card_paths.clone();
        let mut roles = project.known_roles.clone();
        paths.sort_by_key(|value| value.encode_utf16().collect::<Vec<_>>());
        roles.sort_by_key(|value| value.encode_utf16().collect::<Vec<_>>());
        let paths = paths
            .iter()
            .map(|path| dotnet_json_string(path))
            .collect::<Vec<_>>()
            .join(",");
        let roles = roles
            .iter()
            .map(|role| dotnet_json_string(role))
            .collect::<Vec<_>>()
            .join(",");
        let coordinator = project
            .coordinator_role
            .as_deref()
            .map(dotnet_json_string)
            .unwrap_or_else(|| "null".into());
        let canonical = format!(
            "{{\"repository\":{},\"branch\":{},\"paths\":[{}],\"knownRoles\":[{}],\"parser\":{},\"nextAction\":{},\"coordinator\":{}}}",
            dotnet_json_string(repository), dotnet_json_string(&project.branch), paths, roles,
            dotnet_json_string(&options.parser_version), dotnet_json_string(&options.next_action_version), coordinator,
        );
        let digest = Sha256::digest(canonical.as_bytes());
        digest.iter().map(|byte| format!("{byte:02x}")).collect()
    }
}

fn full_path(path: &str) -> String {
    if windows_absolute(path) {
        return path.replace('/', "\\");
    }
    let path = Path::new(path);
    let absolute = if path.is_absolute() {
        path.to_path_buf()
    } else {
        std::env::current_dir().unwrap_or_default().join(path)
    };
    let mut normalized = PathBuf::new();
    for component in absolute.components() {
        match component {
            Component::CurDir => {}
            Component::ParentDir => {
                normalized.pop();
            }
            _ => normalized.push(component.as_os_str()),
        }
    }
    normalized.to_string_lossy().into_owned()
}

fn windows_absolute(path: &str) -> bool {
    let bytes = path.as_bytes();
    bytes.len() >= 3
        && bytes[0].is_ascii_alphabetic()
        && bytes[1] == b':'
        && matches!(bytes[2], b'/' | b'\\')
}
