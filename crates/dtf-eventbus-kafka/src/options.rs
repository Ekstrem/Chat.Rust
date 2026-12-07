use dtf_seedworks::{BoundedContext, EventBusError};

/// Initial fetch position when the configured offset store has no position.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub enum AutoOffsetReset {
    #[default]
    Earliest,
    Latest,
}

/// Kafka settings mirroring the existing .NET options.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct KafkaEventBusOptions {
    /// One address or a comma-separated address list.
    pub bootstrap_servers: String,
    pub topic_prefix: String,
    pub group_id: String,
    pub auto_offset_reset: AutoOffsetReset,
    /// Explicit static partition assignment for this process.
    ///
    /// `None` means single-reader mode: every partition is fetched and multiple
    /// instances would duplicate work. `Some` must contain a non-empty set of
    /// existing, non-negative partitions; different instances should receive
    /// disjoint sets. This does not implement Kafka consumer-group membership.
    pub assigned_partitions: Option<Vec<i32>>,
}

impl Default for KafkaEventBusOptions {
    fn default() -> Self {
        Self {
            bootstrap_servers: "localhost:9092".to_owned(),
            topic_prefix: "domain-events".to_owned(),
            group_id: "default-group".to_owned(),
            auto_offset_reset: AutoOffsetReset::Earliest,
            assigned_partitions: None,
        }
    }
}

impl KafkaEventBusOptions {
    pub fn bootstrap_hosts(&self) -> Result<Vec<String>, EventBusError> {
        let hosts = self
            .bootstrap_servers
            .split(',')
            .map(str::trim)
            .filter(|host| !host.is_empty())
            .map(str::to_owned)
            .collect::<Vec<_>>();
        if hosts.is_empty() {
            return Err(EventBusError::Failure(
                "Kafka bootstrap_servers must contain at least one address".to_owned(),
            ));
        }
        Ok(hosts)
    }

    pub fn topic_for<BC: BoundedContext>(&self) -> String {
        topic_name_for::<BC>(&self.topic_prefix)
    }

    pub(crate) fn validate(&self) -> Result<(), EventBusError> {
        self.bootstrap_hosts()?;
        if self.topic_prefix.trim().is_empty() {
            return Err(EventBusError::Failure(
                "Kafka topic_prefix must not be empty".to_owned(),
            ));
        }
        if self.group_id.trim().is_empty() {
            return Err(EventBusError::Failure(
                "Kafka group_id must not be empty".to_owned(),
            ));
        }
        if let Some(partitions) = &self.assigned_partitions {
            if partitions.is_empty()
                || partitions.iter().any(|partition| *partition < 0)
                || has_duplicates(partitions)
            {
                return Err(EventBusError::Failure(
                    "Kafka assigned_partitions must be non-empty, non-negative and unique"
                        .to_owned(),
                ));
            }
        }
        Ok(())
    }
}

pub(crate) fn select_partitions(
    available: &[i32],
    assigned: Option<&[i32]>,
) -> Result<Vec<i32>, EventBusError> {
    let Some(assigned) = assigned else {
        return Ok(available.to_vec());
    };
    let selected = available
        .iter()
        .copied()
        .filter(|partition| assigned.contains(partition))
        .collect::<Vec<_>>();
    if selected.len() != assigned.len() {
        return Err(EventBusError::Failure(
            "Kafka assigned_partitions contains a partition not advertised by the topic".to_owned(),
        ));
    }
    Ok(selected)
}

fn has_duplicates(partitions: &[i32]) -> bool {
    let mut sorted = partitions.to_vec();
    sorted.sort_unstable();
    sorted.windows(2).any(|pair| pair[0] == pair[1])
}

/// Uses the Rust marker type's final path segment, just as .NET uses
/// `typeof(TBoundedContext).Name`: `IChat` -> `ichat`, `Chat` -> `chat`.
pub fn topic_name_for<BC: BoundedContext>(prefix: &str) -> String {
    let full_name = std::any::type_name::<BC>();
    let type_name = full_name.rsplit("::").next().unwrap_or(full_name);
    format!("{prefix}.{}", type_name.to_lowercase())
}
