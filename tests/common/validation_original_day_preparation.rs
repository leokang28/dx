//! One original plan/input fixture supplies complete-body, budget and real SQL interruption checks.
use dx::{
    application::{
        error::{AppError, Result},
        validation_attribution::ValidationAttributionDay,
        validation_input_reads::{ValidationInputReader, ValidationInputUsage},
        validation_original_day_preparation::{
            ValidationOriginalDayPreparation, prepare_validation_original_day,
        },
        validation_statistics_encoding::ValidationStatisticsEncoding,
        validation_statistics_inputs::{
            ValidationStatisticsInputQuery, ValidationStatisticsInputReader,
            ValidationStatisticsInputRepository,
        },
        validation_statistics_registration::{
            ValidationStatisticsQuery, ValidationStatisticsUsage,
        },
        validation_work_plan::{ValidationStatisticsPlan, ValidationStatisticsWork},
    },
    domain::{error::DomainError, policy::content_hash, validation_rules::ValidationRules},
    infrastructure::facts::PgStore,
};
use serde_json::Value;
use sqlx::{PgPool, postgres::PgPoolOptions};
use std::{
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
    time::Duration,
};
use uuid::Uuid;

pub(super) async fn verify(
    pool: &PgPool,
    id: Uuid,
    encoding: Arc<ValidationStatisticsEncoding>,
    plan: Arc<ValidationStatisticsPlan>,
    reserved: usize,
) {
    let pool = pool.clone();
    // The new complete preparation gets its own poll stack, retaining the existing fixture.
    tokio::spawn(
        async move { Box::pin(verify_inner(&pool, id, &encoding, &plan, reserved)).await },
    )
    .await
    .unwrap();
}

struct Query<'a> {
    id: Uuid,
    encoding: &'a ValidationStatisticsEncoding,
    plan: &'a ValidationStatisticsPlan,
    reserved: usize,
    previous: ValidationStatisticsUsage,
}
impl Query<'_> {
    fn request(&self) -> ValidationOriginalDayPreparation<'_> {
        ValidationOriginalDayPreparation {
            protocol_id: self.id,
            source_index: 0,
            day_ordinal: 0,
            plan: self.plan,
            encoding: self.encoding,
            previous_usage: self.previous,
            reserved_bytes: self.reserved,
            timeout_seconds: 300,
        }
    }
    fn input(&self) -> ValidationStatisticsInputQuery<'_> {
        ValidationStatisticsInputQuery {
            statistics: ValidationStatisticsQuery {
                protocol_id: self.id,
                expected: self.encoding,
                reserved_bytes: self.reserved + self.plan.retained_bytes() + 65536,
                previous_source_bytes: self.previous.source_bytes,
                previous_visits: self.previous.reference_visits,
                timeout_seconds: 300,
            },
            source_index: 0,
        }
    }
}

async fn snapshot(pool: &PgPool, id: Uuid) -> Value {
    sqlx::query_scalar("SELECT jsonb_build_object('parent',(SELECT to_jsonb(j) FROM m1_job j WHERE id=$1),'plan',(SELECT to_jsonb(p) FROM validation_statistics_plan p WHERE job_id=$1),'sources',(SELECT jsonb_agg(to_jsonb(s) ORDER BY ordinal) FROM validation_statistics_source s WHERE job_id=$1),'units',(SELECT jsonb_agg(to_jsonb(u) ORDER BY ordinal) FROM validation_statistics_unit u WHERE job_id=$1),'receipts',(SELECT jsonb_agg(to_jsonb(r) ORDER BY ordinal) FROM validation_statistics_receipt r WHERE job_id=$1),'evaluation_sources',(SELECT count(*) FROM validation_evaluation_source WHERE job_id=$1))")
        .bind(id).fetch_one(pool).await.unwrap()
}

async fn verify_inner(
    pool: &PgPool,
    id: Uuid,
    encoding: &ValidationStatisticsEncoding,
    plan: &ValidationStatisticsPlan,
    reserved: usize,
) {
    let before = snapshot(pool, id).await;
    assert_eq!(
        before["evaluation_sources"], 0,
        "OriginalDay precedes all frozen evaluation inputs"
    );
    let one = PgPoolOptions::new()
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
    let mut query = Query {
        id,
        encoding,
        plan,
        reserved: reserved + 4 * serde_json::to_vec(&before).unwrap().len(),
        previous: ValidationStatisticsUsage {
            source_bytes: 17,
            reference_visits: encoding.reference_visits().max(plan.reference_visits()),
            workspace_peak_bytes: 65536,
        },
    };
    let (expected, read_delta, durable) = oracle(&store, &query).await;
    query.reserved += 4 * serde_json::to_vec(&expected).unwrap().len();
    let actual = Box::pin(prepare_validation_original_day(
        &store,
        query.request(),
        &|| Ok(()),
    ))
    .await
    .unwrap();
    let unit = plan
        .units()
        .iter()
        .find(|u| {
            matches!(
                u.work,
                ValidationStatisticsWork::OriginalDay {
                    source_index: 0,
                    day_ordinal: 0,
                    ..
                }
            )
        })
        .unwrap();
    let body: Value = serde_json::from_str(actual.content()).unwrap();
    assert_eq!(body["evidence"], expected);
    assert_eq!(body["identity"]["protocol_id"], id.to_string());
    assert_eq!(body["identity"]["source_index"], 0);
    assert_eq!(body["identity"]["protocol_hash"], plan.protocol_hash());
    assert_eq!(actual.protocol_id(), id);
    assert_eq!(actual.source_index(), 0);
    assert_eq!(actual.day_ordinal(), 0);
    assert_eq!(
        actual.candidates(),
        body["evidence"]["original_day"]["candidates"]
            .as_u64()
            .unwrap() as usize
    );
    assert_eq!(actual.unit_ordinal(), unit.ordinal);
    assert_eq!(actual.unit_hash(), unit.content_hash);
    assert_eq!(actual.statistics_hash(), encoding.content_hash());
    assert_eq!(actual.plan_hash(), plan.content_hash());
    assert_eq!(actual.attribution_hash(), expected["content_hash"]);
    assert_eq!(actual.content_hash(), content_hash(&body).unwrap());
    assert!(actual.retained_bytes() >= actual.content().len());
    assert_eq!(
        actual.usage().source_bytes,
        query.previous.source_bytes.max(durable.source_bytes) + read_delta.source_bytes,
        "raising the durable prefix must not absorb this invocation's physical reads"
    );
    assert!(
        actual.usage().reference_visits
            >= query
                .previous
                .reference_visits
                .max(durable.reference_visits)
                + read_delta.reference_visits
    );
    assert_eq!(
        actual.usage().workspace_peak_bytes,
        ValidationRules::baseline().maximum_frozen_bytes
    );
    let first_usage = actual.usage();
    query.previous = first_usage;
    query.reserved += actual.retained_bytes() + 4 * serde_json::to_vec(&body).unwrap().len();
    let again = Box::pin(prepare_validation_original_day(
        &store,
        query.request(),
        &|| Ok(()),
    ))
    .await
    .unwrap();
    assert_eq!(again.content(), actual.content());
    assert_eq!(again.content_hash(), actual.content_hash());
    assert_eq!(
        again.usage().source_bytes,
        first_usage.source_bytes + read_delta.source_bytes
    );
    assert!(again.usage().reference_visits > first_usage.reference_visits);
    drop(again);
    // The small empty fixture owns the physical failure matrix. The populated fixture
    // separately proves complete nonempty evidence and canonical replay, without
    // repeating the same timeout/lock matrix or rebuilding any upstream source.
    if actual.candidates() == 0 {
        for seconds in [0, 301] {
            let mut invalid = query.request();
            invalid.timeout_seconds = seconds;
            assert_eq!(
                prepare_validation_original_day(&store, invalid, &|| Ok(()))
                    .await
                    .unwrap_err()
                    .code(),
                "context_conflict"
            );
        }
        let mut invalid = query.request();
        invalid.reserved_bytes = ValidationRules::baseline().maximum_frozen_bytes;
        assert_eq!(
            prepare_validation_original_day(&store, invalid, &|| Ok(()))
                .await
                .unwrap_err()
                .code(),
            "capacity_exceeded"
        );
        Box::pin(interruptions(pool, &one, &store, &query)).await;
    }
    assert_eq!(
        snapshot(pool, id).await,
        before,
        "preparation changed a physical original or receipt"
    );
    assert_eq!(one.size(), 1);
    one.close().await;
    eprintln!(
        "actual original-day preparation: candidates={} unit={} complete day evidence before evaluation; durable floor plus physical reads, repeated canonical body and unchanged full plan/source/receipt rows verified; SQL cancel/timeout matrix applies to zero candidates",
        actual.candidates(),
        actual.unit_ordinal()
    );
}

async fn oracle(
    store: &PgStore,
    q: &Query<'_>,
) -> (Value, ValidationInputUsage, ValidationStatisticsUsage) {
    let reader = store
        .statistics_validation_inputs(q.input(), &|| Ok(()))
        .await
        .unwrap();
    let durable = reader.statistics().durable_usage();
    let raw = reader.input();
    let source = raw
        .inputs()
        .source(
            q.reserved
                + q.encoding.retained_bytes()
                + q.plan.retained_bytes()
                + reader.statistics().retained_bytes()
                + 65536,
            &|| raw.check(),
        )
        .unwrap();
    let pair = raw
        .attribution_day(0, source.retained_bytes() + 65536)
        .await
        .unwrap();
    let audit =
        ValidationAttributionDay::bind(&source, &pair.0, &pair.1, 0, &|| raw.check()).unwrap();
    let expected = serde_json::to_value(&audit).unwrap();
    drop(audit);
    drop(pair);
    drop(source);
    let used = reader.close().await.unwrap();
    (
        expected,
        ValidationInputUsage {
            source_bytes: used.source_bytes - q.previous.source_bytes,
            reference_visits: used.reference_visits - q.previous.reference_visits,
        },
        durable,
    )
}

async fn interruptions(pool: &PgPool, one: &PgPool, store: &PgStore, q: &Query<'_>) {
    for cancel in [true, false] {
        let backend: i32 = sqlx::query_scalar("SELECT pg_backend_pid()")
            .fetch_one(one)
            .await
            .unwrap();
        let mut lock = pool.begin().await.unwrap();
        sqlx::query("LOCK TABLE validation_statistics_plan IN ACCESS EXCLUSIVE MODE")
            .execute(&mut *lock)
            .await
            .unwrap();
        let stop = AtomicBool::new(false);
        let check = || -> Result<()> {
            if stop.load(Ordering::SeqCst) {
                Err(DomainError::new("cancelled", "synthetic_original_day", "cancelled").into())
            } else {
                Ok(())
            }
        };
        let mut request = q.request();
        request.timeout_seconds = if cancel { 300 } else { 2 };
        let future = Box::pin(prepare_validation_original_day(store, request, &check));
        tokio::pin!(future);
        let waiting = async {
            tokio::time::timeout(Duration::from_secs(1), async {
                loop {
                    let waiting: bool = sqlx::query_scalar("SELECT EXISTS(SELECT 1 FROM pg_stat_activity WHERE pid=$1 AND datname=current_database() AND wait_event_type='Lock')")
                        .bind(backend).fetch_one(pool).await.unwrap();
                    if waiting { break; }
                    tokio::time::sleep(Duration::from_millis(10)).await;
                }
            }).await.expect("new original-day entry did not reach the physical plan lock");
        };
        tokio::select! {
            result = &mut future => panic!("original-day read escaped the held lock: {result:?}"),
            () = waiting => {}
        }
        if cancel {
            stop.store(true, Ordering::SeqCst);
        }
        let failure: AppError = tokio::time::timeout(Duration::from_secs(3), future)
            .await
            .unwrap()
            .unwrap_err();
        lock.rollback().await.unwrap();
        assert_eq!(
            failure.code(),
            if cancel { "cancelled" } else { "work_timeout" }
        );
        assert_eq!(
            sqlx::query_scalar::<_, i32>("SELECT 1")
                .fetch_one(one)
                .await
                .unwrap(),
            1
        );
    }
}
