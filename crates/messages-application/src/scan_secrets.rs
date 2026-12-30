//! Historical Read Store secret scanning with cross-pattern excerpt masking.

use messages_internal_contracts::{AddresseeView, MessageReadModel};
use regex::Regex;
use serde::{Deserialize, Serialize};
use std::{
    sync::OnceLock,
    time::{SystemTime, UNIX_EPOCH},
};
use uuid::Uuid;

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SecretFinding {
    pub message_id: Uuid,
    pub timestamp: i64,
    pub product: String,
    pub from: String,
    pub to: Vec<AddresseeView>,
    pub pattern_id: String,
    pub severity: String,
    pub excerpt: String,
    pub action: String,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ScanRange {
    pub since: Option<i64>,
    pub product: Option<String>,
    pub role: Option<String>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SecretScanReport {
    pub scanned_at: i64,
    pub scanned_count: i32,
    pub range: ScanRange,
    pub findings: Vec<SecretFinding>,
    pub incomplete: bool,
}

#[derive(Clone, Copy)]
enum PatternKind {
    GitHub,
    Ssh,
    Aws,
    Jwt,
    Keyword,
    Bearer,
    Connection,
    Base64,
}
struct PatternSpec {
    kind: PatternKind,
    id: &'static str,
    severity: &'static str,
    action: &'static str,
}
const PATTERNS: [PatternSpec; 8] = [
    PatternSpec {
        kind: PatternKind::GitHub,
        id: "format.ghp",
        severity: "high",
        action: "ротировать GitHub-токен",
    },
    PatternSpec {
        kind: PatternKind::Ssh,
        id: "format.ssh_key",
        severity: "high",
        action: "ротировать приватный ключ",
    },
    PatternSpec {
        kind: PatternKind::Aws,
        id: "format.aws",
        severity: "high",
        action: "ротировать AWS access key",
    },
    PatternSpec {
        kind: PatternKind::Jwt,
        id: "format.jwt",
        severity: "high",
        action: "ротировать JWT-токен",
    },
    PatternSpec {
        kind: PatternKind::Keyword,
        id: "keyword.secret",
        severity: "medium",
        action: "проверить и ротировать секрет",
    },
    PatternSpec {
        kind: PatternKind::Bearer,
        id: "keyword.bearer",
        severity: "medium",
        action: "проверить и ротировать Bearer-токен",
    },
    PatternSpec {
        kind: PatternKind::Connection,
        id: "format.connection_string",
        severity: "medium",
        action: "ротировать учётные данные подключения",
    },
    PatternSpec {
        kind: PatternKind::Base64,
        id: "format.base64",
        severity: "high",
        action: "проверить: возможно тело приватного ключа",
    },
];

#[derive(Clone, Copy, Debug)]
struct MatchRange {
    full_start: usize,
    full_end: usize,
    value_start: usize,
    value_end: usize,
}

pub(crate) fn scan_messages(
    rows: &[MessageReadModel],
    since: Option<i64>,
    product: Option<String>,
    role: Option<String>,
) -> SecretScanReport {
    let mut findings = Vec::new();
    for row in rows {
        if row.text.trim().is_empty() {
            continue;
        }
        let all_ranges = collect_ranges(&row.text);
        for pattern in &PATTERNS {
            for found in matches(pattern.kind, &row.text) {
                let context_start = found.full_start.saturating_sub(20);
                let mut context_end = found.full_end.saturating_add(20).min(row.text.len());
                while context_end > 0 && !row.text.is_char_boundary(context_end) {
                    context_end -= 1;
                }
                let context_start = floor_char_boundary(&row.text, context_start);
                let mut excerpt = row.text[context_start..context_end].to_owned();
                let mut overlapping = all_ranges
                    .iter()
                    .filter(|range| {
                        range.value_start < context_end && range.value_end > context_start
                    })
                    .collect::<Vec<_>>();
                overlapping.sort_by_key(|range| std::cmp::Reverse(range.value_start));
                for range in overlapping {
                    let rel_start = range
                        .value_start
                        .saturating_sub(context_start)
                        .min(excerpt.len());
                    let rel_end = range
                        .value_end
                        .saturating_sub(context_start)
                        .min(excerpt.len());
                    if rel_start < rel_end
                        && rel_start < excerpt.len()
                        && excerpt.is_char_boundary(rel_start)
                        && excerpt.is_char_boundary(rel_end)
                    {
                        excerpt.replace_range(rel_start..rel_end, "••••");
                    }
                }
                findings.push(SecretFinding {
                    message_id: row.id,
                    timestamp: row.timestamp,
                    product: row.product.clone(),
                    from: row.role.clone(),
                    to: row.to.clone(),
                    pattern_id: pattern.id.into(),
                    severity: pattern.severity.into(),
                    excerpt,
                    action: pattern.action.into(),
                });
            }
        }
    }
    SecretScanReport {
        scanned_at: SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap_or_default()
            .as_millis() as i64,
        scanned_count: rows.len() as i32,
        range: ScanRange {
            since,
            product,
            role,
        },
        findings,
        incomplete: false,
    }
}

fn collect_ranges(text: &str) -> Vec<MatchRange> {
    let mut ranges = Vec::new();
    for pattern in &PATTERNS {
        ranges.extend(matches(pattern.kind, text));
    }
    ranges
}

fn matches(kind: PatternKind, text: &str) -> Vec<MatchRange> {
    let mut matches = match kind {
        PatternKind::GitHub => regex_matches(github(), text),
        PatternKind::Ssh => regex_matches(ssh(), text),
        PatternKind::Aws => regex_matches(aws(), text),
        PatternKind::Jwt => regex_matches(jwt(), text),
        PatternKind::Bearer => regex_matches(bearer(), text),
        PatternKind::Connection => regex_matches(connection(), text),
        PatternKind::Keyword => keyword_matches(text),
        PatternKind::Base64 => regex_matches(base64(), text),
    };
    if matches!(kind, PatternKind::Base64) {
        matches.retain(|found| {
            let before_ok = found.full_start == 0 || !matches!(text.as_bytes()[found.full_start - 1], b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'+' | b'/' | b'=');
            let after_ok = found.full_end == text.len() || !matches!(text.as_bytes()[found.full_end], b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'+' | b'/' | b'=');
            before_ok && after_ok && !is_hex_only(&text[found.full_start..found.full_end])
        });
    }
    matches
}

fn regex_matches(regex: &Regex, text: &str) -> Vec<MatchRange> {
    regex
        .find_iter(text)
        .map(|found| MatchRange {
            full_start: found.start(),
            full_end: found.end(),
            value_start: found.start(),
            value_end: found.end(),
        })
        .collect()
}

fn keyword_matches(text: &str) -> Vec<MatchRange> {
    let mut result = Vec::new();
    for keyword in keyword().find_iter(text) {
        if keyword.start() > 0 && text.as_bytes()[keyword.start() - 1].is_ascii_alphabetic() {
            continue;
        }
        let mut separator = keyword.end();
        if text.as_bytes().get(separator) == Some(&b'"') {
            separator += 1;
        }
        while text
            .as_bytes()
            .get(separator)
            .is_some_and(u8::is_ascii_whitespace)
        {
            separator += 1;
        }
        if !matches!(text.as_bytes().get(separator), Some(b'=' | b':')) {
            continue;
        }
        separator += 1;
        while text
            .as_bytes()
            .get(separator)
            .is_some_and(u8::is_ascii_whitespace)
        {
            separator += 1;
        }
        if separator >= text.len() {
            continue;
        }
        let value_start = separator;
        let value_end = if text.as_bytes()[value_start] == b'"' {
            text[value_start + 1..]
                .find('"')
                .map(|end| value_start + 1 + end + 1)
                .unwrap_or_else(|| unquoted_value_end(text, value_start))
        } else {
            unquoted_value_end(text, value_start)
        };
        if value_end > value_start {
            result.push(MatchRange {
                full_start: keyword.start(),
                full_end: value_end,
                value_start,
                value_end,
            });
        }
    }
    result
}

fn unquoted_value_end(text: &str, start: usize) -> usize {
    let tail = &text[start..];
    let semicolon = tail.find(';').unwrap_or(tail.len());
    let stop = stop_words()
        .find(tail)
        .map(|found| found.start())
        .unwrap_or(tail.len());
    start + semicolon.min(stop)
}

fn is_hex_only(value: &str) -> bool {
    value
        .trim_end_matches('=')
        .chars()
        .all(|ch| ch.is_ascii_hexdigit())
}
fn floor_char_boundary(text: &str, mut index: usize) -> usize {
    while index > 0 && !text.is_char_boundary(index) {
        index -= 1;
    }
    index
}

fn github() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| {
        Regex::new(r"\bghp_[A-Za-z0-9]{36,}\b|\bgithub_pat_[A-Za-z0-9_]{22,}\b").unwrap()
    })
}
fn ssh() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| Regex::new(r"-----BEGIN (OPENSSH|RSA|DSA|EC|PGP) PRIVATE KEY-----[\s\S]*?(?:-----END (?:OPENSSH|RSA|DSA|EC|PGP) PRIVATE KEY-----|$)").unwrap())
}
fn aws() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| Regex::new(r"\bAKIA[0-9A-Z]{16}\b").unwrap())
}
fn jwt() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| Regex::new(r"\beyJ[A-Za-z0-9_-]+\.[A-Za-z0-9_-]+\.[A-Za-z0-9_-]+\b").unwrap())
}
fn bearer() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| Regex::new(r"\bBearer\s+[A-Za-z0-9_\-\.]+").unwrap())
}
fn connection() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| Regex::new(r"(?i)(postgres|mongodb\+srv)://[^\s]+:[^\s]+@").unwrap())
}
fn base64() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| Regex::new(r"[A-Za-z0-9+/]{64,}={0,2}").unwrap())
}
fn keyword() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| {
        Regex::new(r"(?i)(token|password|passwd|secret|api_key|apikey|api\.key)").unwrap()
    })
}
fn stop_words() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| Regex::new(r"(?i)\s+(and|then)\b").unwrap())
}
