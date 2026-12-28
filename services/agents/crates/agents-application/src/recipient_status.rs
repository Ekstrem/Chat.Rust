use std::{collections::BTreeSet, sync::Arc};

use agents_internal_contracts::{
    AgentReadModel, BroadcastRecipientStatus, DirectRecipientStatus, RecipientStatus,
};
use async_trait::async_trait;
use dtf_seedworks::RepositoryError;

use crate::queries::is_registered;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SenderIdentity {
    pub product: String,
    pub role: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RecipientTarget {
    Direct { product: String, role: String },
    Broadcast { product: String },
}

impl RecipientTarget {
    pub fn parse_query(query: Option<&str>) -> Result<Self, RecipientQueryError> {
        let query = query.ok_or(RecipientQueryError)?;
        let mut product = None;
        let mut role = None;
        let mut names = BTreeSet::new();
        for pair in query.split('&') {
            let (name, value) = pair.split_once('=').ok_or(RecipientQueryError)?;
            let name = decode_component(name)?;
            if !names.insert(name.clone()) {
                return Err(RecipientQueryError);
            }
            let value = decode_component(value)?;
            match name.as_str() {
                "product" => product = Some(value),
                "role" => role = Some(value),
                _ => return Err(RecipientQueryError),
            }
        }
        if names.len() != 2 {
            return Err(RecipientQueryError);
        }
        let product = product.ok_or(RecipientQueryError)?;
        let role = role.ok_or(RecipientQueryError)?;
        if !valid_product(&product) {
            return Err(RecipientQueryError);
        }
        if role == "ALL" {
            return Ok(Self::Broadcast { product });
        }
        if valid_direct_role(&role) {
            return Ok(Self::Direct { product, role });
        }
        Err(RecipientQueryError)
    }

    pub fn access_target(&self) -> String {
        match self {
            Self::Direct { product, role } => format!("{role}@{product}"),
            Self::Broadcast { product } => product.clone(),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct RecipientQueryError;

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum RecipientAccessOutcome {
    #[default]
    Allowed,
    Denied,
    Unavailable,
}

#[async_trait]
pub trait RecipientAccess: Send + Sync {
    async fn can_write(
        &self,
        sender_product: &str,
        sender_role: &str,
        target: &str,
        bearer: &str,
    ) -> RecipientAccessOutcome;
}

#[async_trait]
pub trait RecipientRegistry: Send + Sync {
    async fn recipient_state(
        &self,
        product: &str,
        role: &str,
    ) -> Result<Option<AgentReadModel>, RepositoryError>;

    async fn has_registered_excluding_sender(
        &self,
        product: &str,
        sender_product: &str,
        sender_role: &str,
    ) -> Result<bool, RepositoryError>;
}

#[derive(Clone)]
pub struct RecipientStatusHandler {
    registry: Arc<dyn RecipientRegistry>,
    access: Arc<dyn RecipientAccess>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RecipientStatusError {
    Denied,
    Unavailable,
}

impl RecipientStatusHandler {
    pub fn new(registry: Arc<dyn RecipientRegistry>, access: Arc<dyn RecipientAccess>) -> Self {
        Self { registry, access }
    }

    pub async fn execute(
        &self,
        sender: &SenderIdentity,
        target: &RecipientTarget,
        bearer: &str,
    ) -> Result<RecipientStatus, RecipientStatusError> {
        match self
            .access
            .can_write(
                &sender.product,
                &sender.role,
                &target.access_target(),
                bearer,
            )
            .await
        {
            RecipientAccessOutcome::Allowed => {}
            RecipientAccessOutcome::Denied => return Err(RecipientStatusError::Denied),
            RecipientAccessOutcome::Unavailable => return Err(RecipientStatusError::Unavailable),
        }

        match target {
            RecipientTarget::Direct { product, role } => {
                let row = self
                    .registry
                    .recipient_state(product, role)
                    .await
                    .map_err(|_| RecipientStatusError::Unavailable)?;
                Ok(RecipientStatus::Direct(DirectRecipientStatus {
                    target_product: product.clone(),
                    target_role: role.clone(),
                    registered: row.as_ref().is_some_and(is_registered),
                }))
            }
            RecipientTarget::Broadcast { product } => {
                let registered = self
                    .registry
                    .has_registered_excluding_sender(product, &sender.product, &sender.role)
                    .await
                    .map_err(|_| RecipientStatusError::Unavailable)?;
                Ok(RecipientStatus::Broadcast(BroadcastRecipientStatus {
                    target_product: product.clone(),
                    has_registered_excluding_sender: registered,
                }))
            }
        }
    }
}

#[derive(Debug, Clone, Copy)]
pub struct UnavailableRecipientAccess;

#[async_trait]
impl RecipientAccess for UnavailableRecipientAccess {
    async fn can_write(
        &self,
        _sender_product: &str,
        _sender_role: &str,
        _target: &str,
        _bearer: &str,
    ) -> RecipientAccessOutcome {
        RecipientAccessOutcome::Unavailable
    }
}

fn valid_product(value: &str) -> bool {
    !value.is_empty()
        && !value.contains('@')
        && !value.contains('+')
        && !value.chars().any(char::is_whitespace)
}

fn valid_direct_role(value: &str) -> bool {
    value.starts_with('@')
        && value.len() > 1
        && !value[1..].contains('@')
        && !value.contains('+')
        && !value.chars().any(char::is_whitespace)
}

fn decode_component(value: &str) -> Result<String, RecipientQueryError> {
    let bytes = value.as_bytes();
    let mut decoded = Vec::with_capacity(bytes.len());
    let mut index = 0;
    while index < bytes.len() {
        match bytes[index] {
            b'+' => return Err(RecipientQueryError),
            b'%' => {
                if index + 2 >= bytes.len() {
                    return Err(RecipientQueryError);
                }
                let high = hex(bytes[index + 1]).ok_or(RecipientQueryError)?;
                let low = hex(bytes[index + 2]).ok_or(RecipientQueryError)?;
                decoded.push(high << 4 | low);
                index += 3;
            }
            byte => {
                decoded.push(byte);
                index += 1;
            }
        }
    }
    String::from_utf8(decoded).map_err(|_| RecipientQueryError)
}

fn hex(value: u8) -> Option<u8> {
    match value {
        b'0'..=b'9' => Some(value - b'0'),
        b'a'..=b'f' => Some(value - b'a' + 10),
        b'A'..=b'F' => Some(value - b'A' + 10),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Mutex;

    use agents_internal_contracts::agent_id;
    use serde_json::json;

    use super::*;

    #[test]
    fn recipient_parser_accepts_direct_and_exact_broadcast() {
        assert_eq!(
            RecipientTarget::parse_query(Some("product=Chat&role=%40LM")).unwrap(),
            RecipientTarget::Direct {
                product: "Chat".into(),
                role: "@LM".into()
            }
        );
        let broadcast = RecipientTarget::parse_query(Some("role=ALL&product=Chat")).unwrap();
        assert_eq!(
            broadcast,
            RecipientTarget::Broadcast {
                product: "Chat".into()
            }
        );
        assert_eq!(broadcast.access_target(), "Chat");
    }

    #[test]
    fn recipient_parser_rejects_invalid_duplicate_and_spoofed_queries() {
        for query in [
            None,
            Some(""),
            Some("product=Chat"),
            Some("role=ALL"),
            Some("product=Chat&role=ALL&product=XDiary"),
            Some("product=Chat&role=ALL&role=%40LM"),
            Some("product=&role=ALL"),
            Some("product=Chat&role="),
            Some("product=Chat&role=all"),
            Some("product=Chat&role=All"),
            Some("product=Chat&role=%40LM%40Chat"),
            Some("product=Ch%40at&role=ALL"),
            Some("product=Chat&role=%40"),
            Some("product=Chat&role=@@LM"),
            Some("product=Chat+X&role=ALL"),
            Some("product=Chat%2BX&role=ALL"),
            Some("product=Chat&role=%40LM+"),
            Some("product=Chat%20&role=ALL"),
            Some("product=Chat&role=%40LM%09"),
            Some("product=Chat&role=%ZZ"),
            Some("product=Chat&role=%FF"),
            Some("product=Chat&role"),
            Some("product=Chat&role=ALL&senderProduct=Other"),
            Some("product=Chat&role=ALL&senderRole=%40EX"),
            Some("product=Chat&role=ALL&subjectProduct=Other"),
            Some("product=Chat&role=ALL&now=0"),
        ] {
            assert_eq!(
                RecipientTarget::parse_query(query),
                Err(RecipientQueryError),
                "{query:?}"
            );
        }
    }

    #[tokio::test]
    async fn recipient_handler_authorizes_before_direct_registry_read() {
        for (outcome, expected) in [
            (RecipientAccessOutcome::Denied, RecipientStatusError::Denied),
            (
                RecipientAccessOutcome::Unavailable,
                RecipientStatusError::Unavailable,
            ),
        ] {
            let registry = Arc::new(FakeRegistry::default());
            let access = Arc::new(FakeAccess {
                outcome,
                ..FakeAccess::default()
            });
            let handler = RecipientStatusHandler::new(registry.clone(), access);
            let result = handler
                .execute(&sender(), &direct_target(), "signed-token")
                .await;
            assert_eq!(result, Err(expected));
            assert!(registry.calls.lock().unwrap().is_empty());
        }
    }

    #[tokio::test]
    async fn recipient_handler_forwards_identity_and_returns_requested_direct_pair() {
        let registry = Arc::new(FakeRegistry::default());
        registry.row.lock().unwrap().replace(agent_row(
            "Bound",
            Some("offline-session"),
            Some(123),
        ));
        let access = Arc::new(FakeAccess::default());
        let handler = RecipientStatusHandler::new(registry.clone(), access.clone());
        let result = handler
            .execute(&sender(), &direct_target(), "signed-token")
            .await
            .unwrap();
        assert_eq!(
            serde_json::to_value(result).unwrap(),
            json!({"targetProduct":"Chat","targetRole":"@LM","registered":true})
        );
        assert_eq!(
            access.calls.lock().unwrap().as_slice(),
            &["XDiary|@BE|@LM@Chat|signed-token"]
        );
        assert_eq!(registry.calls.lock().unwrap().as_slice(), &["Chat|@LM"]);
    }

    #[test]
    fn recipient_mapper_requires_bound_and_complete_binding_only() {
        for (state, session, registered_at, expected) in [
            ("Bound", Some("session"), Some(1), true),
            ("Bound", Some("offline-session"), Some(1), true),
            ("Unbound", Some("session"), Some(1), false),
            ("Removed", Some("session"), Some(1), false),
            ("Deregistered", Some("session"), Some(1), false),
            ("Bound", None, Some(1), false),
            ("Bound", Some(" \t\n"), Some(1), false),
            ("Bound", Some("session"), None, false),
        ] {
            assert_eq!(
                is_registered(&agent_row(state, session, registered_at)),
                expected,
                "{state}/{session:?}/{registered_at:?}"
            );
        }
    }

    #[tokio::test]
    async fn recipient_handler_supports_missing_and_broadcast_results() {
        let registry = Arc::new(FakeRegistry::default());
        let handler = RecipientStatusHandler::new(registry, Arc::new(FakeAccess::default()));
        let missing = handler
            .execute(&sender(), &direct_target(), "token")
            .await
            .unwrap();
        assert_eq!(serde_json::to_value(missing).unwrap()["registered"], false);

        let registry = Arc::new(FakeRegistry::default());
        let handler =
            RecipientStatusHandler::new(registry.clone(), Arc::new(FakeAccess::default()));
        let broadcast = handler
            .execute(
                &sender(),
                &RecipientTarget::Broadcast {
                    product: "Chat".into(),
                },
                "token",
            )
            .await
            .unwrap();
        assert_eq!(
            serde_json::to_value(broadcast).unwrap(),
            json!({"targetProduct":"Chat","hasRegisteredExcludingSender":false})
        );
        assert_eq!(
            registry.calls.lock().unwrap().as_slice(),
            &["Chat|XDiary|@BE"]
        );
    }

    #[tokio::test]
    async fn recipient_handler_maps_registry_failures_to_unavailable() {
        let registry = Arc::new(FakeRegistry {
            fail: true,
            ..FakeRegistry::default()
        });
        let handler = RecipientStatusHandler::new(registry, Arc::new(FakeAccess::default()));
        assert_eq!(
            handler.execute(&sender(), &direct_target(), "token").await,
            Err(RecipientStatusError::Unavailable)
        );
    }

    fn sender() -> SenderIdentity {
        SenderIdentity {
            product: "XDiary".into(),
            role: "@BE".into(),
        }
    }

    fn direct_target() -> RecipientTarget {
        RecipientTarget::Direct {
            product: "Chat".into(),
            role: "@LM".into(),
        }
    }

    fn agent_row(state: &str, session: Option<&str>, registered_at: Option<i64>) -> AgentReadModel {
        AgentReadModel {
            id: agent_id("Chat", "@LM"),
            product: "Chat".into(),
            role: "@LM".into(),
            session_id: session.map(str::to_owned),
            registered_at,
            state: state.into(),
            version: 1,
        }
    }

    #[derive(Default)]
    struct FakeAccess {
        outcome: RecipientAccessOutcome,
        calls: Mutex<Vec<String>>,
    }

    #[async_trait]
    impl RecipientAccess for FakeAccess {
        async fn can_write(
            &self,
            sender_product: &str,
            sender_role: &str,
            target: &str,
            bearer: &str,
        ) -> RecipientAccessOutcome {
            self.calls
                .lock()
                .unwrap()
                .push(format!("{sender_product}|{sender_role}|{target}|{bearer}"));
            self.outcome
        }
    }

    #[derive(Default)]
    struct FakeRegistry {
        row: Mutex<Option<AgentReadModel>>,
        calls: Mutex<Vec<String>>,
        fail: bool,
    }

    #[async_trait]
    impl RecipientRegistry for FakeRegistry {
        async fn recipient_state(
            &self,
            product: &str,
            role: &str,
        ) -> Result<Option<AgentReadModel>, RepositoryError> {
            self.calls.lock().unwrap().push(format!("{product}|{role}"));
            if self.fail {
                return Err(RepositoryError::Failure("read failed".into()));
            }
            Ok(self.row.lock().unwrap().clone())
        }

        async fn has_registered_excluding_sender(
            &self,
            product: &str,
            sender_product: &str,
            sender_role: &str,
        ) -> Result<bool, RepositoryError> {
            self.calls
                .lock()
                .unwrap()
                .push(format!("{product}|{sender_product}|{sender_role}"));
            if self.fail {
                return Err(RepositoryError::Failure("read failed".into()));
            }
            Ok(false)
        }
    }
}
