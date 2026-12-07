//! Reuse actual saved scopes and reservations; no separate upstream chain per fault.
use super::*;
use dx::application::{
    error::AppError,
    validation_registration_scope::ValidationRegistrationScopes,
    validation_source_history::{
        ValidationSourceHistory, ValidationSourceHistoryQuery, ValidationSourceHistoryRepository,
    },
};
use std::{
    sync::atomic::{AtomicBool, Ordering},
    time::Duration,
};
#[path = "validation_recorded_ledger.rs"]
mod ledger;

fn query(s: &ValidationRegistrationScopes) -> ValidationSourceHistoryQuery<'_> {
    ValidationSourceHistoryQuery {
        scopes: s,
        reserved_bytes: 0,
        previous_source_bytes: s.source_bytes_used(),
        previous_visits: s.reference_visits(),
        timeout_seconds: 300,
    }
}
pub(crate) async fn exercise(
    pool: PgPool,
    scopes: ValidationRegistrationScopes,
    faults: bool,
) -> ValidationRegistrationScopes {
    tokio::spawn(async move {
        inner(&pool, &scopes, faults).await;
        scopes
    })
    .await
    .unwrap()
}
async fn inventory(
    pool: &PgPool,
    scopes: &ValidationRegistrationScopes,
    history: &ValidationSourceHistory,
) {
    let found = history.reservations();
    assert_eq!(
        found.snapshot_revision(),
        history.research().snapshot_revision()
    );
    assert_eq!(
        found.snapshot_read_at(),
        history.research().snapshot_read_at()
    );
    assert_eq!(
        found.snapshot_revision(),
        history.comparisons().snapshot_revision()
    );
    let ids: Vec<Uuid> =
        sqlx::query_scalar("SELECT job_id FROM validation_holdout_start ORDER BY job_id")
            .fetch_all(pool)
            .await
            .unwrap();
    assert!(!ids.is_empty());
    assert_eq!(
        found
            .reservations()
            .iter()
            .map(|s| s.job_id())
            .collect::<Vec<_>>(),
        ids
    );
    assert!(
        found
            .reservations()
            .iter()
            .any(|s| s.job_id() == scopes.protocol_id())
    );
    for old in found.reservations() {
        let body: Value = sqlx::query_scalar(
            "SELECT content FROM validation_observation_inventory WHERE job_id=$1",
        )
        .bind(old.job_id())
        .fetch_one(pool)
        .await
        .unwrap();
        assert_eq!(serde_json::to_value(old.scopes()).unwrap(), body);
        let recorded: Value =
            sqlx::query_scalar("SELECT content FROM validation_holdout_start WHERE job_id=$1")
                .bind(old.job_id())
                .fetch_one(pool)
                .await
                .unwrap();
        assert_eq!(old.recorded_ledger().content(), &recorded);
        assert!(
            !recorded["incomplete_reasons"]
                .as_array()
                .unwrap()
                .is_empty()
        );
        let (state,stored,reserved):(String,chrono::DateTime<chrono::Utc>,chrono::DateTime<chrono::Utc>)=sqlx::query_as("SELECT j.state,i.recorded_at,h.reserved_at FROM m1_job j JOIN validation_observation_inventory i ON i.job_id=j.id JOIN validation_holdout_start h ON h.job_id=j.id WHERE j.id=$1").bind(old.job_id()).fetch_one(pool).await.unwrap();
        assert_eq!(old.state_at_snapshot(), state);
        assert_eq!(old.clocks().reserved_at(), reserved);
        assert_eq!(old.clocks().scope_recorded_at(), stored);
        let expected = if scopes.all_test().target() == old.scopes().all_test().target() {
            old.scopes()
                .all_test()
                .observations()
                .iter()
                .filter(|k| scopes.all_test().observations().contains(k))
                .cloned()
                .collect::<Vec<_>>()
        } else {
            vec![]
        };
        assert_eq!(old.overlap().shared, expected);
    }
    assert!(history.research().source_bytes_used() > found.source_bytes_used());
    assert!(history.research().reference_visits() > found.reference_visits());
    assert!(history.comparisons().source_bytes_used() < history.source_bytes_used());
    super::super::validation_history_catalog::assert_catalog(pool, history).await;
    println!(
        "actual prior reservation scopes: {} complete parents, original scope bodies/physical rows/clocks and full intersections match the stored originals; same revision/read_at",
        found.reservations().len()
    );
}
async fn inner(pool: &PgPool, scopes: &ValidationRegistrationScopes, faults: bool) {
    let one = super::super::comparison_body_queries::readonly(pool).await;
    let reader = PgStore::for_fixtures(one.clone());
    let before = super::writes::rows(pool).await;
    let base = reader
        .validation_source_history(query(scopes), &|| Ok(()))
        .await
        .unwrap();
    inventory(pool, scopes, &base).await;
    super::history_uses::assert_projection(pool, &base).await;
    super::super::validation_history_complete::exercise(pool, &reader, scopes).await;
    if faults {
        assert!(!scopes.all_test().observations().is_empty());
        corrupted(pool, &reader, scopes).await;
        ledger::faults(pool, &reader, scopes).await;
        ledger::concurrent(pool, &one, &reader, scopes, &base).await;
        concurrent(pool, &one, &reader, scopes, &base).await;
        interrupted(pool, &one, &reader, scopes).await;
        let rules = dx::domain::validation_rules::ValidationRules::baseline();
        let bytes = base.source_bytes_used() - scopes.source_bytes_used();
        let visits = base.reference_visits() - scopes.reference_visits();
        let mut exact = query(scopes);
        exact.reserved_bytes = base.retained_bytes();
        exact.previous_source_bytes = rules.maximum_source_bytes - bytes;
        exact.previous_visits = rules.maximum_visits - visits;
        let prefix_delta = exact.previous_visits - scopes.reference_visits();
        let result = reader
            .validation_source_history(exact, &|| Ok(()))
            .await
            .unwrap();
        assert_eq!(result.source_bytes_used(), rules.maximum_source_bytes);
        assert_eq!(result.reference_visits(), rules.maximum_visits);
        let mut actual = serde_json::to_value(result.reservations().reservations()).unwrap();
        let expected = serde_json::to_value(base.reservations().reservations()).unwrap();
        for (a, b) in actual
            .as_array_mut()
            .unwrap()
            .iter_mut()
            .zip(expected.as_array().unwrap())
        {
            let counted = &mut a["overlap"]["reference_visits"];
            let original = &b["overlap"]["reference_visits"];
            assert_eq!(
                counted.as_u64().unwrap(),
                original.as_u64().unwrap() + prefix_delta as u64
            );
            *counted = original.clone();
        }
        assert_eq!(actual, expected);
        drop(result);
        for bytes_limit in [true, false] {
            let mut q = query(scopes);
            q.reserved_bytes = base.retained_bytes();
            q.previous_source_bytes = rules.maximum_source_bytes - bytes;
            q.previous_visits = rules.maximum_visits - visits;
            if bytes_limit {
                q.previous_source_bytes += 1;
            } else {
                q.previous_visits += 1;
            }
            assert_eq!(
                reader
                    .validation_source_history(q, &|| Ok(()))
                    .await
                    .unwrap_err()
                    .code(),
                "capacity_exceeded"
            );
        }
        println!(
            "actual nonempty reservation scopes: full keys, original/physical corruption, later commit, real blocked cancellation/deadline and exact shared limits verified"
        );
    }
    assert_eq!(super::writes::rows(pool).await, before);
    if faults {
        ledger::later_publication(pool, &reader, scopes, &base).await;
    }
    one.close().await;
}
async fn corrupted(pool: &PgPool, reader: &PgStore, scopes: &ValidationRegistrationScopes) {
    for (name, select, damage, repair) in [
        (
            "inventory body",
            "SELECT content FROM validation_observation_inventory WHERE job_id=$1",
            "UPDATE validation_observation_inventory SET content=content||'{\"synthetic_corruption\":true}'::jsonb WHERE job_id=$1",
            "UPDATE validation_observation_inventory SET content=$2 WHERE job_id=$1",
        ),
        (
            "source counts",
            "SELECT to_jsonb(purpose_counts) FROM validation_observation_source WHERE job_id=$1 AND ordinal=0",
            "UPDATE validation_observation_source SET purpose_counts[1]=purpose_counts[1]+1 WHERE job_id=$1 AND ordinal=0",
            "UPDATE validation_observation_source SET purpose_counts=ARRAY(SELECT value::int FROM jsonb_array_elements_text($2::jsonb)) WHERE job_id=$1 AND ordinal=0",
        ),
        (
            "original observation",
            "SELECT to_jsonb(observation_id) FROM validation_observation WHERE job_id=$1 AND source_ordinal=0 AND ordinal=0",
            "UPDATE validation_observation SET observation_id=repeat('f',64) WHERE job_id=$1 AND source_ordinal=0 AND ordinal=0",
            "UPDATE validation_observation SET observation_id=$2::jsonb#>>'{}' WHERE job_id=$1 AND source_ordinal=0 AND ordinal=0",
        ),
        (
            "late scope clock",
            "SELECT to_jsonb(recorded_at) FROM validation_observation_inventory WHERE job_id=$1",
            "UPDATE validation_observation_inventory SET recorded_at=clock_timestamp()+interval '1 day' WHERE job_id=$1",
            "UPDATE validation_observation_inventory SET recorded_at=($2::jsonb#>>'{}')::timestamptz WHERE job_id=$1",
        ),
        (
            "reservation scope root",
            "SELECT to_jsonb(scope_hash) FROM validation_holdout_start WHERE job_id=$1",
            "UPDATE validation_holdout_start SET scope_hash=repeat('f',64) WHERE job_id=$1",
            "UPDATE validation_holdout_start SET scope_hash=$2::jsonb#>>'{}' WHERE job_id=$1",
        ),
    ] {
        let saved: Value = sqlx::query_scalar(select)
            .bind(scopes.protocol_id())
            .fetch_one(pool)
            .await
            .unwrap();
        mutate(pool, scopes.protocol_id(), damage, None).await;
        let result = reader
            .validation_source_history(query(scopes), &|| Ok(()))
            .await;
        mutate(pool, scopes.protocol_id(), repair, Some(saved)).await;
        assert_eq!(result.expect_err(name).code(), "context_conflict", "{name}");
    }
}
async fn mutate(pool: &PgPool, id: Uuid, sql: &'static str, body: Option<Value>) {
    let mut tx = pool.begin().await.unwrap();
    sqlx::query("SET LOCAL session_replication_role=replica")
        .execute(&mut *tx)
        .await
        .unwrap();
    let q = sqlx::query(sql).bind(id);
    let q = if let Some(body) = body {
        q.bind(body)
    } else {
        q
    };
    assert_eq!(q.execute(&mut *tx).await.unwrap().rows_affected(), 1);
    tx.commit().await.unwrap();
}
async fn blocked(pool: &PgPool, pid: i32) {
    blocked_on(pool, pid, "validation_observation").await;
}
async fn blocked_on(pool: &PgPool, pid: i32, relation: &str) {
    tokio::time::timeout(
        Duration::from_secs(2),
        wait_for_relation(pool, pid, relation),
    )
    .await
    .expect("prior reservation reader did not reach its actual physical relation lock");
}
async fn wait_for_relation(pool: &PgPool, pid: i32, relation: &str) {
    loop {
        let yes:bool=sqlx::query_scalar("SELECT EXISTS(SELECT 1 FROM pg_locks l JOIN pg_stat_activity a USING(pid) WHERE l.pid=$1 AND l.locktype='relation' AND l.relation=$2::text::regclass AND NOT l.granted AND a.wait_event_type='Lock' AND cardinality(pg_blocking_pids(l.pid))>0)").bind(pid).bind(relation).fetch_one(pool).await.unwrap();
        if yes {
            break;
        }
        tokio::time::sleep(Duration::from_millis(5)).await;
    }
}
async fn concurrent(
    pool: &PgPool,
    one: &PgPool,
    reader: &PgStore,
    scopes: &ValidationRegistrationScopes,
    base: &ValidationSourceHistory,
) {
    let id = scopes.protocol_id();
    let saved: Value =
        sqlx::query_scalar("SELECT content FROM validation_observation_inventory WHERE job_id=$1")
            .bind(id)
            .fetch_one(pool)
            .await
            .unwrap();
    let pid: i32 = sqlx::query_scalar("SELECT pg_backend_pid()")
        .fetch_one(one)
        .await
        .unwrap();
    let mut writer = pool.begin().await.unwrap();
    sqlx::query("LOCK TABLE validation_observation IN ACCESS EXCLUSIVE MODE")
        .execute(&mut *writer)
        .await
        .unwrap();
    let write = async {
        blocked(pool, pid).await;
        sqlx::query("SET LOCAL session_replication_role=replica")
            .execute(&mut *writer)
            .await
            .unwrap();
        sqlx::query("UPDATE validation_observation_inventory SET content=content||'{\"synthetic_corruption\":true}'::jsonb WHERE job_id=$1").bind(id).execute(&mut *writer).await.unwrap();
        writer.commit().await.unwrap();
    };
    let (old, ()) = tokio::join!(
        reader.validation_source_history(query(scopes), &|| Ok(())),
        write
    );
    let fresh = reader
        .validation_source_history(query(scopes), &|| Ok(()))
        .await;
    mutate(
        pool,
        id,
        "UPDATE validation_observation_inventory SET content=$2 WHERE job_id=$1",
        Some(saved),
    )
    .await;
    let old = old.unwrap();
    assert_eq!(
        serde_json::to_value(old.reservations().reservations()).unwrap(),
        serde_json::to_value(base.reservations().reservations()).unwrap()
    );
    assert_eq!(
        old.reservations().snapshot_revision(),
        base.reservations().snapshot_revision()
    );
    assert_eq!(fresh.unwrap_err().code(), "context_conflict");
}
async fn interrupted(
    pool: &PgPool,
    one: &PgPool,
    reader: &PgStore,
    scopes: &ValidationRegistrationScopes,
) {
    for cancel in [true, false] {
        let pid: i32 = sqlx::query_scalar("SELECT pg_backend_pid()")
            .fetch_one(one)
            .await
            .unwrap();
        let mut tx = pool.begin().await.unwrap();
        sqlx::query("LOCK TABLE validation_observation IN ACCESS EXCLUSIVE MODE")
            .execute(&mut *tx)
            .await
            .unwrap();
        let stop = AtomicBool::new(false);
        let check = || {
            if stop.load(Ordering::SeqCst) {
                Err(AppError::WorkTimeout)
            } else {
                Ok(())
            }
        };
        let mut q = query(scopes);
        if !cancel {
            q.timeout_seconds = 1;
        }
        let observe = async {
            blocked(pool, pid).await;
            if cancel {
                stop.store(true, Ordering::SeqCst);
            }
        };
        let (result, ()) = tokio::join!(reader.validation_source_history(q, &check), observe);
        tx.rollback().await.unwrap();
        assert_eq!(result.unwrap_err().code(), "work_timeout");
        assert_eq!(
            sqlx::query_scalar::<_, String>("SHOW default_transaction_read_only")
                .fetch_one(one)
                .await
                .unwrap(),
            "on"
        );
    }
}
