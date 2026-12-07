/// Naming options for a MongoDB event store.
///
/// Connection strings are intentionally not retained in this value or in the
/// store, so debug output cannot accidentally expose credentials.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MongoEventStoreOptions {
    pub database_name: String,
    pub collection_prefix: String,
}

impl MongoEventStoreOptions {
    pub const DEFAULT_DATABASE_NAME: &'static str = "EventStore";

    pub fn new(database_name: impl Into<String>, collection_prefix: impl Into<String>) -> Self {
        Self {
            database_name: database_name.into(),
            collection_prefix: collection_prefix.into(),
        }
    }

    pub fn events_collection_name(&self) -> String {
        format!("{}DomainEvents", self.collection_prefix)
    }
}

impl Default for MongoEventStoreOptions {
    fn default() -> Self {
        Self {
            database_name: Self::DEFAULT_DATABASE_NAME.to_owned(),
            collection_prefix: String::new(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn collection_name_matches_dotnet_prefix_convention() {
        assert_eq!(
            MongoEventStoreOptions::default().events_collection_name(),
            "DomainEvents"
        );
        assert_eq!(
            MongoEventStoreOptions::new("Events", "Chat_").events_collection_name(),
            "Chat_DomainEvents"
        );
    }
}
