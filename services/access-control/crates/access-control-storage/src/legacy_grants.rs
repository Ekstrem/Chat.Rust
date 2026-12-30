//! One-time, offline migration of the owner-approved chat_access snapshot.
//! Not a fallback for new grants, zero expiry, or an already patched MV.

use access_control_domain::{AccessTarget, Aggregate};
use access_control_domain_services::access_control_value_object_serializer;
use access_control_internal_contracts::{agent_access_id, deterministic_id, AgentAccessReadModel};
use dtf_commandrepo_postgres::DomainEventEntry;
use dtf_seedworks::{AnemicModel, CommandToAggregate, RepositoryError};
use serde_json::Value;
use sqlx::{PgConnection, PgPool, Row};
use uuid::Uuid;

use crate::{
    postgres_read::load_agent_access_by_id, AccessEventSerializer, AccessProjectionWriter,
    PostgresAccessControlStore,
};

type Result<T> = std::result::Result<T, Box<dyn std::error::Error + Send + Sync>>;
const COMMAND: &str = "PreserveLegacyGrants20261230";
// Latest possible grant time: the owner's original preservation request, not the run date.
const DECISION: i64 = 1_798_637_766_789;

/// Calculate once on the verified pre-0002 rehearsal backup, NOT on the destination.
pub const INVENTORY: &str = r#"SELECT count(*), encode(sha256(convert_to(jsonb_agg(
    jsonb_build_array("Id","Product","Role","Version","WriteTargets","ReadTargets")
    ORDER BY "Id")::text, 'UTF8')), 'hex') FROM "ReadModel"."agent_access""#;

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Mode {
    Check,
    Apply,
}

// After cutover compare against the latest state, NOT a permanent allowlist.
// A crash between durable revoke and projection must never restore access.
pub(crate) async fn verify_projections(
    store: &PostgresAccessControlStore,
) -> std::result::Result<(), RepositoryError> {
    let mut ids: Vec<Uuid> = sqlx::query_scalar(
        r#"SELECT DISTINCT "Id" FROM "Commands"."DomainEvents"
        WHERE "BoundedContext"='IAccessControl' AND "CommandName"=$1"#,
    )
    .bind(COMMAND)
    .fetch_all(store.event_store().pool())
    .await
    .map_err(|e| RepositoryError::Failure(e.to_string()))?;
    // The superseded MV-only patch may already have run on a rehearsal copy.
    // Its timestamp can also be a real expiry. Only compare; never renew it.
    let suspect: Vec<Uuid> = sqlx::query_scalar(
        r#"SELECT "Id" FROM "ReadModel"."agent_access"
        WHERE ("WriteTargets" || "ReadTargets") @> '[{"expiresAt":1796774399000}]'::jsonb"#,
    )
    .fetch_all(store.read_store().pool())
    .await
    .map_err(|e| RepositoryError::Failure(e.to_string()))?;
    ids.extend(suspect);
    ids.sort_unstable();
    ids.dedup();
    for id in ids {
        let entries = store.event_store().load_entries(id).await?;
        let model = AccessEventSerializer::rehydrate(&entries, store.event_store().serializer())
            .map_err(|e| RepositoryError::Failure(e.to_string()))?
            .ok_or_else(|| RepositoryError::Failure("missing corrected stream".into()))?;
        let expected =
            AccessProjectionWriter::build(id, model.version, &model.value_objects(), None);
        if store.read_store().agent_access(id).await? != Some(expected) {
            return Err(RepositoryError::Failure(
                "stale corrected projection: reconcile offline before serving".into(),
            ));
        }
    }
    Ok(())
}

/// Both schemas must be in the same offline database. Check exercises the
/// actual writes, including uniqueness constraints, but does not commit them.
pub async fn preserve(pool: &PgPool, approved_sha256: &str, mode: Mode) -> Result<(usize, usize)> {
    let mut tx = pool.begin().await?;
    sqlx::query(
        r#"LOCK TABLE "Commands"."DomainEvents", "ReadModel"."agent_access"
        IN SHARE ROW EXCLUSIVE MODE NOWAIT"#,
    )
    .execute(&mut *tx)
    .await?;
    let (rows, digest): (i64, Option<String>) =
        sqlx::query_as(INVENTORY).fetch_one(&mut *tx).await?;
    if rows != 5 || digest.as_deref() != Some(approved_sha256) {
        return Err("not the approved pre-0002 snapshot; stop and reconcile offline".into());
    }
    let ids: Vec<Uuid> =
        sqlx::query_scalar(r#"SELECT "Id" FROM "ReadModel"."agent_access" ORDER BY "Id""#)
            .fetch_all(&mut *tx)
            .await?;
    let streams: Vec<Uuid> = sqlx::query_scalar(
        r#"SELECT DISTINCT "Id" FROM "Commands"."DomainEvents"
        WHERE "BoundedContext"='IAccessControl' ORDER BY "Id""#,
    )
    .fetch_all(&mut *tx)
    .await?;
    if streams != ids {
        return Err("rebuild would change the set of subjects".into());
    }
    let mut counts = (0, 0);
    for id in ids {
        let (write, read) = preserve_subject(&mut tx, id, approved_sha256).await?;
        counts.0 += write;
        counts.1 += read;
    }
    if counts.0 + counts.1 != 9 {
        return Err("expected exactly nine unrevoked grants without their own expiry".into());
    }
    if mode == Mode::Check {
        tx.rollback().await?;
    } else {
        tx.commit().await?;
    }
    Ok(counts)
}

async fn preserve_subject(db: &mut PgConnection, id: Uuid, digest: &str) -> Result<(usize, usize)> {
    let serializer = access_control_value_object_serializer();
    let entries = history(db, id).await?;
    let model =
        AccessEventSerializer::rehydrate(&entries, &serializer)?.ok_or("missing history")?;
    let preimage = sqlx::query(r#"SELECT * FROM "ReadModel"."agent_access" WHERE "Id"=$1"#)
        .bind(id)
        .fetch_one(&mut *db)
        .await?;
    let mut writes = normalize_legacy(preimage.try_get("WriteTargets")?)?;
    let mut reads = normalize_legacy(preimage.try_get("ReadTargets")?)?;
    let row = AgentAccessReadModel {
        id,
        product: preimage.try_get("Product")?,
        role: preimage.try_get("Role")?,
        version: preimage.try_get("Version")?,
        write_targets: serde_json::from_value(writes.clone())?,
        read_targets: serde_json::from_value(reads.clone())?,
        managers: serde_json::from_value(preimage.try_get("Managers")?)?,
        delegations: serde_json::from_value(preimage.try_get("Delegations")?)?,
    };
    if id != agent_access_id(&row.product, &row.role)
        || row != AccessProjectionWriter::build(id, model.version, &model.value_objects(), None)
    {
        return Err("replay and projection differ; refusing to grant".into());
    }
    let write = eligible(&writes, &entries, "WriteAccess")?;
    let read = eligible(&reads, &entries, "ReadAccess")?;
    if write.is_empty() && read.is_empty() {
        return Ok((0, 0));
    }

    let command = CommandToAggregate::commit(
        deterministic_id(&[COMMAND, digest, &id.to_string()]),
        COMMAND,
        "@EX",
        0,
    );
    let result = Aggregate::create_instance(model)
        .preserve_legacy_grants(&command, &write, &read)
        .ok_or("ineligible target")?;
    let entry = DomainEventEntry::from_event(&result.try_event()?, &serializer)?;
    let (projected, _) = AccessProjectionWriter::apply(&entry, &serializer, Some(&row))?
        .ok_or("missing correction projection")?;
    // DTF save() owns its transaction. Here all subjects and their MVs must
    // commit together, under the write lock and after checking every stream tip.
    sqlx::query(
        r#"INSERT INTO "Commands"."DomainEvents" ("Id","Version","CorrelationToken",
        "BoundedContext","CommandName","SubjectName","ChangedValueObjectsJson","Result","CreatedAt")
        VALUES ($1,$2,$3,$4,$5,$6,$7::jsonb,$8,$9)"#,
    )
    .bind(id)
    .bind(entry.version)
    .bind(entry.correlation_token)
    .bind(&entry.bounded_context)
    .bind(&entry.command_name)
    .bind(&entry.subject_name)
    .bind(&entry.changed_value_objects_json)
    .bind(&entry.result)
    .bind(entry.created_at)
    .execute(&mut *db)
    .await?;
    // Keep order, optional fields and unrelated JSON verbatim.
    for &i in &write {
        writes[i]["expiresAt"] = projected.write_targets[i].expires_at.into();
    }
    for &i in &read {
        reads[i]["expiresAt"] = projected.read_targets[i].expires_at.into();
    }
    sqlx::query(
        r#"UPDATE "ReadModel"."agent_access"
        SET "WriteTargets"=$2,"ReadTargets"=$3,"Version"=$4 WHERE "Id"=$1 AND "Version"=$5"#,
    )
    .bind(id)
    .bind(writes)
    .bind(reads)
    .bind(entry.version)
    .bind(row.version)
    .execute(&mut *db)
    .await?;
    let replay = AccessEventSerializer::rehydrate(&history(db, id).await?, &serializer)?
        .ok_or("missing correction")?;
    if projected != AccessProjectionWriter::build(id, replay.version, &replay.value_objects(), None)
        || load_agent_access_by_id(&mut *db, id).await?.as_ref() != Some(&projected)
    {
        return Err("correction replay mismatch".into());
    }
    Ok((write.len(), read.len()))
}

// Read on the very same connection, including uncommitted corrections.
async fn history(db: &mut PgConnection, id: Uuid) -> Result<Vec<DomainEventEntry>> {
    Ok(sqlx::query(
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
    .await?)
}

// Accept the old PascalCase read fixture only inside the pinned, offline
// migration. Never interpret a previously ignored ExpiresAt as a new allow.
fn normalize_legacy(mut raw: Value) -> Result<Value> {
    fn rename(value: &mut Value, names: &[(&str, &str)]) -> Result<()> {
        let fields = value.as_object_mut().ok_or("expected legacy object")?;
        for &(old, new) in names {
            if let Some(value) = fields.remove(old) {
                if fields.insert(new.into(), value).is_some() {
                    return Err("ambiguous legacy field".into());
                }
            }
        }
        Ok(())
    }
    for item in raw.as_array_mut().ok_or("expected targets array")? {
        if item.get("Target").is_some()
            && item.get("expiresAt").is_none()
            && item.get("ExpiresAt").is_none()
        {
            rename(
                item,
                &[
                    ("Target", "target"),
                    ("GrantedAt", "grantedAt"),
                    ("RevokedAt", "revokedAt"),
                    ("Throttle", "throttle"),
                ],
            )?;
            if !item["throttle"].is_null() {
                rename(
                    &mut item["throttle"],
                    &[
                        ("MaxPerHour", "maxPerHour"),
                        ("MaxPerWindow", "maxPerWindow"),
                        ("WindowMs", "windowMs"),
                        ("EscalationRole", "escalationRole"),
                    ],
                )?;
            }
        }
    }
    Ok(raw)
}

// Do not lose the distinction between absent and explicit 0 during serde.
fn targets(raw: &Value) -> Result<Vec<(AccessTarget, bool)>> {
    raw.as_array()
        .ok_or("expected targets array")?
        .iter()
        .map(|item| {
            let missing = item.get("expiresAt").is_none();
            Ok((serde_json::from_value(item.clone())?, missing))
        })
        .collect()
}

fn eligible(raw: &Value, entries: &[DomainEventEntry], key: &str) -> Result<Vec<usize>> {
    let current = targets(raw)?;
    let mut selected = Vec::new();
    for (i, (grant, missing)) in current.iter().enumerate() {
        if *missing && grant.revoked_at.is_none() {
            if grant.granted_at > DECISION {
                return Err("grant postdates the decision".into());
            }
            selected.push(i);
        }
    }
    let mut latest = Vec::new();
    for entry in entries {
        let changes: Vec<Value> = serde_json::from_str(&entry.changed_value_objects_json)?;
        let mut lists = changes.iter().filter(|v| v["key"] == key);
        let Some(list) = lists.next() else { continue };
        if lists.next().is_some()
            || list["type"] != key
            || !matches!(entry.result.as_str(), "Success" | "WithWarnings")
        {
            return Err("ambiguous access list".into());
        }
        latest = targets(&list["payload"]["targets"])?;
        for &i in &selected {
            let grant = &current[i].0;
            for (prior, missing) in &latest {
                if prior.granted_at == grant.granted_at
                    && prior.target.eq_ignore_ascii_case(&grant.target)
                    && (!missing || prior != grant)
                {
                    return Err("original grant expired, revoked or changed".into());
                }
            }
        }
    }
    if latest != current {
        return Err("raw grant provenance mismatch".into());
    }
    Ok(selected)
}
