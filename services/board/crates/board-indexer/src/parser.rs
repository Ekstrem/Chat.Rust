use std::{collections::HashMap, sync::OnceLock};

use board_contracts::BoardSourceCard;
use regex::Regex;

use crate::{git::validate_path, BoardIndexError};

pub struct BoardCardParser;

impl BoardCardParser {
    pub fn parse(
        &self,
        relative_path: &str,
        markdown: &str,
        coordinator_role: Option<&str>,
        known_roles: &[String],
    ) -> Result<BoardSourceCard, BoardIndexError> {
        validate_path(relative_path)?;
        let normalized = markdown
            .trim_start_matches('\u{FEFF}')
            .replace("\r\n", "\n");
        let lines = normalized.split('\n').collect::<Vec<_>>();
        let heading = heading_regex()
            .captures(lines[0].trim_end())
            .ok_or_else(|| {
                invalid(format!(
                    "Missing strict card ID/title heading in '{relative_path}'."
                ))
            })?;
        let id = heading.name("id").unwrap().as_str();
        let title = heading.name("title").unwrap().as_str().trim();
        if title.is_empty() {
            return Err(invalid(format!("Empty card title in '{relative_path}'.")));
        }
        let filename = relative_path.rsplit('/').next().unwrap();
        if !filename.ends_with(".md")
            || !(filename == format!("{id}.md") || filename.starts_with(&format!("{id}-")))
        {
            return Err(invalid(format!(
                "Card ID does not match filename in '{relative_path}'."
            )));
        }
        let mut fields = HashMap::<String, String>::new();
        for raw in lines.iter().skip(1) {
            if raw.starts_with("## ") {
                break;
            }
            let mut line = raw.trim().to_owned();
            if line.starts_with("Статус:")
                || (line.starts_with("**Статус") && !line.starts_with("**Статус:**"))
            {
                return Err(invalid(format!(
                    "Статус без канонической разметки в '{relative_path}'."
                )));
            }
            if line.starts_with("**") {
                if let Some(relative_end) = line[2..].find("**") {
                    let end = relative_end + 2;
                    if end > 2 {
                        let field_name = line[2..end].trim_end_matches(':');
                        let mut remainder = &line[end + 2..];
                        if remainder.starts_with(':') {
                            remainder = &remainder[1..];
                        }
                        line = format!("{field_name}:{remainder}");
                    }
                }
            }
            let Some(colon) = line.find(':') else {
                continue;
            };
            if colon < 1 {
                continue;
            }
            let key = &line[..colon];
            if !matches!(
                key,
                "Статус"
                    | "Исполнитель"
                    | "Вердикт"
                    | "Прорабатывает"
                    | "Проверяет"
                    | "Пауза"
                    | "Разблокирует"
            ) {
                continue;
            }
            if fields
                .insert(key.to_owned(), line[colon + 1..].trim().to_owned())
                .is_some()
            {
                return Err(invalid(format!("Duplicate {key} in '{relative_path}'.")));
            }
        }
        let status = fields
            .get("Статус")
            .filter(|status| STATUSES.contains(&status.as_str()))
            .ok_or_else(|| {
                invalid(format!(
                    "Missing or unsupported exact status in '{relative_path}'."
                ))
            })?;
        let mut next_action = None;
        let mut next_role = None;
        let mut diagnostic = None;
        let block_reason = fields.get("Пауза").cloned();
        let unblock = fields.get("Разблокирует").cloned();
        match status.as_str() {
            "Идея" => {
                next_action = Some("Решить о проработке".into());
                next_role = verified_role(coordinator_role, known_roles);
                if next_role.is_none() {
                    diagnostic = Some("Не задана роль координатора.".into());
                }
            }
            "На проработке" => {
                next_action = Some("Подготовить решение".into());
                next_role = field_role(&fields, "Прорабатывает", known_roles);
                if next_role.is_none() {
                    diagnostic = Some("Не указана явная роль Прорабатывает.".into());
                }
            }
            "ToDo" => next_action = Some("Доступна к взятию".into()),
            "В работе" => {
                next_action = Some("Исполнить".into());
                next_role = field_role(&fields, "Исполнитель", known_roles);
                if next_role.is_none() {
                    diagnostic = Some("Не указан явный Исполнитель.".into());
                }
            }
            "В паузе" => {
                next_action = Some("Разблокировать".into());
                next_role = verified_role(unblock.as_deref(), known_roles);
                if block_reason
                    .as_deref()
                    .is_none_or(|value| value.trim().is_empty())
                    || unblock
                        .as_deref()
                        .is_none_or(|value| value.trim().is_empty())
                {
                    diagnostic =
                        Some("Не указаны причина паузы и/или условие разблокирования.".into());
                } else if next_role.is_none() {
                    diagnostic = Some("Нет явной единственной роли разблокирования (возможна внешняя зависимость).".into());
                }
            }
            "На проверке" => match fields.get("Вердикт").map(String::as_str) {
                None => {
                    next_action = Some("Проверить".into());
                    next_role = field_role(&fields, "Проверяет", known_roles);
                    if next_role.is_none() {
                        diagnostic = Some("Не указана явная роль Проверяет.".into());
                    }
                }
                Some("доработка" | "принято") => {
                    next_action = Some("Уточнить вердикт по текущей сдаче".into());
                    diagnostic = Some("Нельзя подтвердить привязку вердикта к текущей сдаче по одному полю Вердикт.".into());
                }
                Some(_) => diagnostic = Some("Неизвестный вердикт; адресат не определён.".into()),
            },
            "Закрыта" | "Отклонена" => {}
            _ => unreachable!(),
        }
        Ok(BoardSourceCard {
            card_id: id.into(),
            title: title.into(),
            status: status.clone(),
            source_path: relative_path.into(),
            next_action,
            next_role,
            block_reason: block_reason.filter(|value| !value.trim().is_empty()),
            unblock_condition: unblock.filter(|value| !value.trim().is_empty()),
            diagnostic,
        })
    }
}

fn field_role(fields: &HashMap<String, String>, name: &str, roles: &[String]) -> Option<String> {
    verified_role(fields.get(name).map(String::as_str), roles)
}

fn verified_role(value: Option<&str>, roles: &[String]) -> Option<String> {
    let value = value?;
    (role_regex().is_match(value) && roles.iter().any(|role| role == value))
        .then(|| value.to_owned())
}

const STATUSES: [&str; 8] = [
    "Идея",
    "На проработке",
    "ToDo",
    "В работе",
    "В паузе",
    "На проверке",
    "Закрыта",
    "Отклонена",
];

fn heading_regex() -> &'static Regex {
    static REGEX: OnceLock<Regex> = OnceLock::new();
    REGEX.get_or_init(|| {
        Regex::new(r"\A# (?<id>[A-Za-z][A-Za-z0-9]*-[0-9]+)\s+[—–-]\s+(?<title>[^\r\n]+)\z")
            .unwrap()
    })
}

fn role_regex() -> &'static Regex {
    static REGEX: OnceLock<Regex> = OnceLock::new();
    REGEX.get_or_init(|| Regex::new(r"\A@[A-Za-z][A-Za-z0-9_-]*\z").unwrap())
}

fn invalid(message: String) -> BoardIndexError {
    BoardIndexError::InvalidData(message)
}
