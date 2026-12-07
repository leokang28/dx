//! Real cumulative cost recovery shares the existing zero fixture and its actual preparation.
use super::Case;
use dx::{
    application::{
        error::AppError,
        m1_worker::M1JobRepository,
        validation_statistics_registration::{
            ValidationStatisticsQuery, ValidationStatisticsRepository, ValidationStatisticsUsage,
            ValidationStatisticsWriteRequest,
        },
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

#[path = "validation_published_inputs.rs"]
mod typed;
use dx::application::{
    validation_input_restoration::ValidationSavedInputReader,
    validation_published_inputs::ValidationPublishedInputRepository,
};

pub(super) async fn read_after_writer(pool: &PgPool, case: &Case<'_>) {
    use dx::application::validation_input_publication::ValidationInputWriteKind;
    let one = sqlx::postgres::PgPoolOptions::new()
        .max_connections(1)
        .connect_with(
            pool.connect_options()
                .as_ref()
                .clone()
                .options([("default_transaction_read_only", "on")]),
        )
        .await
        .unwrap();
    let store = PgStore::for_fixtures(one.clone());
    for input in case.writes {
        let ValidationInputWriteKind::CompleteScan { pages, .. } = input.kind() else {
            continue;
        };
        let mut query = typed::query(case.id, input.source_index(), case.encoding);
        query.statistics.reserved_bytes = case.writes.iter().map(|w| w.retained_bytes()).sum();
        let reader = store
            .published_validation_inputs(query, &|| Ok(()))
            .await
            .unwrap();
        Box::pin(typed::consume(&reader, case.encoding, *pages, true))
            .await
            .unwrap();
        reader.close().await.unwrap();
        Box::pin(typed::continue_sessions(
            &store,
            case.id,
            input.source_index(),
            case.encoding,
            *pages,
            case.writes.iter().map(|w| w.retained_bytes()).sum(),
        ))
        .await
        .unwrap();
    }
    one.close().await;
    eprintln!(
        "actual atomic writer output: every source fully recovered through the readonly typed reader after parent cancellation; original clocks, bodies, counts and receipts retained"
    );
}

fn query<'a>(case: &'a Case<'_>) -> ValidationStatisticsQuery<'a> {
    ValidationStatisticsQuery {
        protocol_id: case.id,
        expected: case.encoding,
        reserved_bytes: 0,
        previous_source_bytes: 0,
        previous_visits: case.encoding.reference_visits(),
        timeout_seconds: 300,
    }
}
async fn row(pool: &PgPool, id: Uuid) -> Value {
    sqlx::query_scalar("SELECT to_jsonb(s) FROM validation_evaluation_scan_publication s WHERE job_id=$1 AND source_ordinal=0")
        .bind(id).fetch_one(pool).await.unwrap()
}
async fn replace(pool: &PgPool, id: Uuid, value: &Value) {
    let mut tx = pool.begin().await.unwrap();
    sqlx::raw_sql("ALTER TABLE validation_evaluation_scan_publication DISABLE TRIGGER USER")
        .execute(&mut *tx)
        .await
        .unwrap();
    sqlx::query("UPDATE validation_evaluation_scan_publication s SET (content_hash,generation,owner_token,source_bytes,reference_visits,workspace_peak_bytes,recorded_at)=(SELECT v.content_hash,v.generation,v.owner_token,v.source_bytes,v.reference_visits,v.workspace_peak_bytes,v.recorded_at FROM jsonb_populate_record(NULL::validation_evaluation_scan_publication,$2) v) WHERE s.job_id=$1 AND s.source_ordinal=0")
        .bind(id).bind(value).execute(&mut *tx).await.unwrap();
    sqlx::raw_sql("ALTER TABLE validation_evaluation_scan_publication ENABLE TRIGGER USER")
        .execute(&mut *tx)
        .await
        .unwrap();
    tx.commit().await.unwrap();
}
async fn wait_lock(pool: &PgPool, application: &str) {
    tokio::time::timeout(Duration::from_secs(30),async {
        loop {
            let waiting:bool=sqlx::query_scalar("SELECT EXISTS(SELECT 1 FROM pg_stat_activity WHERE datname=current_database() AND application_name=$1 AND wait_event_type='Lock')")
                .bind(application).fetch_one(pool).await.unwrap();
            if waiting {break;} tokio::time::sleep(Duration::from_millis(10)).await;
        }
    }).await.unwrap();
}
pub(super) async fn verify(pool: &PgPool, case: &Case<'_>) {
    assert_eq!(case.writes.len(), 1);
    let scan = &case.writes[0];
    assert!(matches!(
        scan.kind(),
        dx::application::validation_input_publication::ValidationInputWriteKind::CompleteScan {
            pages: 0,
            ..
        }
    ));
    case.setup(pool).await.commit().await.unwrap();
    let typed_pool = sqlx::postgres::PgPoolOptions::new()
        .max_connections(1)
        .connect_with(
            pool.connect_options()
                .as_ref()
                .clone()
                .application_name("dx-typed-before-scan")
                .options([("default_transaction_read_only", "on")]),
        )
        .await
        .unwrap();
    let typed_store = PgStore::for_fixtures(typed_pool.clone());
    let legacy = typed_store
        .published_validation_inputs(typed::query(case.id, 0, case.encoding), &|| Ok(()))
        .await
        .unwrap();
    typed::consume(&legacy, case.encoding, 0, false)
        .await
        .unwrap();
    legacy.close().await.unwrap();
    let mut tx = pool.begin().await.unwrap();
    case.anchor(&mut tx, scan, 0).await.unwrap();
    let next:i32=sqlx::query_scalar("SELECT min(ordinal) FROM validation_statistics_unit WHERE job_id=$1 AND content#>>'{work,kind}'='source_raw_diagnostics'")
        .bind(case.id).fetch_one(&mut *tx).await.unwrap();
    case.prefix(&mut tx, next as usize).await;
    let (bytes,visits,peak):(i64,i64,i32)=sqlx::query_as("SELECT source_bytes,reference_visits,workspace_peak_bytes FROM validation_statistics_publication_usage($1)")
        .bind(case.id).fetch_one(&mut *tx).await.unwrap();
    tx.commit().await.unwrap();
    let name = "dx-publication-usage-read";
    let one = sqlx::postgres::PgPoolOptions::new()
        .max_connections(1)
        .connect_with(
            pool.connect_options()
                .as_ref()
                .clone()
                .application_name(name)
                .options([("default_transaction_read_only", "on")]),
        )
        .await
        .unwrap();
    let reader = PgStore::for_fixtures(one.clone());
    let mut blocker = pool.begin().await.unwrap();
    sqlx::raw_sql("LOCK TABLE comparison_input IN ACCESS EXCLUSIVE MODE")
        .execute(&mut *blocker)
        .await
        .unwrap();
    let pending = reader.validation_statistics_registration(query(case), &|| Ok(()));
    tokio::pin!(pending);
    let pending_typed = typed_store
        .published_validation_inputs(typed::query(case.id, 0, case.encoding), &|| Ok(()));
    tokio::pin!(pending_typed);
    let waiting = async {
        tokio::join!(
            wait_lock(pool, name),
            wait_lock(pool, "dx-typed-before-scan")
        );
    };
    tokio::select! {
        v=&mut pending=>panic!("read returned before the real source lock: {v:?}"),
        v=&mut pending_typed=>panic!("typed read returned before the real source lock: {:?}",v.err().map(|e|e.code().to_string())),
        _=waiting=>{}
    }
    let durable = ValidationStatisticsUsage {
        source_bytes: bytes as usize + 8 * 1024 * 1024,
        reference_visits: visits as usize + 65536,
        workspace_peak_bytes: peak as usize,
    };
    sqlx::query("INSERT INTO validation_evaluation_scan_publication(job_id,source_ordinal,content_hash,generation,owner_token,source_bytes,reference_visits,workspace_peak_bytes) VALUES($1,0,$2,1,$3,$4,$5,$6)")
        .bind(case.id).bind(scan.content_hash()).bind(case.owner).bind(durable.source_bytes as i64)
        .bind(durable.reference_visits as i64).bind(peak).execute(pool).await.unwrap();
    blocker.rollback().await.unwrap();
    let old = pending.await.unwrap();
    let before_scan = pending_typed.await.unwrap();
    let other_session = reader
        .published_validation_inputs(typed::query(case.id, 0, case.encoding), &|| Ok(()))
        .await
        .unwrap();
    typed::reject_other_session(&other_session, &before_scan, case.encoding);
    other_session.close().await.unwrap();
    typed::consume(&before_scan, case.encoding, 0, false)
        .await
        .unwrap();
    before_scan.close().await.unwrap();
    assert_eq!(
        old.durable_usage().source_bytes,
        bytes as usize,
        "late scan leaked into the original RR"
    );
    assert_eq!(old.receipts().len(), next as usize);
    let at = old.recorded_at();
    drop(old);
    let fresh = reader
        .validation_statistics_registration(query(case), &|| Ok(()))
        .await
        .unwrap();
    assert_eq!(fresh.durable_usage(), durable);
    assert_eq!(fresh.recorded_at(), at);
    assert_eq!(
        fresh.receipts().len(),
        next as usize,
        "scan invented a work receipt"
    );
    assert!(fresh.receipts().last().unwrap().usage().source_bytes < durable.source_bytes);
    let read_bytes = fresh.source_bytes_used();
    drop(fresh);
    let original = row(pool, case.id).await;
    for fault in ["root", "future_clock", "owner", "counter_reset"] {
        let mut damaged = original.clone();
        match fault {
            "root" => damaged["content_hash"] = "0".repeat(64).into(),
            "future_clock" => damaged["recorded_at"] = "2100-01-01T00:00:00Z".into(),
            "owner" => damaged["owner_token"] = Uuid::nil().to_string().into(),
            _ => damaged["source_bytes"] = (bytes - 1).into(),
        }
        replace(pool, case.id, &damaged).await;
        assert_eq!(
            reader
                .validation_statistics_registration(query(case), &|| Ok(()))
                .await
                .unwrap_err()
                .code(),
            "context_conflict",
            "{fault}"
        );
        replace(pool, case.id, &original).await;
        assert_eq!(row(pool, case.id).await, original);
    }
    let mut over = query(case);
    over.previous_source_bytes = ValidationRules::baseline().maximum_source_bytes - read_bytes + 1;
    assert_eq!(
        reader
            .validation_statistics_registration(over, &|| Ok(()))
            .await
            .unwrap_err()
            .code(),
        "capacity_exceeded"
    );
    let cancelled = AtomicBool::new(false);
    let check = || {
        if cancelled.load(Ordering::SeqCst) {
            Err(AppError::WorkTimeout)
        } else {
            Ok(())
        }
    };
    let mut blocker = pool.begin().await.unwrap();
    sqlx::raw_sql("LOCK TABLE validation_evaluation_scan_publication IN ACCESS EXCLUSIVE MODE")
        .execute(&mut *blocker)
        .await
        .unwrap();
    let pending = reader.validation_statistics_registration(query(case), &check);
    tokio::pin!(pending);
    tokio::select! {v=&mut pending=>panic!("read returned before the publication lock: {v:?}"),_=wait_lock(pool,name)=>{}}
    cancelled.store(true, Ordering::SeqCst);
    assert_eq!(pending.await.unwrap_err().code(), "work_timeout");
    blocker.rollback().await.unwrap();
    assert_eq!(
        reader
            .validation_statistics_registration(query(case), &|| Ok(()))
            .await
            .unwrap()
            .durable_usage(),
        durable,
        "one connection must be released after interruption"
    );

    // A new actual owner can resume; historical marker identity and original clocks remain.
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
    let store = PgStore::for_fixtures(pool.clone());
    let lease = M1Lease {
        job: store.m1_job(case.id).await.unwrap(),
        owner_token: owner,
    };
    let saved = store
        .save_validation_statistics_plan(
            ValidationStatisticsWriteRequest {
                lease: &lease,
                expected: case.encoding,
                previous_usage: ValidationStatisticsUsage {
                    source_bytes: 17,
                    reference_visits: case.encoding.reference_visits(),
                    workspace_peak_bytes: 65536,
                },
                reserved_bytes: 0,
                timeout_seconds: 300,
            },
            &|| Ok(()),
        )
        .await
        .unwrap();
    assert_eq!(saved.durable_usage(), durable);
    assert_eq!(saved.generation(), 1);
    assert_eq!(saved.recorded_at(), at);
    assert!(saved.source_bytes_used() >= durable.source_bytes);
    assert!(saved.reference_visits() >= durable.reference_visits);
    assert_eq!(row(pool, case.id).await, original);
    Box::pin(typed::zero_faults(pool, case.id, case.encoding)).await;
    typed_pool.close().await;
    one.close().await;
    eprintln!(
        "actual publication cost recovery: real late scan isolated, independent source/scan cost inherited, original rows/receipts/clocks retained; corruption, exact capacity, SQL cancellation and new-owner plan retry verified"
    );
}
