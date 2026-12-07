//! Actual one-unit writer checks reuse one existing complete Calibration preparation.
use super::{Case, writes};
use dx::{
    application::{
        error::AppError,
        m1_worker::M1JobRepository,
        validation_calibration_preparation::{
            PreparedValidationCalibration, ValidationCalibrationPreparation,
            prepare_validation_calibration,
        },
        validation_calibration_writes::{
            ValidationCalibrationCommit, ValidationCalibrationWriteRepository,
            ValidationCalibrationWriteRequest,
        },
        validation_statistics_registration::ValidationStatisticsUsage,
        validation_work_plan::ValidationStatisticsPlan,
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

#[path = "validation_calibration_restoration.rs"]
mod restoration;
#[path = "validation_source_calibrations.rs"]
mod source_calibrations;
pub(super) use source_calibrations::verify as verify_source_calibrations;

fn request<'a>(
    case: &'a Case<'_>,
    lease: &'a M1Lease,
    p: &'a PreparedValidationCalibration,
    usage: ValidationStatisticsUsage,
    extra: usize,
) -> ValidationCalibrationWriteRequest<'a> {
    ValidationCalibrationWriteRequest {
        lease,
        expected: case.encoding,
        prepared: p,
        previous_usage: usage,
        reserved_bytes: extra
            + case
                .writes
                .iter()
                .map(|w| w.retained_bytes())
                .sum::<usize>(),
        timeout_seconds: 300,
    }
}
fn ack(a: &ValidationCalibrationCommit, p: &PreparedValidationCalibration) {
    assert_eq!(a.protocol_id(), p.protocol_id());
    assert_eq!(a.source_index(), p.source_index());
    assert_eq!(a.component(), p.component());
    assert_eq!(a.unit_ordinal(), p.unit_ordinal());
    assert_eq!(a.content_hash(), p.content_hash());
    assert!(a.generation() > 0 && a.saved_at() <= a.committed_at());
    assert!(
        a.usage().source_bytes >= p.usage().source_bytes
            && a.usage().reference_visits >= p.usage().reference_visits
    );
}
async fn models(pool: &PgPool, id: Uuid) -> Value {
    sqlx::query_scalar("SELECT coalesce(jsonb_agg(to_jsonb(m) ORDER BY m.ordinal),'[]'::jsonb) FROM comparison_model m WHERE job_id=(SELECT comparison_job_id FROM validation_evaluation_source WHERE job_id=$1 AND source_ordinal=0)")
        .bind(id).fetch_one(pool).await.unwrap()
}

/// One actual commit is sufficient to exercise the reader against retained sources.
pub(super) async fn verify_restoration(
    pool: &PgPool,
    case: &Case<'_>,
    p: &PreparedValidationCalibration,
    plan: &ValidationStatisticsPlan,
    reserved: usize,
) {
    // The caller owns the original queued-parent rollback snapshot. The reader
    // below owns the complete committed snapshot; do not retain a third, unused
    // intermediate copy of all evaluation pages while restoring the source.
    let mut tx = pool.begin().await.unwrap();
    case.prefix(&mut tx, p.unit_ordinal()).await;
    tx.commit().await.unwrap();
    let store = PgStore::for_fixtures(pool.clone());
    let lease = M1Lease {
        job: store.m1_job(case.id).await.unwrap(),
        owner_token: case.owner,
    };
    let committed = store
        .publish_validation_calibration(
            request(case, &lease, p, p.usage(), reserved + plan.retained_bytes()),
            &|| Ok(()),
        )
        .await
        .unwrap();
    ack(&committed, p);
    drop(lease);
    Box::pin(restoration::verify(
        pool, case, plan, p, &committed, reserved,
    ))
    .await;
}

pub(super) async fn verify(
    pool: &PgPool,
    case: &Case<'_>,
    p: &PreparedValidationCalibration,
    plan: &ValidationStatisticsPlan,
) {
    let extra = plan.retained_bytes();
    let before = writes::snapshot(pool, case.id).await;
    let original_models = models(pool, case.id).await;
    let mut tx = pool.begin().await.unwrap();
    case.prefix(&mut tx, p.unit_ordinal()).await;
    tx.commit().await.unwrap();
    let ready = writes::snapshot(pool, case.id).await;
    let store = PgStore::for_fixtures(pool.clone());
    let lease = M1Lease {
        job: store.m1_job(case.id).await.unwrap(),
        owner_token: case.owner,
    };
    let usage = p.usage();
    if p.pages().is_empty() {
        // Failure/cancellation and budget matrices need one real writer, not one upstream per case.
        for deferred in [false, true] {
            sqlx::query("CREATE FUNCTION synthetic_reject_calibration_write() RETURNS trigger LANGUAGE plpgsql AS $$ BEGIN RAISE EXCEPTION 'synthetic calibration receipt failure' USING ERRCODE='23514'; END; $$").execute(pool).await.unwrap();
            let trigger = if deferred {
                "CREATE CONSTRAINT TRIGGER synthetic_reject_calibration_write AFTER INSERT ON validation_statistics_receipt DEFERRABLE INITIALLY DEFERRED FOR EACH ROW EXECUTE FUNCTION synthetic_reject_calibration_write()"
            } else {
                "CREATE TRIGGER synthetic_reject_calibration_write BEFORE INSERT ON validation_statistics_receipt FOR EACH ROW EXECUTE FUNCTION synthetic_reject_calibration_write()"
            };
            sqlx::query(sqlx::AssertSqlSafe(trigger))
                .execute(pool)
                .await
                .unwrap();
            let e = store
                .publish_validation_calibration(request(case, &lease, p, usage, extra), &|| Ok(()))
                .await
                .unwrap_err();
            assert!(
                matches!(e,AppError::Storage{ref code,..} if code=="23514"),
                "{e}"
            );
            assert_eq!(
                writes::snapshot(pool, case.id).await,
                ready,
                "failed final receipt left calibration facts"
            );
            sqlx::query(
                "DROP TRIGGER synthetic_reject_calibration_write ON validation_statistics_receipt",
            )
            .execute(pool)
            .await
            .unwrap();
            sqlx::query("DROP FUNCTION synthetic_reject_calibration_write()")
                .execute(pool)
                .await
                .unwrap();
        }
        for fault in 0..4 {
            let mut q = request(case, &lease, p, usage, extra);
            let limits = ValidationRules::baseline();
            match fault {
                0 => q.reserved_bytes = limits.maximum_frozen_bytes,
                1 => q.previous_usage.source_bytes = limits.maximum_source_bytes,
                2 => q.previous_usage.reference_visits = limits.maximum_visits,
                _ => q.timeout_seconds = 0,
            };
            assert_eq!(
                store
                    .publish_validation_calibration(q, &|| Ok(()))
                    .await
                    .unwrap_err()
                    .code(),
                if fault == 3 {
                    "context_conflict"
                } else {
                    "capacity_exceeded"
                }
            );
            assert_eq!(writes::snapshot(pool, case.id).await, ready);
        }
        let mut wrong = lease.clone();
        wrong.job.id = Uuid::nil();
        assert_eq!(
            store
                .publish_validation_calibration(request(case, &wrong, p, usage, extra), &|| Ok(()))
                .await
                .unwrap_err()
                .code(),
            "context_conflict"
        );
        wrong = lease.clone();
        wrong.owner_token = Uuid::new_v4();
        assert_eq!(
            store
                .publish_validation_calibration(request(case, &wrong, p, usage, extra), &|| Ok(()))
                .await
                .unwrap_err()
                .code(),
            "ownership_lost"
        );
        Box::pin(interruption(pool, case, &lease, p, usage, extra)).await;
        assert_eq!(writes::snapshot(pool, case.id).await, ready);
    }
    let check = || Ok(());
    let (a, b) = tokio::join!(
        Box::pin(
            store.publish_validation_calibration(request(case, &lease, p, usage, extra), &check)
        ),
        Box::pin(
            store.publish_validation_calibration(request(case, &lease, p, usage, extra), &check)
        )
    );
    let a = a.unwrap();
    let b = b.unwrap();
    ack(&a, p);
    ack(&b, p);
    assert_eq!(a.saved_at(), b.saved_at());
    assert_eq!(a.committed_at(), b.committed_at());
    assert_eq!(a.generation(), 1);
    let saved_at = a.saved_at();
    let committed_at = a.committed_at();
    let current_usage = ValidationStatisticsUsage {
        source_bytes: a.usage().source_bytes.max(b.usage().source_bytes),
        reference_visits: a.usage().reference_visits.max(b.usage().reference_visits),
        workspace_peak_bytes: a
            .usage()
            .workspace_peak_bytes
            .max(b.usage().workspace_peak_bytes),
    };
    let committed = writes::snapshot(pool, case.id).await;
    let body: Value = sqlx::query_scalar(
        "SELECT content FROM validation_calibration WHERE job_id=$1 AND unit_ordinal=$2",
    )
    .bind(case.id)
    .bind(p.unit_ordinal() as i32)
    .fetch_one(pool)
    .await
    .unwrap();
    assert_eq!(body, serde_json::to_value(p).unwrap());
    let pages: i64 = sqlx::query_scalar(
        "SELECT count(*) FROM validation_calibration_page WHERE job_id=$1 AND source_ordinal=0",
    )
    .bind(case.id)
    .fetch_one(pool)
    .await
    .unwrap();
    assert_eq!(pages, p.pages().len() as i64);
    assert_eq!(
        committed[0], ready[0],
        "a Calibration receipt must not complete the parent statistics stage"
    );
    // Nonempty reader proofs run after this writer matrix has released its
    // large rollback/concurrency snapshots, using the same prepared result.
    if p.pages().is_empty() {
        Box::pin(restoration::verify(
            pool,
            case,
            plan,
            p,
            &a,
            4 * (serde_json::to_vec(&before).unwrap().len()
                + serde_json::to_vec(&ready).unwrap().len()
                + serde_json::to_vec(&committed).unwrap().len()
                + serde_json::to_vec(&original_models).unwrap().len()
                + serde_json::to_vec(&body).unwrap().len()),
        ))
        .await;
    }
    drop(a);
    drop(b); // Lost response: discard both acknowledgements, then repeat the original input.
    let retry = store
        .publish_validation_calibration(request(case, &lease, p, current_usage, extra), &check)
        .await
        .unwrap();
    ack(&retry, p);
    assert_eq!(
        (retry.saved_at(), retry.committed_at()),
        (saved_at, committed_at)
    );
    assert!(
        retry.usage().source_bytes > current_usage.source_bytes
            && retry.usage().reference_visits > current_usage.reference_visits
    );
    assert_eq!(writes::snapshot(pool, case.id).await, committed);
    Box::pin(damage(pool, case, &lease, p, retry.usage(), extra)).await;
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
            .publish_validation_calibration(request(case, &lease, p, retry.usage(), extra), &check)
            .await
            .unwrap_err()
            .code(),
        "ownership_lost"
    );
    let current = M1Lease {
        job: store.m1_job(case.id).await.unwrap(),
        owner_token: next,
    };
    let resumed = store
        .publish_validation_calibration(request(case, &current, p, retry.usage(), extra), &check)
        .await
        .unwrap();
    assert_eq!(resumed.generation(), 1);
    assert_eq!(
        (resumed.saved_at(), resumed.committed_at()),
        (saved_at, committed_at)
    );
    assert_eq!(&writes::snapshot(pool, case.id).await[2..], &committed[2..]);
    if p.pages().is_empty() {
        // One cheap actual second component proves ordered progress and anchor reuse under
        // a new owner. Numeric fitting remains covered by the original rule unit tests.
        let second = Box::pin(prepare_validation_calibration(
            &store,
            ValidationCalibrationPreparation {
                protocol_id: case.id,
                source_index: p.source_index(),
                component: dx::domain::validation_scope::ValidationComponent::B0Random,
                plan,
                encoding: case.encoding,
                previous_usage: resumed.usage(),
                reserved_bytes: p.retained_bytes()
                    + case
                        .writes
                        .iter()
                        .map(|w| w.retained_bytes())
                        .sum::<usize>(),
                timeout_seconds: 300,
            },
            &check,
        ))
        .await
        .unwrap();
        assert_eq!(second.unit_ordinal(), p.unit_ordinal() + 2);
        let awaiting_diagnostics = writes::snapshot(pool, case.id).await;
        assert_eq!(
            store
                .publish_validation_calibration(
                    request(
                        case,
                        &current,
                        &second,
                        second.usage(),
                        extra + p.retained_bytes()
                    ),
                    &check
                )
                .await
                .unwrap_err()
                .code(),
            "context_conflict"
        );
        assert_eq!(writes::snapshot(pool, case.id).await, awaiting_diagnostics);
        // Preserve the original intervening diagnostic unit. As in Case::prefix, this is
        // structural predecessor setup, not evidence that later metric computation ran.
        let diagnostic = &plan.units()[second.unit_ordinal() - 1];
        assert!(
            matches!(diagnostic.work, dx::application::validation_work_plan::ValidationStatisticsWork::SourceRawDiagnostics {source_index,component}
            if source_index==p.source_index() && component==dx::domain::validation_scope::ValidationComponent::B0Random)
        );
        sqlx::query("INSERT INTO validation_statistics_receipt(job_id,ordinal,unit_hash,result_hash,generation,owner_token,source_bytes,reference_visits,workspace_peak_bytes) SELECT $1,$2,$3,$3,2,$4,greatest(source_bytes,$5),greatest(reference_visits,$6),greatest(workspace_peak_bytes,$7) FROM validation_statistics_publication_usage($1)")
            .bind(case.id).bind(diagnostic.ordinal as i32).bind(&diagnostic.content_hash).bind(next)
            .bind(second.usage().source_bytes as i64).bind(second.usage().reference_visits as i64)
            .bind(second.usage().workspace_peak_bytes as i32).execute(pool).await.unwrap();
        let next_commit = store
            .publish_validation_calibration(
                request(
                    case,
                    &current,
                    &second,
                    second.usage(),
                    extra + p.retained_bytes(),
                ),
                &check,
            )
            .await
            .unwrap();
        ack(&next_commit, &second);
        assert_eq!(next_commit.generation(), 2);
        assert!(next_commit.committed_at() >= committed_at);
        let first_again = store
            .publish_validation_calibration(
                request(
                    case,
                    &current,
                    p,
                    next_commit.usage(),
                    extra + second.retained_bytes(),
                ),
                &check,
            )
            .await
            .unwrap();
        assert_eq!(first_again.generation(), 1);
        assert_eq!(
            (first_again.saved_at(), first_again.committed_at()),
            (saved_at, committed_at)
        );
    }
    sqlx::query("UPDATE m1_attempt SET ended_at=clock_timestamp(),outcome='released' WHERE job_id=$1 AND generation=2").bind(case.id).execute(pool).await.unwrap();
    let e = store
        .publish_validation_calibration(request(case, &current, p, resumed.usage(), extra), &check)
        .await
        .unwrap_err();
    assert!(
        matches!(e,AppError::Storage{ref code,..} if code=="23514"),
        "{e}"
    );
    store.cancel_m1(case.id).await.unwrap();
    assert_eq!(
        store
            .publish_validation_calibration(
                request(case, &current, p, resumed.usage(), extra),
                &check
            )
            .await
            .unwrap_err()
            .code(),
        "ownership_lost"
    );
    assert_eq!(models(pool, case.id).await, original_models);
    writes::restore(pool, case.id, &ready).await;
    // A matching legacy receipt still cannot be filled in by this new typed writer.
    let mut tx = pool.begin().await.unwrap();
    case.receipt(&mut tx, p.unit_ordinal(), p.content_hash())
        .await
        .unwrap();
    tx.commit().await.unwrap();
    let legacy = writes::snapshot(pool, case.id).await;
    assert_eq!(
        store
            .publish_validation_calibration(request(case, &lease, p, usage, extra), &check)
            .await
            .unwrap_err()
            .code(),
        "context_conflict"
    );
    assert_eq!(writes::snapshot(pool, case.id).await, legacy);
    writes::restore(pool, case.id, &before).await;
    assert_eq!(models(pool, case.id).await, original_models);
    eprintln!(
        "calibration atomic writer: actual complete {}-page body, same/next-owner retry and first clocks, concurrent duplicate/lost response, physical/body corruption, legacy refusal and original models verified; fixture fully restored",
        p.pages().len()
    );
}

async fn damage(
    pool: &PgPool,
    case: &Case<'_>,
    lease: &M1Lease,
    p: &PreparedValidationCalibration,
    usage: ValidationStatisticsUsage,
    extra: usize,
) {
    let original = writes::snapshot(pool, case.id).await;
    let store = PgStore::for_fixtures(pool.clone());
    let faults = if p.pages().is_empty() {
        vec!["body", "scan"]
    } else {
        vec!["body", "last_reference", "last_page_body", "comparison"]
    };
    for fault in faults {
        let mut tx = pool.begin().await.unwrap();
        sqlx::query("SET LOCAL session_replication_role=replica")
            .execute(&mut *tx)
            .await
            .unwrap();
        let sql = match fault {
            "body" => {
                "UPDATE validation_calibration SET content=jsonb_set(content,ARRAY['version'],to_jsonb(repeat('x',length(content->>'version')))) WHERE job_id=$1"
            }
            "scan" => {
                "UPDATE validation_evaluation_scan SET content=jsonb_set(content,ARRAY['version'],to_jsonb(repeat('x',length(content->>'version')))) WHERE job_id=$1"
            }
            "last_reference" => {
                "UPDATE validation_calibration_page SET content_hash=repeat('0',64) WHERE job_id=$1 AND page_ordinal=(SELECT max(page_ordinal) FROM validation_calibration_page WHERE job_id=$1)"
            }
            "last_page_body" => {
                "UPDATE validation_evaluation_page SET content=jsonb_set(content,ARRAY['evaluation','rows','0'],(content#>'{evaluation,rows,0}')||'{\"synthetic_damage\":true}'::jsonb) WHERE job_id=$1 AND ordinal=(SELECT max(ordinal) FROM validation_evaluation_page WHERE job_id=$1)"
            }
            _ => {
                "UPDATE validation_evaluation_page SET comparison_job_id='00000000-0000-0000-0000-000000000001' WHERE job_id=$1 AND ordinal=(SELECT max(ordinal) FROM validation_evaluation_page WHERE job_id=$1)"
            }
        };
        assert!(
            sqlx::query(sqlx::AssertSqlSafe(sql))
                .bind(case.id)
                .execute(&mut *tx)
                .await
                .unwrap()
                .rows_affected()
                > 0
        );
        tx.commit().await.unwrap();
        let corrupt = writes::snapshot(pool, case.id).await;
        assert_eq!(
            store
                .publish_validation_calibration(request(case, lease, p, usage, extra), &|| Ok(()))
                .await
                .unwrap_err()
                .code(),
            "context_conflict",
            "{fault}"
        );
        assert_eq!(
            writes::snapshot(pool, case.id).await,
            corrupt,
            "writer changed rejected {fault}"
        );
        writes::restore(pool, case.id, &original).await;
    }
}

async fn interruption(
    pool: &PgPool,
    case: &Case<'_>,
    lease: &M1Lease,
    p: &PreparedValidationCalibration,
    usage: ValidationStatisticsUsage,
    extra: usize,
) {
    let one = sqlx::postgres::PgPoolOptions::new()
        .max_connections(1)
        .connect_with(
            pool.connect_options()
                .as_ref()
                .clone()
                .application_name("dx-calibration-atomic-write"),
        )
        .await
        .unwrap();
    let store = PgStore::for_fixtures(one.clone());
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
            .execute(&mut *tx)
            .await
            .unwrap();
        let mut q = request(case, lease, p, usage, extra);
        if timeout {
            q.timeout_seconds = 1;
        }
        let pending = store.publish_validation_calibration(q, &check);
        tokio::pin!(pending);
        let wait = async {
            tokio::time::timeout(Duration::from_secs(30),async {loop {
            let blocked:bool=sqlx::query_scalar("SELECT EXISTS(SELECT 1 FROM pg_stat_activity WHERE datname=current_database() AND application_name='dx-calibration-atomic-write' AND wait_event_type='Lock')").fetch_one(pool).await.unwrap();
            if blocked {break;}tokio::time::sleep(Duration::from_millis(10)).await;
        }}).await.unwrap();
        };
        tokio::select! {r=&mut pending=>panic!("returned before real lock: {r:?}"),_=wait=>{}}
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
