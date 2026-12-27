//! Board read-only projection contracts and .NET-compatible signed cursor.

use base64::{engine::general_purpose::URL_SAFE_NO_PAD, Engine};
use chrono::{DateTime, Utc};
use hmac::{Hmac, Mac};
use serde::{Deserialize, Serialize};
use sha2::Sha256;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BoardProjectOptions {
    pub repository_path: String,
    pub branch: String,
    pub card_paths: Vec<String>,
    pub rules_epoch: i64,
    pub known_roles: Vec<String>,
    pub coordinator_role: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BoardOptions {
    pub projects: std::collections::BTreeMap<String, BoardProjectOptions>,
    pub poll_seconds: i64,
    pub max_age_seconds: i64,
    pub parser_version: String,
    pub next_action_version: String,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct BoardSourceCard {
    pub card_id: String,
    pub title: String,
    pub status: String,
    pub source_path: String,
    pub next_action: Option<String>,
    pub next_role: Option<String>,
    pub block_reason: Option<String>,
    pub unblock_condition: Option<String>,
    pub diagnostic: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct BoardSnapshotDto {
    pub generation: i64,
    pub commit_sha: String,
    pub rules_version: String,
    pub published_at: DateTime<Utc>,
    pub last_checked_at: Option<DateTime<Utc>>,
    pub freshness: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct BoardCardDto {
    pub card_id: String,
    pub title: String,
    pub status: String,
    pub source_path: String,
    pub next_action: Option<String>,
    pub next_role: Option<String>,
    pub block_reason: Option<String>,
    pub unblock_condition: Option<String>,
    pub diagnostic: Option<String>,
}

impl From<BoardSourceCard> for BoardCardDto {
    fn from(card: BoardSourceCard) -> Self {
        Self {
            card_id: card.card_id,
            title: card.title,
            status: card.status,
            source_path: card.source_path,
            next_action: card.next_action,
            next_role: card.next_role,
            block_reason: card.block_reason,
            unblock_condition: card.unblock_condition,
            diagnostic: card.diagnostic,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct BoardListDto {
    pub snapshot: BoardSnapshotDto,
    pub items: Vec<BoardCardDto>,
    pub total: i64,
    pub next_cursor: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct BoardItemDto {
    pub snapshot: BoardSnapshotDto,
    pub item: BoardCardDto,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "PascalCase")]
pub struct CursorPayload {
    pub generation: i64,
    pub product: String,
    pub subject: String,
    pub filter: String,
    pub card_id: String,
}

#[derive(Debug, Clone)]
pub struct BoardCursorCodec {
    key: Vec<u8>,
}

#[derive(Debug, thiserror::Error)]
#[error("Некорректный cursor")]
pub struct BoardCursorError;

impl BoardCursorCodec {
    pub fn new(signing_key: &str) -> Result<Self, BoardCursorError> {
        if signing_key.len() < 32 || signing_key.trim().is_empty() {
            return Err(BoardCursorError);
        }
        Ok(Self {
            key: signing_key.as_bytes().to_vec(),
        })
    }

    pub fn encode(
        &self,
        generation: i64,
        product: &str,
        subject: &str,
        filter: &str,
        card_id: &str,
    ) -> String {
        let payload = format!(
            "{{\"Generation\":{generation},\"Product\":{},\"Subject\":{},\"Filter\":{},\"CardId\":{}}}",
            dotnet_json_string(product), dotnet_json_string(subject),
            dotnet_json_string(filter), dotnet_json_string(card_id),
        );
        let signature = self.sign(payload.as_bytes());
        format!(
            "{}.{}",
            URL_SAFE_NO_PAD.encode(payload.as_bytes()),
            URL_SAFE_NO_PAD.encode(signature)
        )
    }

    pub fn decode(&self, cursor: &str) -> Result<CursorPayload, BoardCursorError> {
        let mut parts = cursor.split('.');
        let payload = parts.next().ok_or(BoardCursorError)?;
        let signature = parts.next().ok_or(BoardCursorError)?;
        if parts.next().is_some() || payload.len() > 4096 || signature.len() > 100 {
            return Err(BoardCursorError);
        }
        let payload = URL_SAFE_NO_PAD
            .decode(payload)
            .map_err(|_| BoardCursorError)?;
        let signature = URL_SAFE_NO_PAD
            .decode(signature)
            .map_err(|_| BoardCursorError)?;
        let mut mac =
            <Hmac<Sha256> as Mac>::new_from_slice(&self.key).expect("HMAC accepts any key length");
        mac.update(&payload);
        mac.verify_slice(&signature).map_err(|_| BoardCursorError)?;
        let decoded: CursorPayload =
            serde_json::from_slice(&payload).map_err(|_| BoardCursorError)?;
        if decoded.card_id.trim().is_empty() {
            return Err(BoardCursorError);
        }
        Ok(decoded)
    }

    fn sign(&self, payload: &[u8]) -> Vec<u8> {
        let mut mac =
            <Hmac<Sha256> as Mac>::new_from_slice(&self.key).expect("HMAC accepts any key length");
        mac.update(payload);
        mac.finalize().into_bytes().to_vec()
    }
}

pub fn dotnet_json_string(value: &str) -> String {
    let encoded = serde_json::to_string(value).expect("string JSON serialization");
    let mut output = String::with_capacity(encoded.len());
    for character in encoded.chars() {
        if character.is_ascii() {
            output.push(character);
        } else {
            let mut units = [0u16; 2];
            for unit in character.encode_utf16(&mut units) {
                output.push_str(&format!("\\u{unit:04X}"));
            }
        }
    }
    output
}
