//! AccessControl may inherit projections whose events are not in this store.
//! A clean replay is evidence for a projection, never permission to erase it.

use std::collections::{BTreeMap, BTreeSet};

use access_control_domain_services::access_control_value_object_serializer;
use access_control_internal_contracts::{
    agent_access_id, AgentAccessReadModel, DelegationAuditReadModel,
};
use dtf_commandrepo_postgres::DomainEventEntry;
use dtf_readrepo_postgres::map_sqlx_error;
use dtf_seedworks::RepositoryError;
use sqlx::{PgConnection, Row};
use uuid::Uuid;

use crate::{postgres_read, AccessProjectionWriter, PostgresAccessControlStore};

pub(crate) enum Recovery {
    Verify,
    Rebuild,
}

impl Recovery {
    pub(crate) async fn run(
        self,
        store: &PostgresAccessControlStore,
    ) -> Result<u64, RepositoryError> {
        let commands = store.event_store().pool();
        let views = store.read_store().pool();
        let mut history_tx = commands.begin().await.map_err(database_error)?;
        // A cloned pool can have just one connection. Distinct pools can point
        // at different databases; never assume the DSNs or schemas coincide.
        let mut view_tx = if std::ptr::eq(commands.options(), views.options()) {
            None
        } else {
            Some(views.begin().await.map_err(database_error)?)
        };

        // Lock in the same order as the offline migration. The event lock is
        // held until the projections commit, even for separate databases.
        sqlx::query(r#"LOCK TABLE "Commands"."DomainEvents" IN SHARE MODE NOWAIT"#)
            .execute(&mut *history_tx)
            .await
            .map_err(database_error)?;
        let db = view_tx.as_deref_mut().unwrap_or(&mut history_tx);
        let lock = match self {
            Self::Verify => {
                r#"LOCK TABLE "ReadModel"."agent_access", "ReadModel"."delegation_audit" IN SHARE MODE NOWAIT"#
            }
            // Do not race a live projector that has already read an older row.
            Self::Rebuild => {
                r#"LOCK TABLE "ReadModel"."agent_access", "ReadModel"."delegation_audit" IN ACCESS EXCLUSIVE MODE NOWAIT"#
            }
        };
        sqlx::query(lock)
            .execute(&mut *db)
            .await
            .map_err(database_error)?;
        let snapshot = Snapshot::load(db).await?;
        let plan = snapshot.replay(&mut history_tx).await?;
        match self {
            Self::Verify => plan.require_current()?,
            Self::Rebuild => {
                plan.apply(view_tx.as_deref_mut().unwrap_or(&mut history_tx))
                    .await?
            }
        }
        if let Some(tx) = view_tx {
            tx.commit().await.map_err(database_error)?;
        }
        history_tx.commit().await.map_err(database_error)?;
        Ok(plan.events)
    }
}

/// Used by the offline migration with both schemas already locked in one transaction.
pub(crate) async fn verify_locked(db: &mut PgConnection) -> Result<(), RepositoryError> {
    Snapshot::load(db)
        .await?
        .replay(db)
        .await?
        .require_current()
}

struct Snapshot {
    access: BTreeMap<Uuid, AgentAccessReadModel>,
    audit: BTreeMap<Uuid, DelegationAuditReadModel>,
}

impl Snapshot {
    async fn load(db: &mut PgConnection) -> Result<Self, RepositoryError> {
        let access = postgres_read::list_access(&mut *db).await?;
        let audit = postgres_read::list_audit(db).await?;
        Ok(Self {
            access: access.into_iter().map(|row| (row.id, row)).collect(),
            audit: audit.into_iter().map(|row| (row.id, row)).collect(),
        })
    }

    // Versions are timestamps, not contiguous sequence numbers. A lagging MV
    // must match an actual replay prefix, not merely have a lower version.
    async fn replay(mut self, db: &mut PgConnection) -> Result<Repairs, RepositoryError> {
        let serializer = access_control_value_object_serializer();
        let mut plan = Repairs::default();
        for id in stream_ids(db).await? {
            let stored = self.access.remove(&id);
            let mut covered = stored.is_none();
            let mut current = None;
            for entry in history(db, id).await? {
                plan.events += 1;
                check_envelope(&entry)?;
                let Some((next, audit)) =
                    AccessProjectionWriter::apply(&entry, &serializer, current.as_ref())
                        .map_err(|_| incomplete_history())?
                else {
                    continue;
                };
                if next.product.is_empty()
                    || next.role.is_empty()
                    || id != agent_access_id(&next.product, &next.role)
                {
                    return Err(incomplete_history());
                }
                covered |= stored.as_ref() == Some(&next);
                for item in audit {
                    match self.audit.remove(&item.id) {
                        Some(saved) if saved != item => return Err(incomplete_history()),
                        Some(_) => (),
                        None => plan.audit.push(item),
                    }
                }
                current = Some(next);
            }
            if !covered {
                return Err(incomplete_history());
            }
            if current != stored {
                plan.access.push(current.ok_or_else(incomplete_history)?);
            }
        }
        if !self.access.is_empty() || !self.audit.is_empty() {
            return Err(incomplete_history());
        }
        Ok(plan)
    }
}

// The generic DTF decoder inserts envelopes into a key map. Do not silently
// accept a repeated key or a mismatched VO that the projector would ignore.
fn check_envelope(entry: &DomainEventEntry) -> Result<(), RepositoryError> {
    if !matches!(entry.result.as_str(), "Success" | "WithWarnings") {
        return Err(incomplete_history());
    }
    let values: Vec<serde_json::Value> = serde_json::from_str(&entry.changed_value_objects_json)
        .map_err(|_| incomplete_history())?;
    let mut keys = BTreeSet::new();
    for value in &values {
        let key = value["key"].as_str().ok_or_else(incomplete_history)?;
        let expected = match key {
            "Root" => "AgentAccessRoot",
            "WriteAccess" | "ReadAccess" => key,
            "Managers" => "AccessManagerList",
            "Delegations" => "TopicDelegationList",
            _ => return Err(incomplete_history()),
        };
        if !keys.insert(key) || value["type"] != expected {
            return Err(incomplete_history());
        }
    }
    Ok(())
}

#[derive(Default)]
struct Repairs {
    events: u64,
    access: Vec<AgentAccessReadModel>,
    audit: Vec<DelegationAuditReadModel>,
}

impl Repairs {
    fn require_current(&self) -> Result<(), RepositoryError> {
        if !self.access.is_empty() || !self.audit.is_empty() {
            return Err(RepositoryError::Failure(
                "stale AccessControl projections: rebuild offline before serving".into(),
            ));
        }
        Ok(())
    }

    // No uncovered row exists, so there is nothing to delete. In particular,
    // retain the original spelling of already-current .NET JSONB verbatim.
    async fn apply(&self, db: &mut PgConnection) -> Result<(), RepositoryError> {
        for row in &self.access {
            postgres_read::upsert_agent_access(&mut *db, row).await?;
        }
        for row in &self.audit {
            postgres_read::upsert_delegation_audit(&mut *db, row).await?;
        }
        Ok(())
    }
}

fn incomplete_history() -> RepositoryError {
    RepositoryError::Failure(
        "incomplete or inconsistent AccessControl history: reconcile offline".into(),
    )
}

fn database_error(error: sqlx::Error) -> RepositoryError {
    map_sqlx_error("verify AccessControl history", error)
}

pub(crate) async fn stream_ids(db: &mut PgConnection) -> Result<Vec<Uuid>, RepositoryError> {
    sqlx::query_scalar(
        r#"SELECT DISTINCT "Id" FROM "Commands"."DomainEvents"
        WHERE "BoundedContext"='IAccessControl' ORDER BY "Id""#,
    )
    .fetch_all(db)
    .await
    .map_err(database_error)
}

// Read on the very same connection, including uncommitted offline corrections.
pub(crate) async fn history(
    db: &mut PgConnection,
    id: Uuid,
) -> Result<Vec<DomainEventEntry>, RepositoryError> {
    sqlx::query(
        r#"SELECT "Id","Version","CorrelationToken","BoundedContext","CommandName",
        "SubjectName", COALESCE("ChangedValueObjectsJson"::text,'[]') AS changes,
        COALESCE("Result",'') AS result,"CreatedAt" FROM "Commands"."DomainEvents"
        WHERE "BoundedContext"='IAccessControl' AND "Id"=$1 ORDER BY "Version""#,
    )
    .bind(id)
    .try_map(|row: sqlx::postgres::PgRow| {
        Ok(DomainEventEntry {
            id: row.try_get("Id")?,
            version: row.try_get("Version")?,
            correlation_token: row.try_get("CorrelationToken")?,
            bounded_context: row.try_get("BoundedContext")?,
            command_name: row.try_get("CommandName")?,
            subject_name: row.try_get("SubjectName")?,
            changed_value_objects_json: row.try_get("changes")?,
            result: row.try_get("result")?,
            created_at: row.try_get("CreatedAt")?,
        })
    })
    .fetch_all(db)
    .await
    .map_err(database_error)
}
