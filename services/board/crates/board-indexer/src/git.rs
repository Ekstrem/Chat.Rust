use std::path::Path;

use tokio::process::Command;

use crate::BoardIndexError;

#[derive(Clone)]
pub struct GitSnapshotReader;

impl GitSnapshotReader {
    pub async fn read_head(
        &self,
        repo_root: &str,
        branch: &str,
    ) -> Result<String, BoardIndexError> {
        validate_repository(repo_root)?;
        if branch.is_empty() {
            return Err(argument("A configured branch is required."));
        }
        let name = branch.strip_prefix("refs/heads/").unwrap_or(branch);
        if name.is_empty()
            || name.starts_with('-')
            || name.ends_with('/')
            || name.contains("..")
            || name.contains("@{")
            || name.split('/').any(|segment| {
                segment.is_empty()
                    || segment.starts_with('.')
                    || segment.ends_with('.')
                    || segment.to_ascii_lowercase().ends_with(".lock")
            })
            || !name
                .chars()
                .all(|ch| ch.is_ascii_alphanumeric() || matches!(ch, '/' | '-' | '_' | '.'))
        {
            return Err(argument("Invalid configured branch."));
        }
        let output = run_git(
            repo_root,
            &[
                "rev-parse",
                "--verify",
                "--end-of-options",
                &format!("refs/heads/{name}^{{commit}}"),
            ],
        )
        .await?;
        let sha =
            String::from_utf8(output.clone()).map_err(|_| argument("Expected UTF-8 git output"))?;
        let sha = sha.trim_end_matches(['\r', '\n']);
        validate_sha(sha)?;
        Ok(sha.to_ascii_lowercase())
    }

    pub async fn read_card_text(
        &self,
        repo_root: &str,
        commit_sha: &str,
        relative_path: &str,
    ) -> Result<String, BoardIndexError> {
        validate_repository(repo_root)?;
        validate_sha(commit_sha)?;
        validate_path(relative_path)?;
        let listing = run_git(
            repo_root,
            &[
                "ls-tree",
                "-r",
                "-z",
                "--full-tree",
                commit_sha,
                "--",
                relative_path,
            ],
        )
        .await?;
        let listing =
            String::from_utf8(listing).map_err(|_| invalid("Git tree listing is not UTF-8"))?;
        let entries = listing
            .split('\0')
            .filter(|entry| !entry.is_empty())
            .collect::<Vec<_>>();
        if entries.len() != 1 {
            return Err(invalid(&format!(
                "Expected one regular card at '{relative_path}'."
            )));
        }
        let entry = entries[0];
        let tab = entry.find('\t').ok_or_else(|| {
            invalid(&format!(
                "Card path is not an exact tree entry: '{relative_path}'."
            ))
        })?;
        if &entry[tab + 1..] != relative_path {
            return Err(invalid(&format!(
                "Card path is not an exact tree entry: '{relative_path}'."
            )));
        }
        let descriptor = entry[..tab].split_whitespace().collect::<Vec<_>>();
        if descriptor.len() != 3
            || descriptor[1] != "blob"
            || !matches!(descriptor[0], "100644" | "100755")
        {
            return Err(invalid(&format!(
                "Card must be an ordinary git file: '{relative_path}'."
            )));
        }
        validate_sha(descriptor[2])?;
        let bytes = run_git(repo_root, &["cat-file", "blob", descriptor[2]]).await?;
        String::from_utf8(bytes)
            .map_err(|_| invalid(&format!("Card is not strict UTF-8: '{relative_path}'.")))
    }
}

pub fn validate_path(relative_path: &str) -> Result<(), BoardIndexError> {
    if relative_path.trim().is_empty()
        || relative_path.starts_with('/')
        || relative_path.contains(['\\', ':'])
        || relative_path.contains("..")
        || relative_path
            .chars()
            .any(|ch| ch.is_control() || matches!(ch, '*' | '?' | '[' | ']' | '\0'))
        || relative_path
            .split('/')
            .any(|segment| segment.is_empty() || matches!(segment, "." | ".."))
    {
        return Err(argument(
            "Card path must be an exact relative git path without traversal or pathspec syntax.",
        ));
    }
    Ok(())
}

fn validate_repository(repo_root: &str) -> Result<(), BoardIndexError> {
    if repo_root.trim().is_empty()
        || !Path::new(repo_root).is_absolute()
        || !Path::new(repo_root).is_dir()
    {
        return Err(argument(
            "A trusted absolute repository directory is required.",
        ));
    }
    Ok(())
}

fn validate_sha(sha: &str) -> Result<(), BoardIndexError> {
    if !matches!(sha.len(), 40 | 64) || !sha.chars().all(|ch| ch.is_ascii_hexdigit()) {
        return Err(argument("Expected a full 40- or 64-digit hexadecimal SHA."));
    }
    Ok(())
}

async fn run_git(repo_root: &str, arguments: &[&str]) -> Result<Vec<u8>, BoardIndexError> {
    let output = Command::new("git")
        .arg("--no-optional-locks")
        .arg("-C")
        .arg(repo_root)
        .args(arguments)
        .current_dir(repo_root)
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::piped())
        .kill_on_drop(true)
        .output()
        .await
        .map_err(|error| BoardIndexError::Git(error.to_string()))?;
    if !output.status.success() {
        return Err(BoardIndexError::Git(format!(
            "Git read failed ({}): {}",
            output.status.code().unwrap_or(-1),
            String::from_utf8_lossy(&output.stderr)
        )));
    }
    Ok(output.stdout)
}

fn invalid(message: &str) -> BoardIndexError {
    BoardIndexError::InvalidData(message.into())
}
fn argument(message: &str) -> BoardIndexError {
    BoardIndexError::InvalidArgument(message.into())
}
