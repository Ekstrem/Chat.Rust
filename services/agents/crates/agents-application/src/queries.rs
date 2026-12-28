use agents_internal_contracts::{AgentReadModel, AgentView, SessionView};
use agents_storage::PostgresAgentsReadStore;
use async_trait::async_trait;
use dtf_seedworks::RepositoryError;

use crate::{RecipientRegistry, SenderIdentity};

#[derive(Clone)]
pub struct AgentQueries {
    read_store: PostgresAgentsReadStore,
}

impl AgentQueries {
    pub(crate) fn new(read_store: PostgresAgentsReadStore) -> Self {
        Self { read_store }
    }

    pub async fn resolve(
        &self,
        product: &str,
        role: &str,
    ) -> Result<Option<AgentView>, RepositoryError> {
        Ok(self
            .read_store
            .by_subject(product, role)
            .await?
            .filter(|row| row.state != "Removed")
            .map(|row| agent_view(row, true)))
    }

    pub async fn current_session(
        &self,
        product: &str,
        role: &str,
    ) -> Result<Option<SessionView>, RepositoryError> {
        Ok(self
            .read_store
            .by_subject(product, role)
            .await?
            .and_then(session_view))
    }

    pub async fn list(&self, product: Option<&str>) -> Result<Vec<AgentView>, RepositoryError> {
        let product = product.filter(|product| !product.trim().is_empty());
        Ok(self
            .read_store
            .list(product)
            .await?
            .into_iter()
            .map(|row| agent_view(row, false))
            .collect())
    }

    pub async fn session_bindings(
        &self,
        product: &str,
    ) -> Result<Vec<SessionView>, RepositoryError> {
        Ok(self
            .read_store
            .session_bindings(product)
            .await?
            .into_iter()
            .filter_map(session_view)
            .collect())
    }

    pub async fn recipient_state(
        &self,
        product: &str,
        role: &str,
    ) -> Result<Option<AgentReadModel>, RepositoryError> {
        self.read_store.recipient_state(product, role).await
    }

    pub async fn has_registered_excluding_sender(
        &self,
        product: &str,
        sender: &SenderIdentity,
    ) -> Result<bool, RepositoryError> {
        self.read_store
            .has_registered_excluding_sender(product, &sender.product, &sender.role)
            .await
    }
}

#[async_trait]
impl RecipientRegistry for AgentQueries {
    async fn recipient_state(
        &self,
        product: &str,
        role: &str,
    ) -> Result<Option<AgentReadModel>, RepositoryError> {
        AgentQueries::recipient_state(self, product, role).await
    }

    async fn has_registered_excluding_sender(
        &self,
        product: &str,
        sender_product: &str,
        sender_role: &str,
    ) -> Result<bool, RepositoryError> {
        self.read_store
            .has_registered_excluding_sender(product, sender_product, sender_role)
            .await
    }
}

fn agent_view(row: AgentReadModel, include_session: bool) -> AgentView {
    let registered = is_registered(&row);
    AgentView {
        product: row.product,
        role: row.role,
        registered,
        session_id: if include_session && registered {
            row.session_id
        } else {
            None
        },
        registered_at: if registered { row.registered_at } else { None },
    }
}

fn session_view(row: AgentReadModel) -> Option<SessionView> {
    if !is_registered(&row) {
        return None;
    }
    Some(SessionView {
        product: row.product,
        role: row.role,
        session_id: row.session_id?,
        registered_at: row.registered_at?,
    })
}

pub(crate) fn is_registered(row: &AgentReadModel) -> bool {
    row.state == "Bound"
        && row
            .session_id
            .as_deref()
            .is_some_and(|session_id| !session_id.trim().is_empty())
        && row.registered_at.is_some()
}
