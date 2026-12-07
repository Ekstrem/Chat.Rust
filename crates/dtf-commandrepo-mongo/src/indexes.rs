use bson::{doc, Document};
use mongodb::{options::IndexOptions, IndexModel};

use crate::error::{ACTED_ON_VERSION_INDEX, CORRELATION_INDEX, ID_VERSION_INDEX};

/// Declarative indexes required by the full event store.
///
/// Correlation tokens are globally unique idempotency keys, matching the Rust
/// PostgreSQL adapter. The partial acted-on-version index excludes legacy .NET
/// documents while preventing two Rust writers from appending different events
/// for the same expected aggregate version.
pub fn event_index_models() -> Vec<IndexModel> {
    vec![
        unique_index(doc! { "Id": 1, "Version": 1 }, ID_VERSION_INDEX),
        unique_index(doc! { "CorrelationToken": 1 }, CORRELATION_INDEX),
        IndexModel::builder()
            .keys(doc! { "Id": 1, "ActedOnVersion": 1 })
            .options(
                IndexOptions::builder()
                    .unique(true)
                    .name(ACTED_ON_VERSION_INDEX.to_owned())
                    .partial_filter_expression(doc! { "ActedOnVersion": { "$exists": true } })
                    .build(),
            )
            .build(),
        IndexModel::builder()
            .keys(doc! { "CreatedAt": 1 })
            .options(
                IndexOptions::builder()
                    .name("IX_CreatedAt".to_owned())
                    .build(),
            )
            .build(),
    ]
}

fn unique_index(keys: Document, name: &str) -> IndexModel {
    IndexModel::builder()
        .keys(keys)
        .options(
            IndexOptions::builder()
                .unique(true)
                .name(name.to_owned())
                .build(),
        )
        .build()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn index_declarations_enforce_stream_token_and_concurrency_uniqueness() {
        let indexes = event_index_models();
        assert_eq!(indexes.len(), 4);

        assert_eq!(indexes[0].keys, doc! { "Id": 1, "Version": 1 });
        assert_eq!(indexes[1].keys, doc! { "CorrelationToken": 1 });
        assert_eq!(indexes[2].keys, doc! { "Id": 1, "ActedOnVersion": 1 });
        assert_eq!(indexes[3].keys, doc! { "CreatedAt": 1 });

        for index in &indexes[..3] {
            let options = index.options.as_ref().unwrap();
            assert_eq!(options.unique, Some(true));
        }
        assert_eq!(
            indexes[0].options.as_ref().unwrap().name.as_deref(),
            Some(ID_VERSION_INDEX)
        );
        assert_eq!(
            indexes[1].options.as_ref().unwrap().name.as_deref(),
            Some(CORRELATION_INDEX)
        );
        assert_eq!(
            indexes[2]
                .options
                .as_ref()
                .unwrap()
                .partial_filter_expression
                .as_ref(),
            Some(&doc! { "ActedOnVersion": { "$exists": true } })
        );
        assert_ne!(indexes[3].options.as_ref().unwrap().unique, Some(true));
    }
}
