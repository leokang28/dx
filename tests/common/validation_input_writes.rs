//! Actual atomic writer checks reuse one complete preparation and a disposable test parent.
use super::Case;
use dx::{
    application::{
        error::AppError,
        m1_worker::M1JobRepository,
        validation_input_publication::{PreparedValidationInputWrite, ValidationInputWriteKind},
        validation_input_writes::{
            ValidationInputCommit, ValidationInputWriteRepository, ValidationInputWriteRequest,
        },
        validation_statistics_registration::ValidationStatisticsUsage,
    },
    domain::{m1_job::M1Lease, validation_rules::ValidationRules},
    infrastructure::facts::PgStore,
};
use serde_json::Value;
use sqlx::PgPool;
use std::{
    sync::atomic::{AtomicBool, Ordering},
    time::Duration,
};
use uuid::Uuid;

const TABLES: &[(&str, &str)] = &[
    ("m1_job", "id"),
    ("m1_attempt", "job_id"),
    ("validation_statistics_plan", "job_id"),
    ("validation_statistics_source", "job_id"),
    ("validation_statistics_unit", "job_id"),
    ("validation_statistics_receipt", "job_id"),
    ("validation_evaluation_source", "job_id"),
    ("validation_evaluation_page", "job_id"),
    ("validation_evaluation_scan", "job_id"),
    ("validation_evaluation_publication_source", "job_id"),
    ("validation_evaluation_page_publication", "job_id"),
    ("validation_evaluation_scan_publication", "job_id"),
    ("validation_calibration_source", "job_id"),
    ("validation_calibration", "job_id"),
    ("validation_calibration_page", "job_id"),
];
pub(super) async fn snapshot(pool: &PgPool, id: Uuid) -> Vec<Value> {
    let mut result = Vec::new();
    for (table, key) in TABLES {
        result.push(sqlx::query_scalar(sqlx::AssertSqlSafe(format!("SELECT coalesce(jsonb_agg(to_jsonb(t) ORDER BY to_jsonb(t)::text),'[]'::jsonb) FROM {table} t WHERE {key}=$1"))).bind(id).fetch_one(pool).await.unwrap());
    }
    result
}
pub(super) async fn restore(pool: &PgPool, id: Uuid, original: &[Value]) {
    // Only this fixture parent is reset after its assertions. All previous complete rows/clocks
    // are reinserted exactly; other parents and upstream research/comparisons are untouched.
    let mut tx = pool.begin().await.unwrap();
    sqlx::query("SET LOCAL session_replication_role=replica")
        .execute(&mut *tx)
        .await
        .unwrap();
    for (table, key) in TABLES.iter().rev() {
        sqlx::query(sqlx::AssertSqlSafe(format!(
            "DELETE FROM {table} WHERE {key}=$1"
        )))
        .bind(id)
        .execute(&mut *tx)
        .await
        .unwrap();
    }
    for ((table, _), rows) in TABLES.iter().zip(original) {
        sqlx::query(sqlx::AssertSqlSafe(format!(
            "INSERT INTO {table} SELECT * FROM jsonb_populate_recordset(NULL::{table},$1)"
        )))
        .bind(rows)
        .execute(&mut *tx)
        .await
        .unwrap();
    }
    tx.commit().await.unwrap();
    assert_eq!(snapshot(pool, id).await, original);
}
fn query<'a>(
    case: &'a Case,
    lease: &'a M1Lease,
    p: &'a PreparedValidationInputWrite,
    usage: ValidationStatisticsUsage,
) -> ValidationInputWriteRequest<'a> {
    ValidationInputWriteRequest {
        lease,
        expected: case.encoding,
        prepared: p,
        previous_usage: usage,
        reserved_bytes: case
            .writes
            .iter()
            .map(|v| v.retained_bytes())
            .sum::<usize>()
            - p.retained_bytes(),
        timeout_seconds: 300,
    }
}
fn assert_ack(a: &ValidationInputCommit, p: &PreparedValidationInputWrite) {
    assert_eq!(a.protocol_id(), p.protocol_id());
    assert_eq!(a.source_index(), p.source_index());
    assert_eq!(a.content_hash(), p.content_hash());
    assert!(a.saved_at() <= a.published_at());
    match p.kind() {
        ValidationInputWriteKind::Page {
            unit_ordinal,
            page_ordinal,
            ..
        } => {
            assert_eq!(a.unit_ordinal(), Some(*unit_ordinal));
            assert_eq!(a.page_ordinal(), Some(*page_ordinal));
        }
        _ => {
            assert_eq!(a.unit_ordinal(), None);
            assert_eq!(a.page_ordinal(), None);
        }
    }
}
fn previous(case: &Case) -> ValidationStatisticsUsage {
    ValidationStatisticsUsage {
        source_bytes: case
            .writes
            .iter()
            .map(|w| w.usage().source_bytes)
            .max()
            .unwrap(),
        reference_visits: case
            .writes
            .iter()
            .map(|w| w.usage().reference_visits)
            .max()
            .unwrap(),
        workspace_peak_bytes: case
            .writes
            .iter()
            .map(|w| w.usage().workspace_peak_bytes)
            .max()
            .unwrap(),
    }
}
async fn prerequisites(pool: &PgPool, case: &Case<'_>, p: &PreparedValidationInputWrite) {
    let until=match p.kind(){ValidationInputWriteKind::Page {unit_ordinal,..}=>*unit_ordinal,
        _=>sqlx::query_scalar::<_,i32>("SELECT min(ordinal) FROM validation_statistics_unit WHERE job_id=$1 AND (content#>>'{work,source_index}')::int=$2 AND content#>>'{work,kind}'='source_raw_diagnostics'").bind(case.id).bind(p.source_index() as i32).fetch_one(pool).await.unwrap() as usize};
    let mut tx = pool.begin().await.unwrap();
    case.prefix(&mut tx, until).await;
    tx.commit().await.unwrap();
}
pub(super) async fn verify(pool: &PgPool, case: &Case<'_>) {
    let before = snapshot(pool, case.id).await;
    assert!(before[2].as_array().unwrap().is_empty());
    let mut tx = case.setup(pool).await;
    sqlx::query("SET LOCAL session_replication_role=replica")
        .execute(&mut *tx)
        .await
        .unwrap();
    for table in [
        "validation_evaluation_scan",
        "validation_evaluation_page",
        "validation_evaluation_source",
    ] {
        sqlx::query(sqlx::AssertSqlSafe(format!(
            "DELETE FROM {table} WHERE job_id=$1"
        )))
        .bind(case.id)
        .execute(&mut *tx)
        .await
        .unwrap();
    }
    sqlx::query("SET LOCAL session_replication_role=origin")
        .execute(&mut *tx)
        .await
        .unwrap();
    tx.commit().await.unwrap();
    let store = PgStore::for_fixtures(pool.clone());
    let lease = M1Lease {
        job: store.m1_job(case.id).await.unwrap(),
        owner_token: case.owner,
    };
    let first = &case.writes[0];
    let mut usage = previous(case);
    prerequisites(pool, case, first).await;
    let ready = snapshot(pool, case.id).await;
    let table = if matches!(first.kind(), ValidationInputWriteKind::Page { .. }) {
        "validation_evaluation_page_publication"
    } else {
        "validation_evaluation_scan_publication"
    };
    for deferred in [false, true] {
        sqlx::query("CREATE FUNCTION synthetic_reject_input_write() RETURNS trigger LANGUAGE plpgsql AS $$ BEGIN RAISE EXCEPTION 'synthetic final publication failure' USING ERRCODE='23514'; END; $$").execute(pool).await.unwrap();
        let trigger = if deferred {
            format!(
                "CREATE CONSTRAINT TRIGGER synthetic_reject_input_write AFTER INSERT ON {table} DEFERRABLE INITIALLY DEFERRED FOR EACH ROW EXECUTE FUNCTION synthetic_reject_input_write()"
            )
        } else {
            format!(
                "CREATE TRIGGER synthetic_reject_input_write BEFORE INSERT ON {table} FOR EACH ROW EXECUTE FUNCTION synthetic_reject_input_write()"
            )
        };
        sqlx::query(sqlx::AssertSqlSafe(trigger))
            .execute(pool)
            .await
            .unwrap();
        let error = store
            .publish_validation_input(query(case, &lease, first, usage), &|| Ok(()))
            .await
            .unwrap_err();
        assert!(
            matches!(error,AppError::Storage{ref code,..} if code=="23514"),
            "{error}"
        );
        assert_eq!(
            snapshot(pool, case.id).await,
            ready,
            "raw body/anchor/receipt survived failed publication"
        );
        sqlx::query(sqlx::AssertSqlSafe(format!(
            "DROP TRIGGER synthetic_reject_input_write ON {table}"
        )))
        .execute(pool)
        .await
        .unwrap();
        sqlx::query("DROP FUNCTION synthetic_reject_input_write()")
            .execute(pool)
            .await
            .unwrap();
    }
    for fault in 0..4 {
        let mut q = query(case, &lease, first, usage);
        let rules = ValidationRules::baseline();
        match fault {
            0 => q.reserved_bytes = rules.maximum_frozen_bytes,
            1 => q.previous_usage.source_bytes = rules.maximum_source_bytes,
            2 => q.previous_usage.reference_visits = rules.maximum_visits,
            3 => q.timeout_seconds = 0,
            _ => unreachable!(),
        };
        assert_eq!(
            store
                .publish_validation_input(q, &|| Ok(()))
                .await
                .unwrap_err()
                .code(),
            if fault == 3 {
                "context_conflict"
            } else {
                "capacity_exceeded"
            }
        );
        assert_eq!(snapshot(pool, case.id).await, ready);
    }
    interruption(pool, case, &lease, first, usage).await;
    let check = || Ok(());
    let (a, b) = tokio::join!(
        Box::pin(store.publish_validation_input(query(case, &lease, first, usage), &check)),
        Box::pin(store.publish_validation_input(query(case, &lease, first, usage), &check))
    );
    let a = a.unwrap();
    let b = b.unwrap();
    assert_ack(&a, first);
    assert_ack(&b, first);
    assert_eq!(a.published_at(), b.published_at());
    assert_eq!(a.saved_at(), b.saved_at());
    usage = if a.usage().source_bytes >= b.usage().source_bytes {
        a.usage()
    } else {
        b.usage()
    };
    let committed = snapshot(pool, case.id).await;
    drop(a);
    drop(b); // Simulate a lost acknowledgement, then retry the identical operation.
    let retry = store
        .publish_validation_input(query(case, &lease, first, usage), &check)
        .await
        .unwrap();
    assert_ack(&retry, first);
    usage = retry.usage();
    assert_eq!(snapshot(pool, case.id).await, committed);
    for p in case.writes.iter().skip(1) {
        prerequisites(pool, case, p).await;
        let ack = store
            .publish_validation_input(query(case, &lease, p, usage), &check)
            .await
            .unwrap();
        assert_ack(&ack, p);
        usage = ack.usage();
    }
    let full = snapshot(pool, case.id).await;
    assert_eq!(full[0][0]["checkpoint"], ready[0][0]["checkpoint"]);
    assert_eq!(full[0][0]["total_units"], ready[0][0]["total_units"]);
    assert_eq!(
        full[10].as_array().unwrap().len(),
        case.writes
            .iter()
            .filter(|p| matches!(p.kind(), ValidationInputWriteKind::Page { .. }))
            .count()
    );
    assert_eq!(
        full[11].as_array().unwrap().len(),
        lease.job.total_units - 1
    );
    damage(pool, case, &lease, &store, usage).await;
    let next = Uuid::new_v4();
    let mut tx = pool.begin().await.unwrap();
    sqlx::query("UPDATE m1_attempt SET ended_at=clock_timestamp(),outcome='released' WHERE job_id=$1 AND generation=1").bind(case.id).execute(&mut *tx).await.unwrap();
    sqlx::query("UPDATE m1_job SET generation=2,attempt_count=2,owner_token=$2,lease_until=clock_timestamp()+interval '1 hour' WHERE id=$1").bind(case.id).bind(next).execute(&mut *tx).await.unwrap();
    sqlx::query("INSERT INTO m1_attempt(job_id,generation,owner_token) VALUES($1,2,$2)")
        .bind(case.id)
        .bind(next)
        .execute(&mut *tx)
        .await
        .unwrap();
    tx.commit().await.unwrap();
    assert_eq!(
        store
            .publish_validation_input(query(case, &lease, first, usage), &check)
            .await
            .unwrap_err()
            .code(),
        "ownership_lost"
    );
    let current = M1Lease {
        job: store.m1_job(case.id).await.unwrap(),
        owner_token: next,
    };
    let ack = store
        .publish_validation_input(query(case, &current, first, usage), &check)
        .await
        .unwrap();
    assert_eq!(ack.generation(), 1);
    assert_eq!(ack.saved_at(), retry.saved_at());
    assert_eq!(ack.published_at(), retry.published_at());
    let resumed = snapshot(pool, case.id).await;
    assert_eq!(&full[2..], &resumed[2..]);
    sqlx::query("UPDATE m1_attempt SET ended_at=clock_timestamp(),outcome='released' WHERE job_id=$1 AND generation=2").bind(case.id).execute(pool).await.unwrap();
    let error = store
        .publish_validation_input(query(case, &current, first, usage), &check)
        .await
        .unwrap_err();
    assert!(
        matches!(error,AppError::Storage{ref code,..} if code=="23514"),
        "{error}"
    );
    store.cancel_m1(case.id).await.unwrap();
    assert_eq!(
        store
            .publish_validation_input(query(case, &current, first, usage), &check)
            .await
            .unwrap_err()
            .code(),
        "ownership_lost"
    );
    // Small actual sources prove the writer/complete-reader connection. The independent
    // 132-row case already verifies full cross-page recovery and the complete atomic writer.
    if case.writes.iter().all(
        |w| !matches!(w.kind(), ValidationInputWriteKind::CompleteScan { pages, .. } if *pages > 1),
    ) {
        let terminal = snapshot(pool, case.id).await;
        Box::pin(super::usage::read_after_writer(pool, case)).await;
        assert_eq!(snapshot(pool, case.id).await, terminal);
    }
    restore(pool, case.id, &before).await;
    if matches!(first.kind(), ValidationInputWriteKind::Page { .. }) {
        Box::pin(legacy_receipt(pool, case)).await;
        assert_eq!(snapshot(pool, case.id).await, before);
    }
    eprintln!(
        "atomic input writer: {} complete prepared page/scan bodies; fresh atomic save, final-insert/deferred rollback, original order, concurrent duplicate/lost acknowledgement, same-root damage, actual lock cancellation/deadline, takeover/closed-attempt/cancel verified; original fixture fully restored",
        case.writes.len()
    );
}

async fn legacy_receipt(pool: &PgPool, case: &Case<'_>) {
    let before = snapshot(pool, case.id).await;
    let first = &case.writes[0];
    let ValidationInputWriteKind::Page { unit_ordinal, .. } = first.kind() else {
        unreachable!()
    };
    let mut tx = case.setup(pool).await;
    case.prefix(&mut tx, *unit_ordinal).await;
    case.receipt(&mut tx, *unit_ordinal, first.content_hash())
        .await
        .unwrap();
    tx.commit().await.unwrap();
    let original = snapshot(pool, case.id).await;
    let store = PgStore::for_fixtures(pool.clone());
    let lease = M1Lease {
        job: store.m1_job(case.id).await.unwrap(),
        owner_token: case.owner,
    };
    let ack = store
        .publish_validation_input(query(case, &lease, first, previous(case)), &|| Ok(()))
        .await
        .unwrap();
    assert_ack(&ack, first);
    let adopted = snapshot(pool, case.id).await;
    assert_eq!(
        &original[2..9],
        &adopted[2..9],
        "legacy plan/receipt/body or first clock was overwritten"
    );
    assert_eq!(adopted[10].as_array().unwrap().len(), 1);
    restore(pool, case.id, &original).await;
    let owner = Uuid::new_v4();
    let mut tx = pool.begin().await.unwrap();
    sqlx::query("UPDATE m1_attempt SET ended_at=clock_timestamp(),outcome='released' WHERE job_id=$1 AND generation=1").bind(case.id).execute(&mut *tx).await.unwrap();
    sqlx::query("UPDATE m1_job SET generation=2,attempt_count=2,owner_token=$2,lease_until=clock_timestamp()+interval '1 hour' WHERE id=$1").bind(case.id).bind(owner).execute(&mut *tx).await.unwrap();
    sqlx::query("INSERT INTO m1_attempt(job_id,generation,owner_token) VALUES($1,2,$2)")
        .bind(case.id)
        .bind(owner)
        .execute(&mut *tx)
        .await
        .unwrap();
    tx.commit().await.unwrap();
    let current = M1Lease {
        job: store.m1_job(case.id).await.unwrap(),
        owner_token: owner,
    };
    let changed_owner = snapshot(pool, case.id).await;
    let error = store
        .publish_validation_input(query(case, &current, first, previous(case)), &|| Ok(()))
        .await
        .unwrap_err();
    assert_eq!(error.code(), "context_conflict");
    assert_eq!(
        snapshot(pool, case.id).await,
        changed_owner,
        "failed legacy adoption left an anchor or new receipt"
    );
    restore(pool, case.id, &before).await;
    eprintln!(
        "legacy receipt adoption: same actual owner binds the complete old body without changing any first clock/receipt; new owner cannot retroactively adopt a prior-generation structural receipt"
    );
}
async fn interruption(
    pool: &PgPool,
    case: &Case<'_>,
    lease: &M1Lease,
    p: &PreparedValidationInputWrite,
    usage: ValidationStatisticsUsage,
) {
    let one = sqlx::postgres::PgPoolOptions::new()
        .max_connections(1)
        .connect_with(
            pool.connect_options()
                .as_ref()
                .clone()
                .application_name("dx-input-atomic-write"),
        )
        .await
        .unwrap();
    let writer = PgStore::for_fixtures(one.clone());
    for timeout in [false, true] {
        let stopped = AtomicBool::new(false);
        let check = || {
            if stopped.load(Ordering::SeqCst) {
                Err(AppError::WorkTimeout)
            } else {
                Ok(())
            }
        };
        let mut tx = pool.begin().await.unwrap();
        sqlx::query("SELECT id FROM m1_job WHERE id=$1 FOR UPDATE")
            .bind(case.id)
            .fetch_one(&mut *tx)
            .await
            .unwrap();
        let mut q = query(case, lease, p, usage);
        if timeout {
            q.timeout_seconds = 1;
        }
        let pending = writer.publish_validation_input(q, &check);
        tokio::pin!(pending);
        let wait = async {
            tokio::time::timeout(Duration::from_secs(30),async {loop {let blocked:bool=sqlx::query_scalar("SELECT EXISTS(SELECT 1 FROM pg_stat_activity WHERE datname=current_database() AND application_name='dx-input-atomic-write' AND wait_event_type='Lock')").fetch_one(pool).await.unwrap();if blocked{break;}tokio::time::sleep(Duration::from_millis(10)).await;}}).await.unwrap();
        };
        tokio::select! {v=&mut pending=>panic!("writer returned before real lock: {v:?}"),_=wait=>{}}
        if !timeout {
            stopped.store(true, Ordering::SeqCst);
        }
        assert_eq!(pending.await.unwrap_err().code(), "work_timeout");
        tx.rollback().await.unwrap();
        tokio::time::timeout(
            Duration::from_secs(5),
            sqlx::query("SELECT 1").execute(&one),
        )
        .await
        .unwrap()
        .unwrap();
    }
    one.close().await;
}
async fn damage(
    pool: &PgPool,
    case: &Case<'_>,
    lease: &M1Lease,
    store: &PgStore,
    usage: ValidationStatisticsUsage,
) {
    let saved = snapshot(pool, case.id).await;
    let page = case
        .writes
        .iter()
        .find(|p| matches!(p.kind(), ValidationInputWriteKind::Page { .. }));
    let table = if page.is_some() {
        "validation_evaluation_page"
    } else {
        "validation_evaluation_scan"
    };
    let mut tx = pool.begin().await.unwrap();
    sqlx::query("SET LOCAL session_replication_role=replica")
        .execute(&mut *tx)
        .await
        .unwrap();
    sqlx::query(sqlx::AssertSqlSafe(format!("UPDATE {table} SET content=jsonb_set(content,'{{version}}',to_jsonb(repeat('x',length(content->>'version')))) WHERE job_id=$1 AND source_ordinal=0"))).bind(case.id).execute(&mut *tx).await.unwrap();
    tx.commit().await.unwrap();
    let scan = case
        .writes
        .iter()
        .find(|p| {
            p.source_index() == 0
                && matches!(p.kind(), ValidationInputWriteKind::CompleteScan { .. })
        })
        .unwrap();
    assert_eq!(
        store
            .publish_validation_input(query(case, lease, scan, usage), &|| Ok(()))
            .await
            .unwrap_err()
            .code(),
        "context_conflict"
    );
    if let Some(page) = page {
        assert_eq!(
            store
                .publish_validation_input(query(case, lease, page, usage), &|| Ok(()))
                .await
                .unwrap_err()
                .code(),
            "context_conflict"
        );
    }
    restore(pool, case.id, &saved).await;
    if let Some(page) = page {
        let mut tx = pool.begin().await.unwrap();
        sqlx::query("SET LOCAL session_replication_role=replica")
            .execute(&mut *tx)
            .await
            .unwrap();
        sqlx::query("UPDATE validation_evaluation_page SET comparison_job_id=$2 WHERE job_id=$1 AND source_ordinal=0")
            .bind(case.id).bind(Uuid::nil()).execute(&mut *tx).await.unwrap();
        tx.commit().await.unwrap();
        let damaged = snapshot(pool, case.id).await;
        assert_eq!(
            store
                .publish_validation_input(query(case, lease, page, usage), &|| Ok(()))
                .await
                .unwrap_err()
                .code(),
            "context_conflict",
            "a matching body must not conceal a different physical comparison source"
        );
        assert_eq!(snapshot(pool, case.id).await, damaged);
        restore(pool, case.id, &saved).await;
    }
}
