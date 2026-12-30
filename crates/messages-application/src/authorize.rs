use messages_domain::{DomainError, MessageAddressee};

use crate::{AccessVerdict, AccessVerdictClient};

pub struct AuthorizedRecipients {
    /// Address syntax understood by the aggregate, not AccessControl targets.
    pub address: String,
    targets: Vec<String>,
}

/// Resolve short addresses against the verified sender product. A bare product
/// is the product-target shorthand from the AccessControl canvas; `ALL` still
/// denotes broadcast in the sender's own product per the Messages canvas.
pub fn prepare_recipients(
    to: &str,
    sender_product: &str,
) -> Result<AuthorizedRecipients, DomainError> {
    let address = to
        .split('+')
        .map(str::trim)
        .filter(|token| !token.is_empty())
        .map(|token| {
            if token.contains('@') || token.eq_ignore_ascii_case("ALL") {
                token.to_owned()
            } else {
                format!("ALL@{token}")
            }
        })
        .collect::<Vec<_>>()
        .join(" + ");
    let parsed = MessageAddressee::try_create(Some(&address), sender_product)?;
    let targets = parsed
        .items
        .iter()
        .map(|recipient| {
            if recipient.role == "ALL" {
                recipient.product.clone()
            } else {
                MessageAddressee::format(recipient)
            }
        })
        .collect();
    Ok(AuthorizedRecipients { address, targets })
}

/// Authorization precedes any aggregate operation or durable write. Preserve
/// target order and return the first denied verdict from the policy service.
pub async fn require_write_verdicts(
    access: &dyn AccessVerdictClient,
    product: &str,
    role: &str,
    recipients: &AuthorizedRecipients,
) -> Result<(), AccessVerdict> {
    for target in &recipients.targets {
        let verdict = access.can_write(product, role, target).await;
        if !verdict.allowed {
            return Err(verdict);
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn targets_use_recipient_products_and_domain_deduplication() {
        let recipients = prepare_recipients("@DO + @do@Chat + @AR@Other + XDiary", "Chat").unwrap();
        assert_eq!(recipients.targets, ["@DO@Chat", "@AR@Other", "XDiary"]);
        assert_eq!(
            recipients.address,
            "@DO + @do@Chat + @AR@Other + ALL@XDiary"
        );
        let broadcast = prepare_recipients("ALL", "Chat").unwrap();
        assert_eq!(broadcast.targets, ["Chat"]);
        assert_eq!(broadcast.address, "ALL");
        for malformed in ["@DO@@Chat", "some words", "ALL + @DO", ""] {
            assert!(
                prepare_recipients(malformed, "Chat").is_err(),
                "{malformed:?}"
            );
        }
    }
}
