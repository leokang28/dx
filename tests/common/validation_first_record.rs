//! One existing actual scan fixture exercises the new read boundary; no duplicate upstream.
use super::{FrozenEvidenceOnly, run_m1_worker};
use dx::{
    application::{
        error::{AppError, Result},
        research_runs::ResearchRepository,
        validation_first_record::{
            ValidationFirstRecord, ValidationFirstRecordQuery, ValidationFirstRecordRepository,
            ValidationFirstScan,
        },
        validation_history_children::ValidationHistoryChildren,
        validation_registration_scope::ValidationRegistrationScopes,
        validation_source_history::{
            ValidationSourceHistoryQuery, ValidationSourceHistoryRepository,
        },
        validation_sources::ValidationSourceSelection,
    },
    domain::validation_rules::ValidationRules,
    infrastructure::facts::PgStore,
};
use serde_json::Value;
use sqlx::PgPool;
use std::{
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
    time::Duration,
};
use uuid::Uuid;

fn query(id: Uuid) -> ValidationFirstRecordQuery {
    ValidationFirstRecordQuery {
        job_id: id,
        reserved_bytes: 0,
        previous_source_bytes: 0,
        previous_visits: 0,
        timeout_seconds: 300,
    }
}
async fn read(store: &PgStore, id: Uuid) -> Result<ValidationFirstRecord> {
    store.validation_first_record(query(id), &|| Ok(())).await
}
fn document(record: &ValidationFirstRecord) -> &Value {
    match record.scan() {
        ValidationFirstScan::Recorded { document, .. } => document.content(),
        _ => panic!("actual stored scan required"),
    }
}

pub(crate) fn assessment(record: &ValidationFirstRecord) -> Value {
    use dx::application::validation_first_assessment::assess_validation_first_record;
    use dx::domain::validation_holdout::{
        ValidationFirstUseRuleStatus as S, ValidationHoldoutReason as R,
    };
    let out =
        assess_validation_first_record(record, 0, record.reference_visits(), &|| Ok(())).unwrap();
    assert_eq!(
        out.rules().identity.protocol_id,
        record.scopes().protocol_id()
    );
    assert_eq!(out.rules().as_of, record.clocks().reserved_at());
    assert_eq!(out.first_evaluation_at(), record.clocks().reserved_at());
    assert_eq!(out.inventory_hash(), record.scopes().content_hash());
    assert_eq!(
        out.ledger_hash(),
        record.ledger().content()["content_hash"].as_str().unwrap()
    );
    assert_eq!(
        out.rules().history_records,
        record.ledger().content()["uses"].as_array().unwrap().len()
    );
    assert!(!out.rules().external_blindness_established);
    match record.scan() {
        ValidationFirstScan::LegacyMissingEvidence => {
            assert!(out.scan_hash().is_none());
            assert!(out.children().is_empty());
            assert!(out.rules().reasons.contains(&R::HoldoutExposureUnknown));
            assert!(
                !out.rules().reasons.iter().any(|r| matches!(
                    r,
                    R::PreviouslyUsed { .. } | R::CompetingReservation { .. }
                ))
            );
        }
        ValidationFirstScan::Recorded { document, .. } => {
            assert_eq!(out.scan_hash(), document.content()["content_hash"].as_str());
            let current: Vec<_> = document.content()["child_relations"]
                .as_array()
                .unwrap()
                .iter()
                .filter(|r| {
                    r["protocol_id"].as_str().unwrap() == record.scopes().protocol_id().to_string()
                })
                .collect();
            assert_eq!(
                serde_json::to_value(out.children()).unwrap(),
                serde_json::to_value(current).unwrap()
            );
        }
    }
    if record.scopes().all_test().observations().is_empty() {
        assert_eq!(out.rules().first_use, S::EmptyScope);
    } else {
        assert_ne!(out.rules().first_use, S::ConditionsMet);
    }
    let again = assess_validation_first_record(
        record,
        out.retained_bytes(),
        record.reference_visits() + 3,
        &|| Ok(()),
    )
    .unwrap();
    assert_eq!(again.reference_visits(), out.reference_visits() + 3);
    assert_eq!(
        serde_json::to_value(&again).unwrap(),
        serde_json::to_value(&out).unwrap()
    );
    assert_eq!(
        assess_validation_first_record(record, 0, record.reference_visits() - 1, &|| Ok(()))
            .unwrap_err()
            .code(),
        "context_conflict"
    );
    assert_eq!(
        assess_validation_first_record(
            record,
            ValidationRules::baseline().maximum_frozen_bytes,
            record.reference_visits(),
            &|| Ok(())
        )
        .unwrap_err()
        .code(),
        "capacity_exceeded"
    );
    assert!(matches!(
        assess_validation_first_record(record, 0, record.reference_visits(), &|| Err(
            AppError::WorkTimeout
        )),
        Err(AppError::WorkTimeout)
    ));
    serde_json::to_value(out).unwrap()
}

pub(crate) async fn prepare_prefix(store: &PgStore, children: &ValidationHistoryChildren) {
    let ValidationSourceSelection::RegisteredRun { research, .. } =
        children.declarations()[0].selection()
    else {
        panic!("registered source")
    };
    // The older document regression changes one queued job to terminal. Keep two legitimate
    // pending sources so a remaining source can publish a later receipt suffix here.
    for n in 0..2 {
        let mut request = research.as_ref().clone();
        request.intent_key = format!("synthetic-first-read-prefix-{n}");
        store.create_research_job(&request).await.unwrap();
    }
}
pub(crate) async fn exercise(pool: &PgPool, scopes: &ValidationRegistrationScopes) {
    let one = sqlx::postgres::PgPoolOptions::new()
        .max_connections(1)
        .acquire_timeout(Duration::from_secs(3))
        .connect_with(
            (*pool.connect_options())
                .clone()
                .options([("default_transaction_read_only", "on")]),
        )
        .await
        .unwrap();
    let store = PgStore::for_fixtures(one.clone());
    let id = scopes.protocol_id();
    println!("first-record phase: initial readonly single-connection restore");
    let original = read(&store, id).await.unwrap();
    let first_assessment = assessment(&original);
    let saved = document(&original).clone();
    assert_eq!(
        original.scopes().all_test().observations(),
        scopes.all_test().observations()
    );
    assert!(!scopes.all_test().observations().is_empty());
    assert_eq!(original.prior().len(), 2);
    assert_eq!(
        original.ledger().content()["uses"]
            .as_array()
            .unwrap()
            .len(),
        saved["records"].as_array().unwrap().len()
    );
    assert_eq!(
        sqlx::query_scalar::<_, String>("SHOW default_transaction_read_only")
            .fetch_one(&one)
            .await
            .unwrap(),
        "on"
    );
    println!("first-record phase: complete new scan restored; checking two legacy records");
    for prior in original.prior() {
        let old_id = prior.ledger().content()["identity"]["protocol_id"]
            .as_str()
            .unwrap()
            .parse()
            .unwrap();
        let old = read(&store, old_id).await.unwrap();
        assert!(matches!(
            old.scan(),
            ValidationFirstScan::LegacyMissingEvidence
        ));
        assert!(old.prior().is_empty());
        assessment(&old);
        assert_eq!(old.ledger().content(), prior.ledger().content());
        assert_eq!(old.clocks().reserved_at(), prior.first_evaluation_at());
    }
    assert_eq!(
        read(&store, Uuid::new_v4()).await.unwrap_err().code(),
        "not_found"
    );
    println!("first-record phase: exact cumulative budgets");
    let rules = ValidationRules::baseline();
    let mut exact = query(id);
    exact.previous_source_bytes = rules.maximum_source_bytes - original.source_bytes_used();
    exact.previous_visits = rules.maximum_visits - original.reference_visits();
    let exact = store
        .validation_first_record(exact, &|| Ok(()))
        .await
        .unwrap();
    assert_eq!(exact.source_bytes_used(), rules.maximum_source_bytes);
    assert_eq!(exact.reference_visits(), rules.maximum_visits);
    assert_eq!(document(&exact), &saved);
    drop(exact);
    for case in 0..3 {
        let mut q = query(id);
        match case {
            0 => q.reserved_bytes = rules.maximum_frozen_bytes,
            1 => {
                q.previous_source_bytes =
                    rules.maximum_source_bytes - original.source_bytes_used() + 1
            }
            _ => q.previous_visits = rules.maximum_visits - original.reference_visits() + 1,
        }
        assert_eq!(
            store
                .validation_first_record(q, &|| Ok(()))
                .await
                .unwrap_err()
                .code(),
            "capacity_exceeded",
            "case {case}"
        );
    }
    for timeout in [0, 301] {
        let mut q = query(id);
        q.timeout_seconds = timeout;
        assert_eq!(
            store
                .validation_first_record(q, &|| Ok(()))
                .await
                .unwrap_err()
                .code(),
            "context_conflict"
        );
    }
    assert!(matches!(
        store
            .validation_first_record(query(id), &|| Err(AppError::WorkTimeout))
            .await,
        Err(AppError::WorkTimeout)
    ));
    println!("first-record phase: budgets passed; concurrent snapshot and physical corruption");
    let history = store
        .validation_source_history(history_query(original.scopes()), &|| Ok(()))
        .await
        .unwrap();
    super::validation_history_catalog::assert_catalog(pool, &history).await;
    assert_eq!(
        history
            .prior_scans()
            .iter()
            .filter(|p| p.scan().is_some())
            .count(),
        1
    );
    assert_eq!(
        history
            .prior_scans()
            .iter()
            .filter(|p| p.scan().is_none())
            .count(),
        2
    );
    drop(history);
    snapshot_and_corruption(pool, &one, &store, id, &saved, original.scopes()).await;
    println!(
        "first-record phase: snapshot and corruption passed; blocked cancellation and timeout"
    );
    blocked(pool, &one, &store, id).await;
    println!(
        "first-record phase: blocked checks passed; real later registration and worker publication"
    );
    later_publications(pool, &store, &original).await;
    let later = read(&store, id).await.unwrap();
    assert_eq!(assessment(&later), first_assessment);
    assert_eq!(document(&later), &saved);
    assert_eq!(later.ledger().content(), original.ledger().content());
    assert_eq!(
        later.clocks().reserved_at(),
        original.clocks().reserved_at()
    );
    for (a, b) in later.prior().iter().zip(original.prior()) {
        assert_eq!(a.ledger().content(), b.ledger().content());
        assert_eq!(a.first_evaluation_at(), b.first_evaluation_at());
    }
    assert_eq!(
        sqlx::query_scalar::<_, Value>(
            "SELECT content FROM validation_holdout_scan WHERE job_id=$1"
        )
        .bind(id)
        .fetch_one(pool)
        .await
        .unwrap(),
        saved
    );
    println!(
        "single original first record: {} complete records/{} prior bodies; legacy, exact budgets, actual RR overlap, readonly one connection, corrupt body/physical identity, blocked cancellation/timeout and later real registration/publication preserved original cutoff",
        saved["records"].as_array().unwrap().len(),
        later.prior().len()
    );
    one.close().await;
}

async fn wait_lock(pool: &PgPool, pid: i32) {
    tokio::time::timeout(Duration::from_secs(10),async {
        loop {let waiting:bool=sqlx::query_scalar("SELECT EXISTS(SELECT 1 FROM pg_stat_activity WHERE pid=$1 AND datname=current_database() AND wait_event_type='Lock')").bind(pid).fetch_one(pool).await.unwrap();if waiting {break;}tokio::time::sleep(Duration::from_millis(10)).await;}
    }).await.expect("reader must reach real PostgreSQL lock wait");
}
async fn write_body(pool: &PgPool, id: Uuid, body: &Value) {
    let mut tx = pool.begin().await.unwrap();
    sqlx::query("SET LOCAL session_replication_role='replica'")
        .execute(&mut *tx)
        .await
        .unwrap();
    assert_eq!(
        sqlx::query("UPDATE validation_holdout_scan SET content=$2 WHERE job_id=$1")
            .bind(id)
            .bind(body)
            .execute(&mut *tx)
            .await
            .unwrap()
            .rows_affected(),
        1
    );
    tx.commit().await.unwrap();
}
async fn snapshot_and_corruption(
    pool: &PgPool,
    one: &PgPool,
    store: &PgStore,
    id: Uuid,
    saved: &Value,
    scopes: &ValidationRegistrationScopes,
) {
    let pid = sqlx::query_scalar("SELECT pg_backend_pid()")
        .fetch_one(one)
        .await
        .unwrap();
    let mut lock = pool.begin().await.unwrap();
    sqlx::query("LOCK TABLE validation_observation_inventory IN ACCESS EXCLUSIVE MODE")
        .execute(&mut *lock)
        .await
        .unwrap();
    let reader = store.clone();
    let concurrent = tokio::spawn(async move { read(&reader, id).await });
    // Header/snapshot fixed before the scope query blocks. Change the later-read scan text
    // in another committed transaction: old snapshot succeeds, next read rejects same root.
    wait_lock(pool, pid).await;
    let mut wrong = saved.clone();
    wrong["records"][0]["certainty"] = serde_json::json!("corrupt");
    write_body(pool, id, &wrong).await;
    lock.commit().await.unwrap();
    assert_eq!(document(&concurrent.await.unwrap().unwrap()), saved);
    assert_eq!(
        read(store, id).await.unwrap_err().code(),
        "context_conflict"
    );
    assert_eq!(
        store
            .validation_source_history(history_query(scopes), &|| Ok(()))
            .await
            .unwrap_err()
            .code(),
        "context_conflict"
    );
    write_body(pool, id, saved).await;

    // Missing proof row despite a declared hash is corruption, never legacy/unknown.
    let mut tx = pool.begin().await.unwrap();
    sqlx::query("SET LOCAL session_replication_role='replica'")
        .execute(&mut *tx)
        .await
        .unwrap();
    let row:Value=sqlx::query_scalar("DELETE FROM validation_holdout_scan WHERE job_id=$1 RETURNING to_jsonb(validation_holdout_scan)").bind(id).fetch_one(&mut *tx).await.unwrap();
    tx.commit().await.unwrap();
    assert_eq!(
        read(store, id).await.unwrap_err().code(),
        "context_conflict"
    );
    assert_eq!(
        store
            .validation_source_history(history_query(scopes), &|| Ok(()))
            .await
            .unwrap_err()
            .code(),
        "context_conflict"
    );
    let mut tx = pool.begin().await.unwrap();
    sqlx::query("SET LOCAL session_replication_role='replica'")
        .execute(&mut *tx)
        .await
        .unwrap();
    sqlx::query("INSERT INTO validation_holdout_scan SELECT * FROM jsonb_populate_record(NULL::validation_holdout_scan,$1)").bind(row).execute(&mut *tx).await.unwrap();
    tx.commit().await.unwrap();

    // Original job metadata is not merely trusted through the catalog hash.
    let old_id:Uuid=sqlx::query_scalar("SELECT evidence_job_id FROM validation_exposure_source WHERE job_id=$1 ORDER BY ordinal LIMIT 1").bind(id).fetch_one(pool).await.unwrap();
    let hash: String = sqlx::query_scalar("SELECT request_hash FROM m1_job WHERE id=$1")
        .bind(old_id)
        .fetch_one(pool)
        .await
        .unwrap();
    for changed in ["f".repeat(64), hash] {
        let mut tx = pool.begin().await.unwrap();
        sqlx::query("SET LOCAL session_replication_role='replica'")
            .execute(&mut *tx)
            .await
            .unwrap();
        sqlx::query("UPDATE m1_job SET request_hash=$2 WHERE id=$1")
            .bind(old_id)
            .bind(&changed)
            .execute(&mut *tx)
            .await
            .unwrap();
        tx.commit().await.unwrap();
        if changed == "f".repeat(64) {
            assert_eq!(
                read(store, id).await.unwrap_err().code(),
                "context_conflict"
            );
        }
    }
    // Same catalog root and m1_job metadata, but changed original child request body.
    let child: Uuid = saved["child_relations"]
        .as_array()
        .unwrap()
        .iter()
        .find(|v| v["kind"] == "research_experiment" && v["job_id"].is_string())
        .unwrap()["job_id"]
        .as_str()
        .unwrap()
        .parse()
        .unwrap();
    let payload: Value = sqlx::query_scalar("SELECT payload FROM research_intent WHERE job_id=$1")
        .bind(child)
        .fetch_one(pool)
        .await
        .unwrap();
    let mut wrong = payload.clone();
    wrong["intent_key"] = serde_json::json!("synthetic-corrupt-child-payload");
    for (body, reject) in [(wrong, true), (payload, false)] {
        let mut tx = pool.begin().await.unwrap();
        sqlx::query("SET LOCAL session_replication_role='replica'")
            .execute(&mut *tx)
            .await
            .unwrap();
        sqlx::query("UPDATE research_intent SET payload=$2 WHERE job_id=$1")
            .bind(child)
            .bind(body)
            .execute(&mut *tx)
            .await
            .unwrap();
        tx.commit().await.unwrap();
        if reject {
            assert_eq!(
                read(store, id).await.unwrap_err().code(),
                "context_conflict"
            );
        }
    }
    assert_eq!(document(&read(store, id).await.unwrap()), saved);
}
fn history_query(scopes: &ValidationRegistrationScopes) -> ValidationSourceHistoryQuery<'_> {
    ValidationSourceHistoryQuery {
        scopes,
        reserved_bytes: 0,
        previous_source_bytes: scopes.source_bytes_used(),
        previous_visits: scopes.reference_visits(),
        timeout_seconds: 300,
    }
}
async fn blocked(pool: &PgPool, one: &PgPool, store: &PgStore, id: Uuid) {
    let pid = sqlx::query_scalar("SELECT pg_backend_pid()")
        .fetch_one(one)
        .await
        .unwrap();
    let mut lock = pool.begin().await.unwrap();
    sqlx::query("LOCK TABLE validation_preparation IN ACCESS EXCLUSIVE MODE")
        .execute(&mut *lock)
        .await
        .unwrap();
    let stop = Arc::new(AtomicBool::new(false));
    let flag = stop.clone();
    let reader = store.clone();
    let child = tokio::spawn(async move {
        reader
            .validation_first_record(query(id), &|| {
                if flag.load(Ordering::SeqCst) {
                    Err(dx::domain::error::DomainError::new(
                        "cancelled",
                        "synthetic_first_read",
                        "cancelled",
                    )
                    .into())
                } else {
                    Ok(())
                }
            })
            .await
    });
    wait_lock(pool, pid).await;
    stop.store(true, Ordering::SeqCst);
    assert_eq!(
        tokio::time::timeout(Duration::from_secs(2), child)
            .await
            .unwrap()
            .unwrap()
            .unwrap_err()
            .code(),
        "cancelled"
    );
    lock.rollback().await.unwrap();
    // Let the cancelled query/rollback drain, then prove timeout on a new SQL lock wait.
    let pid = sqlx::query_scalar("SELECT pg_backend_pid()")
        .fetch_one(one)
        .await
        .unwrap();
    let mut lock = pool.begin().await.unwrap();
    sqlx::query("LOCK TABLE validation_preparation IN ACCESS EXCLUSIVE MODE")
        .execute(&mut *lock)
        .await
        .unwrap();
    let mut q = query(id);
    q.timeout_seconds = 1;
    let reader = store.clone();
    let timed = tokio::spawn(async move { reader.validation_first_record(q, &|| Ok(())).await });
    wait_lock(pool, pid).await;
    assert!(matches!(timed.await.unwrap(), Err(AppError::WorkTimeout)));
    lock.rollback().await.unwrap();
}
async fn later_publications(pool: &PgPool, reader: &PgStore, original: &ValidationFirstRecord) {
    let store = PgStore::for_fixtures(pool.clone());
    let ValidationSourceSelection::RegisteredRun { research, .. } =
        original.children().declarations()[0].selection()
    else {
        panic!("registered source")
    };
    let before = document(original)["child_relations"]
        .as_array()
        .unwrap()
        .iter()
        .find(|v| {
            v["protocol_id"] == original.scopes().protocol_id().to_string()
                && v["kind"] == "research_experiment"
                && v["source_index"] == 0
        })
        .unwrap();
    assert!(before["job_id"].is_null());
    let created = store.create_research_job(research).await.unwrap();
    assert!(
        !original.ledger().content()["sources"]
            .as_array()
            .unwrap()
            .iter()
            .any(|v| v["job_id"] == created.id.to_string())
    );
    let pending:Uuid=sqlx::query_scalar("SELECT j.id FROM validation_exposure_source s JOIN m1_job j ON j.id=s.evidence_job_id WHERE s.job_id=$1 AND j.intent_key LIKE 'synthetic-first-read-prefix-%' AND j.state='queued' ORDER BY j.id LIMIT 1").bind(original.scopes().protocol_id()).fetch_one(pool).await.unwrap();
    let source = original.ledger().content()["sources"]
        .as_array()
        .unwrap()
        .iter()
        .find(|s| s["job_id"] == pending.to_string())
        .unwrap();
    assert!(source["publications"].as_array().unwrap().is_empty());
    let (_sender, stop) = tokio::sync::watch::channel(false);
    println!("first-record phase: new child registered; publishing original source suffix");
    run_m1_worker(&store, &FrozenEvidenceOnly, stop, true, Some(pending))
        .await
        .unwrap();
    assert!(
        sqlx::query_scalar::<_, i64>("SELECT count(*) FROM m1_committed_unit WHERE job_id=$1")
            .bind(pending)
            .fetch_one(pool)
            .await
            .unwrap()
            > 0
    );
    let current = read(reader, original.scopes().protocol_id()).await.unwrap();
    assert_eq!(document(&current), document(original));
    assert_eq!(current.ledger().content(), original.ledger().content());
}
