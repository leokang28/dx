//! Original terminal sources reuse the existing plan fixture, with no upstream rebuild per fault.
use dx::{
    application::{
        error::AppError,
        validation_failed_source::{ValidationFailedSourceQuery, ValidationFailedSourceRepository},
        validation_failed_source_preparation::{
            ValidationFailedSourcePreparation, prepare_validation_failed_source,
        },
        validation_statistics_encoding::ValidationStatisticsEncoding,
        validation_statistics_inputs::{
            ValidationStatisticsInputQuery, ValidationStatisticsInputRepository,
        },
        validation_statistics_registration::{
            ValidationStatisticsQuery, ValidationStatisticsUsage,
        },
        validation_work_plan::ValidationStatisticsPlan,
    },
    domain::{policy::content_hash, validation_rules::ValidationRules},
    infrastructure::facts::PgStore,
};
use serde_json::Value;
use sqlx::{PgPool, postgres::PgPoolOptions};
use std::{
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
    time::{Duration, Instant},
};
use uuid::Uuid;

use super::super::validation_dependency_inputs as dependencies;
#[path = "validation_threshold_failure_preparation.rs"]
mod threshold;

pub(super) async fn verify(
    pool: &PgPool,
    id: Uuid,
    encoding: Arc<ValidationStatisticsEncoding>,
    plan: Arc<ValidationStatisticsPlan>,
    original: Value,
    reserved: usize,
) {
    let pool = pool.clone();
    tokio::spawn(async move {
        Box::pin(verify_inner(
            &pool, id, &encoding, &plan, original, reserved,
        ))
        .await
    })
    .await
    .unwrap();
}
struct Case<'a> {
    id: Uuid,
    encoding: &'a ValidationStatisticsEncoding,
    plan: &'a ValidationStatisticsPlan,
    reserved: usize,
    usage: ValidationStatisticsUsage,
}
impl Case<'_> {
    fn query(&self) -> ValidationFailedSourcePreparation<'_> {
        ValidationFailedSourcePreparation {
            protocol_id: self.id,
            source_index: 0,
            encoding: self.encoding,
            plan: self.plan,
            previous_usage: self.usage,
            reserved_bytes: self.reserved,
            timeout_seconds: 300,
        }
    }
    fn read(&self) -> ValidationStatisticsQuery<'_> {
        ValidationStatisticsQuery {
            protocol_id: self.id,
            expected: self.encoding,
            reserved_bytes: self.reserved + self.plan.retained_bytes(),
            previous_source_bytes: self.usage.source_bytes,
            previous_visits: self.usage.reference_visits,
            timeout_seconds: 300,
        }
    }
}
async fn snapshot(pool: &PgPool, id: Uuid, source: Uuid) -> Value {
    sqlx::query_scalar("SELECT jsonb_build_object('parent',(SELECT to_jsonb(j) FROM m1_job j WHERE id=$1),'source',(SELECT to_jsonb(j) FROM m1_job j WHERE id=$2),'plan',(SELECT to_jsonb(p) FROM validation_statistics_plan p WHERE job_id=$1),'sources',(SELECT jsonb_agg(to_jsonb(s) ORDER BY ordinal) FROM validation_statistics_source s WHERE job_id=$1),'units',(SELECT jsonb_agg(to_jsonb(u) ORDER BY ordinal) FROM validation_statistics_unit u WHERE job_id=$1),'receipts',(SELECT jsonb_agg(to_jsonb(r) ORDER BY ordinal) FROM validation_statistics_receipt r WHERE job_id=$1),'evaluation_sources',(SELECT count(*) FROM validation_evaluation_source WHERE job_id=$1))")
        .bind(id).bind(source).fetch_one(pool).await.unwrap()
}
async fn verify_inner(
    pool: &PgPool,
    id: Uuid,
    encoding: &ValidationStatisticsEncoding,
    plan: &ValidationStatisticsPlan,
    original: Value,
    reserved: usize,
) {
    let started = Instant::now();
    let source: Uuid = serde_json::from_value(original["job"]["id"].clone()).unwrap();
    let before = snapshot(pool, id, source).await;
    let one = PgPoolOptions::new()
        .max_connections(1)
        .connect_with(
            pool.connect_options()
                .as_ref()
                .clone()
                .application_name("dx-failed-source-preparation")
                .options([("default_transaction_read_only", "on")]),
        )
        .await
        .unwrap();
    let store = PgStore::for_fixtures(one.clone());
    let mut case = Case {
        id,
        encoding,
        plan,
        reserved: reserved
            + 4 * (serde_json::to_vec(&before).unwrap().len()
                + serde_json::to_vec(&original).unwrap().len()),
        usage: ValidationStatisticsUsage {
            source_bytes: 17,
            reference_visits: encoding.reference_visits().max(plan.reference_visits()),
            workspace_peak_bytes: 65536,
        },
    };
    let result = Box::pin(prepare_validation_failed_source(
        &store,
        case.query(),
        &|| Ok(()),
    ))
    .await
    .unwrap();
    let body: Value = serde_json::from_str(result.content()).unwrap();
    assert_eq!(body["failure"], original);
    assert_eq!(body["failure"]["job"]["state"], before["source"]["state"]);
    assert!(body.get("registered_samples").is_none());
    assert!(body.get("pages").is_none());
    assert_eq!(result.protocol_id(), id);
    assert_eq!(result.source_index(), 0);
    assert_eq!(result.statistics_hash(), encoding.content_hash());
    assert_eq!(result.plan_hash(), plan.content_hash());
    assert_eq!(
        result.unit_hash(),
        plan.units()[result.unit_ordinal()].content_hash
    );
    assert_eq!(result.failure_hash(), original["content_hash"]);
    assert_eq!(content_hash(&body).unwrap(), result.content_hash());
    assert!(result.usage().source_bytes > case.usage.source_bytes);
    assert!(result.usage().reference_visits > case.usage.reference_visits);
    case.reserved += result.retained_bytes() + 4 * result.content().len();
    let mut repeated = case.query();
    repeated.previous_usage = result.usage();
    let again = Box::pin(prepare_validation_failed_source(&store, repeated, &|| {
        Ok(())
    }))
    .await
    .unwrap();
    assert_eq!(result.content(), again.content());
    assert_eq!(result.content_hash(), again.content_hash());
    assert!(again.usage().source_bytes > result.usage().source_bytes);
    assert!(again.usage().reference_visits > result.usage().reference_visits);
    drop(again);
    Box::pin(threshold::verify(&store, &case, &original, &result)).await;
    Box::pin(dependencies::verify(&store, case.read())).await;
    // The successful input port cannot reinterpret the retained failure as an empty original.
    let reject = Box::pin(store.statistics_validation_inputs(
        ValidationStatisticsInputQuery {
            statistics: case.read(),
            source_index: 0,
        },
        &|| Ok(()),
    ))
    .await;
    assert_eq!(reject.err().unwrap().code(), "context_conflict");
    if original["kind"] == "research" {
        let mut weak = case.query();
        weak.previous_usage.source_bytes = 0;
        let weaker = Box::pin(prepare_validation_failed_source(&store, weak, &|| Ok(())))
            .await
            .unwrap();
        assert_eq!(weaker.content(), result.content());
        assert_eq!(
            weaker.usage().source_bytes,
            result.usage().source_bytes,
            "durable prefix must not absorb this read"
        );
        drop(weaker);
        for fault in 0..5 {
            let mut q = case.query();
            match fault {
                0 => q.reserved_bytes = usize::MAX,
                1 => {
                    q.previous_usage.source_bytes = ValidationRules::baseline().maximum_source_bytes
                }
                2 => q.previous_usage.reference_visits = ValidationRules::baseline().maximum_visits,
                3 => q.source_index = 15,
                _ => q.timeout_seconds = 0,
            }
            let error = Box::pin(prepare_validation_failed_source(&store, q, &|| Ok(())))
                .await
                .unwrap_err();
            assert_eq!(
                error.code(),
                if fault < 3 {
                    "capacity_exceeded"
                } else {
                    "context_conflict"
                }
            );
        }
        Box::pin(concurrent_change(pool, &store, &case, source, &body)).await;
        for timeout in [false, true] {
            let stopped = AtomicBool::new(false);
            let check = || {
                if stopped.load(Ordering::Relaxed) {
                    Err(AppError::WorkTimeout)
                } else {
                    Ok(())
                }
            };
            let mut lock = pool.begin().await.unwrap();
            sqlx::query("LOCK TABLE validation_statistics_plan IN ACCESS EXCLUSIVE MODE")
                .execute(&mut *lock)
                .await
                .unwrap();
            let mut q = case.query();
            if timeout {
                q.timeout_seconds = 1;
            }
            let work = Box::pin(prepare_validation_failed_source(&store, q, &check));
            let observe = async {
                wait_lock(pool).await;
                if !timeout {
                    stopped.store(true, Ordering::Relaxed);
                }
            };
            let (result, ()) = tokio::join!(work, observe);
            assert_eq!(result.unwrap_err().code(), "work_timeout");
            lock.rollback().await.unwrap();
            sqlx::query("SELECT 1").execute(&one).await.unwrap();
        }
    }
    assert_eq!(snapshot(pool, id, source).await, before);
    assert_eq!(one.size(), 1);
    one.close().await;
    eprintln!(
        "actual failed-source preparation: kind={} state={} full original body/unit, no sample/page fabrication, canonical repeat and cumulative cost; original complete parent/source/plan/receipts unchanged; elapsed={:.3}s",
        original["kind"],
        original["job"]["state"],
        started.elapsed().as_secs_f64()
    );
}
async fn wait_lock(pool: &PgPool) {
    let deadline = Instant::now() + Duration::from_secs(8);
    loop {
        let waiting:bool=sqlx::query_scalar("SELECT EXISTS(SELECT 1 FROM pg_stat_activity WHERE datname=current_database() AND application_name='dx-failed-source-preparation' AND wait_event_type='Lock')").fetch_one(pool).await.unwrap();
        if waiting {
            return;
        }
        assert!(
            Instant::now() < deadline,
            "failed source did not reach real lock wait"
        );
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
}
async fn concurrent_change(
    pool: &PgPool,
    store: &PgStore,
    case: &Case<'_>,
    source: Uuid,
    original: &Value,
) {
    let mut lock = pool.begin().await.unwrap();
    sqlx::query("LOCK TABLE research_intent IN ACCESS EXCLUSIVE MODE")
        .execute(&mut *lock)
        .await
        .unwrap();
    let work = Box::pin(prepare_validation_failed_source(
        store,
        case.query(),
        &|| Ok(()),
    ));
    let change = async {
        wait_lock(pool).await;
        let mut tx = pool.begin().await.unwrap();
        sqlx::query("SET LOCAL session_replication_role=replica")
            .execute(&mut *tx)
            .await
            .unwrap();
        sqlx::query("UPDATE m1_job SET last_error='synthetic_late_failure' WHERE id=$1")
            .bind(source)
            .execute(&mut *tx)
            .await
            .unwrap();
        tx.commit().await.unwrap();
        lock.rollback().await.unwrap();
    };
    let (result, ()) = tokio::join!(work, change);
    let result = result.unwrap();
    assert_eq!(
        serde_json::from_str::<Value>(result.content()).unwrap(),
        *original,
        "late actual change mixed snapshots"
    );
    drop(result);
    assert_eq!(
        Box::pin(prepare_validation_failed_source(
            store,
            case.query(),
            &|| Ok(())
        ))
        .await
        .unwrap_err()
        .code(),
        "context_conflict"
    );
    let mut tx = pool.begin().await.unwrap();
    sqlx::query("SET LOCAL session_replication_role=replica")
        .execute(&mut *tx)
        .await
        .unwrap();
    sqlx::query("UPDATE m1_job SET last_error=$2 WHERE id=$1")
        .bind(source)
        .bind(original["failure"]["job"]["last_error"].as_str())
        .execute(&mut *tx)
        .await
        .unwrap();
    tx.commit().await.unwrap();
    eprintln!(
        "failed source RR: actual terminal error changed after snapshot while blocked; original full fact retained, later read rejects mismatched original root, source restored"
    );
}

pub(super) async fn reject_success(
    pool: &PgPool,
    id: Uuid,
    expected: Arc<ValidationStatisticsEncoding>,
    reserved: usize,
) {
    let pool = pool.clone();
    tokio::spawn(async move {
        let store = PgStore::for_fixtures(pool);
        let query = ValidationFailedSourceQuery {
            statistics: ValidationStatisticsQuery {
                protocol_id: id,
                expected: &expected,
                reserved_bytes: reserved,
                previous_source_bytes: 0,
                previous_visits: expected.reference_visits(),
                timeout_seconds: 300,
            },
            source_index: 0,
        };
        assert_eq!(
            Box::pin(store.validation_failed_source(query, &|| Ok(())))
                .await
                .unwrap_err()
                .code(),
            "context_conflict"
        );
    })
    .await
    .unwrap();
}
