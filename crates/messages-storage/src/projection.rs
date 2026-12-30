use chrono::{Timelike, Utc};
use dtf_seedworks::DomainEventData;
use messages_application::SearchQuery;
use messages_domain::{
    Chat, ChatAnemicModel, MessageAddressee, MessageAttachments, MessageExtendedFields,
    MessageReadReceipt, MessageReceipts, MessageReply, MessageRoot, MessageText,
};
use messages_internal_contracts::{
    deterministic_id, AddresseeView, InboxRowReadModel, MessageReadModel, ReadReceiptView,
};

/// Shared mapping for incremental projection and Rebuild.
pub fn build_message(
    event: &DomainEventData<Chat>,
    existing: Option<&MessageReadModel>,
) -> MessageReadModel {
    let values = &event.changed_value_objects;
    let root = values
        .get("Root")
        .and_then(|value| value.downcast_ref::<MessageRoot>());
    let text = values
        .get("Text")
        .and_then(|value| value.downcast_ref::<MessageText>());
    let addressee = values
        .get("To")
        .and_then(|value| value.downcast_ref::<MessageAddressee>());
    let attachments = values
        .get("Attachments")
        .and_then(|value| value.downcast_ref::<MessageAttachments>());
    let extended = values
        .get("ExtendedFields")
        .and_then(|value| value.downcast_ref::<MessageExtendedFields>());
    let receipts = values
        .get("ReadReceipts")
        .and_then(|value| value.downcast_ref::<MessageReceipts>());
    let reply = values
        .get("Reply")
        .and_then(|value| value.downcast_ref::<MessageReply>());
    let now = dotnet_event_time(event.command.version);
    let product = root
        .map(|value| value.product.clone())
        .or_else(|| existing.map(|value| value.product.clone()))
        .unwrap_or_default();

    MessageReadModel {
        id: event.id,
        product: product.clone(),
        role: root
            .map(|value| value.role.clone())
            .or_else(|| existing.map(|value| value.role.clone()))
            .unwrap_or_default(),
        timestamp: root
            .map(|value| value.timestamp)
            .or_else(|| existing.map(|value| value.timestamp))
            .unwrap_or(event.command.version),
        to: addressee
            .map(|value| {
                value
                    .materialize(&product)
                    .into_iter()
                    .map(|item| AddresseeView {
                        product: item.product,
                        role: item.role,
                    })
                    .collect()
            })
            .or_else(|| existing.map(|value| value.to.clone()))
            .unwrap_or_default(),
        text: text
            .map(|value| value.value.clone())
            .or_else(|| existing.map(|value| value.text.clone()))
            .unwrap_or_default(),
        attachments: attachments
            .map(|value| value.items.clone())
            .or_else(|| existing.map(|value| value.attachments.clone()))
            .unwrap_or_default(),
        reply_to: match reply {
            Some(value) => value.to,
            None => existing.and_then(|value| value.reply_to),
        },
        extended_fields: extended
            .map(|value| value.items.clone())
            .or_else(|| existing.map(|value| value.extended_fields.clone()))
            .unwrap_or_default(),
        read_receipts: receipts
            .map(|value| {
                value
                    .items
                    .iter()
                    .map(|receipt| {
                        let identity = receipt.identity(&product);
                        ReadReceiptView {
                            product: identity.0,
                            role: identity.1,
                            moment: receipt.moment,
                        }
                    })
                    .collect()
            })
            .or_else(|| existing.map(|value| value.read_receipts.clone()))
            .unwrap_or_default(),
        version: event.command.version,
        created_at: existing
            .map(|value| value.created_at.clone())
            .unwrap_or_else(|| now.clone()),
        updated_at: now,
    }
}

pub fn build_inbox_rows(message: &MessageReadModel) -> Vec<InboxRowReadModel> {
    let mut seen = std::collections::HashSet::new();
    message
        .to
        .iter()
        .filter(|target| seen.insert((target.product.clone(), target.role.clone())))
        .map(|target| InboxRowReadModel {
            id: deterministic_id(&[
                "inbox",
                &target.product,
                &target.role,
                &message.id.simple().to_string(),
            ]),
            role: target.role.clone(),
            product: Some(target.product.clone()),
            source_product: Some(message.product.clone()),
            message_id: message.id,
            from: message.role.clone(),
            text: message.text.clone(),
            timestamp: message.timestamp,
            version: message.version,
            read_at: None,
        })
        .collect()
}

/// Full Event Sourcing fold: absent key = preserve previous state.
pub fn apply_event(model: &mut ChatAnemicModel, event: &DomainEventData<Chat>) {
    let values = &event.changed_value_objects;
    if let Some(value) = values
        .get("Root")
        .and_then(|value| value.downcast_ref::<MessageRoot>())
    {
        model.root = value.clone();
    }
    if let Some(value) = values
        .get("Text")
        .and_then(|value| value.downcast_ref::<MessageText>())
    {
        model.text = value.clone();
    }
    if let Some(value) = values
        .get("To")
        .and_then(|value| value.downcast_ref::<MessageAddressee>())
    {
        model.addressee = value.clone();
    }
    if let Some(value) = values
        .get("Attachments")
        .and_then(|value| value.downcast_ref::<MessageAttachments>())
    {
        model.attachments = MessageAttachments::create_instance(Some(&value.items));
    }
    if let Some(value) = values
        .get("Reply")
        .and_then(|value| value.downcast_ref::<MessageReply>())
    {
        model.reply = value.clone();
    }
    if let Some(value) = values
        .get("ExtendedFields")
        .and_then(|value| value.downcast_ref::<MessageExtendedFields>())
    {
        model.extended_fields = value.clone();
    }
    if let Some(value) = values
        .get("ReadReceipts")
        .and_then(|value| value.downcast_ref::<MessageReceipts>())
    {
        let product = model.root.product.clone();
        model.read_receipts = MessageReceipts::new(
            value
                .items
                .iter()
                .map(|receipt| {
                    let identity = receipt.identity(&product);
                    MessageReadReceipt::create_instance(identity.0, identity.1, receipt.moment)
                })
                .collect(),
        );
    }
    model.id = event.id;
    model.version = event.command.version;
    model.command_name = event.command.command_name.clone();
    model.subject_name = event.command.subject_name.clone();
    model.correlation_token = event.command.correlation_token;
    model.is_default = false;
}

pub fn matches_addressee(item: &AddresseeView, filter: &str) -> bool {
    let value = filter.trim();
    let separator = value.rfind('@');
    if value.starts_with('@') && separator.is_some_and(|index| index > 0) {
        let separator = separator.expect("checked above");
        return item.role.eq_ignore_ascii_case(&value[..separator])
            && item.product.eq_ignore_ascii_case(&value[separator + 1..]);
    }
    if value
        .get(..4)
        .is_some_and(|prefix| prefix.eq_ignore_ascii_case("ALL@"))
    {
        return item.role.eq_ignore_ascii_case("ALL")
            && item.product.eq_ignore_ascii_case(&value[4..]);
    }
    item.role.eq_ignore_ascii_case(value)
}

pub fn search_matches(row: &MessageReadModel, query: &SearchQuery) -> bool {
    if query
        .text
        .as_ref()
        .is_some_and(|text| !text.trim().is_empty() && !row.text.contains(text.as_str()))
    {
        return false;
    }
    if query
        .from
        .as_ref()
        .is_some_and(|from| !from.trim().is_empty() && row.role != *from)
    {
        return false;
    }
    if query
        .product
        .as_ref()
        .is_some_and(|product| !product.trim().is_empty() && row.product != *product)
    {
        return false;
    }
    if query
        .timestamp
        .is_some_and(|timestamp| row.timestamp != timestamp)
    {
        return false;
    }
    if query.to.as_ref().is_some_and(|to| {
        !to.trim().is_empty() && !row.to.iter().any(|item| matches_addressee(item, to))
    }) {
        return false;
    }
    true
}

fn dotnet_event_time(version: i64) -> String {
    // DateTimeOffset.ToString("o"): seven fractional digits and +00:00.
    // Unlike the .NET implementation, this is deterministic during Rebuild.
    let timestamp = chrono::DateTime::from_timestamp_millis(version).unwrap_or_else(Utc::now);
    let base = timestamp.format("%Y-%m-%dT%H:%M:%S").to_string();
    let ticks_100ns = timestamp.nanosecond() / 100;
    format!("{base}.{ticks_100ns:07}+00:00")
}
