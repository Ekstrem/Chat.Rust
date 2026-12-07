use std::time::Duration;

use dtf_seedworks::EventBusError;

/// PostgreSQL outbox settings mirroring the .NET transport options.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PostgresEventBusOptions {
    pub schema_name: String,
    pub table_name: String,
    pub polling_interval: Duration,
    pub batch_size: u32,
    pub auto_create_table: bool,
}

impl Default for PostgresEventBusOptions {
    fn default() -> Self {
        Self {
            schema_name: "public".to_owned(),
            table_name: "domain_events_outbox".to_owned(),
            polling_interval: Duration::from_secs(5),
            batch_size: 100,
            auto_create_table: true,
        }
    }
}

impl PostgresEventBusOptions {
    /// Validates every value used in generated SQL and by the polling worker.
    pub fn validate(&self) -> Result<(), EventBusError> {
        validate_identifier("schema_name", &self.schema_name)?;
        validate_identifier("table_name", &self.table_name)?;
        if self.polling_interval.is_zero() {
            return Err(EventBusError::Failure(
                "PostgreSQL outbox polling_interval must be greater than zero".to_owned(),
            ));
        }
        if self.batch_size == 0 {
            return Err(EventBusError::Failure(
                "PostgreSQL outbox batch_size must be greater than zero".to_owned(),
            ));
        }
        Ok(())
    }
}

/// Restricts dynamic identifiers to ASCII SQL identifiers and PostgreSQL's
/// 63-byte identifier limit. Identifiers are quoted as an additional safeguard.
fn validate_identifier(name: &str, value: &str) -> Result<(), EventBusError> {
    let mut characters = value.chars();
    let valid_first = characters
        .next()
        .is_some_and(|character| character.is_ascii_alphabetic() || character == '_');
    let valid_rest =
        characters.all(|character| character.is_ascii_alphanumeric() || character == '_');
    if !valid_first || !valid_rest || value.len() > 63 {
        return Err(EventBusError::Failure(format!(
            "PostgreSQL outbox {name} must be a safe SQL identifier of at most 63 ASCII bytes"
        )));
    }
    Ok(())
}

pub(crate) fn quote_identifier(value: &str) -> String {
    format!("\"{value}\"")
}

pub(crate) fn qualified_table(options: &PostgresEventBusOptions) -> String {
    format!(
        "{}.{}",
        quote_identifier(&options.schema_name),
        quote_identifier(&options.table_name)
    )
}

pub(crate) fn index_name(table_name: &str) -> String {
    // Keep the complete index identifier within PostgreSQL's 63-byte limit.
    const PREFIX: &str = "ix_";
    const SUFFIX: &str = "_unprocessed";
    let table_len = table_name.len().min(63 - PREFIX.len() - SUFFIX.len());
    format!("{PREFIX}{}{SUFFIX}", &table_name[..table_len])
}

#[cfg(test)]
mod option_tests {
    use super::*;

    #[test]
    fn defaults_match_dotnet_options() {
        let options = PostgresEventBusOptions::default();
        assert_eq!(options.schema_name, "public");
        assert_eq!(options.table_name, "domain_events_outbox");
        assert_eq!(options.polling_interval, Duration::from_secs(5));
        assert_eq!(options.batch_size, 100);
        assert!(options.auto_create_table);
        assert_eq!(
            qualified_table(&options),
            "\"public\".\"domain_events_outbox\""
        );
    }

    #[test]
    fn accepts_safe_quoted_identifiers() {
        let options = PostgresEventBusOptions {
            schema_name: "Outbox_2".to_owned(),
            table_name: "select".to_owned(),
            polling_interval: Duration::from_millis(1),
            batch_size: 1,
            auto_create_table: false,
        };
        assert!(options.validate().is_ok());
        assert_eq!(qualified_table(&options), "\"Outbox_2\".\"select\"");
    }

    #[test]
    fn rejects_unsafe_identifiers_and_invalid_worker_values() {
        for value in [
            "",
            "2events",
            "two_words!",
            "public.events",
            "events;DROP TABLE x",
            "события",
            "a very long name",
        ] {
            let options = PostgresEventBusOptions {
                table_name: value.to_owned(),
                ..PostgresEventBusOptions::default()
            };
            assert!(
                options.validate().is_err(),
                "accepted unsafe identifier {value:?}"
            );
        }

        let options = PostgresEventBusOptions {
            schema_name: format!("a{}", "b".repeat(63)),
            ..PostgresEventBusOptions::default()
        };
        assert!(options.validate().is_err());

        let options = PostgresEventBusOptions {
            polling_interval: Duration::ZERO,
            ..PostgresEventBusOptions::default()
        };
        assert!(options.validate().is_err());

        let options = PostgresEventBusOptions {
            batch_size: 0,
            ..PostgresEventBusOptions::default()
        };
        assert!(options.validate().is_err());
    }

    #[test]
    fn generated_index_name_stays_within_postgres_limit() {
        let table = "t".repeat(63);
        let index = index_name(&table);
        assert_eq!(index.len(), 63);
        assert!(index.starts_with("ix_"));
        assert!(index.ends_with("_unprocessed"));
    }
}
