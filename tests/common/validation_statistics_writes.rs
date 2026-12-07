//! Actual writer integration uses the already prepared original inputs, without rebuilding them.
use super::Case;
use dx::{
    application::{
        error::{AppError, Result},
        m1_worker::M1JobRepository,
        validation_statistics_encoding::ValidationStatisticsEncoding,
        validation_statistics_registration::{
            ValidationStatisticsQuery, ValidationStatisticsRegistration,
            ValidationStatisticsRepository, ValidationStatisticsUsage,
            ValidationStatisticsWriteRequest,
        },
    },
    domain::{error::DomainError, m1_job::M1Lease, validation_rules::ValidationRules},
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

#[derive(Clone)]
struct Input {
    id: Uuid,
    owner: Uuid,
    expected: Arc<ValidationStatisticsEncoding>,
    reserved: usize,
    visits: usize,
}
impl Input {
    fn from_case(case: &Case) -> Self {
        Self {
            id: case.id,
            owner: case.owner,
            expected: case.expected.clone(),
            reserved: case.reserved(),
            visits: case.visits,
        }
    }
    async fn lease(&self, store: &PgStore) -> M1Lease {
        M1Lease {
            job: store.m1_job(self.id).await.unwrap(),
            owner_token: self.owner,
        }
    }
    fn query<'a>(&'a self, lease: &'a M1Lease) -> ValidationStatisticsWriteRequest<'a> {
        ValidationStatisticsWriteRequest {
            lease,
            expected: &self.expected,
            reserved_bytes: self.reserved,
            timeout_seconds: 300,
            previous_usage: ValidationStatisticsUsage {
                source_bytes: 17,
                reference_visits: self.visits,
                workspace_peak_bytes: 65536,
            },
        }
    }
    fn assert_record(&self, record: &ValidationStatisticsRegistration) {
        assert_eq!(record.protocol_id(), self.id);
        assert_eq!(record.content_hash(), self.expected.content_hash());
        assert_eq!(record.plan_hash(), self.expected.plan_hash());
        assert_eq!(
            serde_json::from_str::<Value>(record.content()).unwrap(),
            serde_json::from_str::<Value>(self.expected.content()).unwrap()
        );
    }
    fn assert_write_record(&self, record: &ValidationStatisticsRegistration) {
        self.assert_record(record);
        assert!(record.source_bytes_used() >= record.durable_usage().source_bytes);
        assert!(record.reference_visits() >= record.durable_usage().reference_visits);
    }
}

pub(super) async fn persist(pool: &PgPool, case: &Case, fresh: bool) -> ValidationStatisticsUsage {
    let pool = pool.clone();
    let input = Input::from_case(case);
    let boundaries = fresh && case.sources()[0]["source"]["kind"] == "research";
    tokio::spawn(async move { persist_inner(&pool, &input, fresh, boundaries).await })
        .await
        .unwrap()
}

async fn snapshot(pool: &PgPool, id: Uuid) -> Value {
    sqlx::query_scalar("SELECT jsonb_build_object('parent',(SELECT to_jsonb(j) FROM m1_job j WHERE id=$1),'plan',(SELECT to_jsonb(p) FROM validation_statistics_plan p WHERE job_id=$1),'sources',(SELECT jsonb_agg(to_jsonb(s) ORDER BY ordinal) FROM validation_statistics_source s WHERE job_id=$1),'units',(SELECT jsonb_agg(to_jsonb(u) ORDER BY ordinal) FROM validation_statistics_unit u WHERE job_id=$1),'receipts',(SELECT jsonb_agg(to_jsonb(r) ORDER BY ordinal) FROM validation_statistics_receipt r WHERE job_id=$1))")
        .bind(id).fetch_one(pool).await.unwrap()
}

async fn persist_inner(
    pool: &PgPool,
    input: &Input,
    fresh: bool,
    boundaries: bool,
) -> ValidationStatisticsUsage {
    let store = PgStore::for_fixtures(pool.clone());
    let lease = input.lease(&store).await;
    let before = snapshot(pool, input.id).await;
    assert_eq!(before["plan"].is_null(), fresh);
    if boundaries {
        for deferred in [false, true] {
            sqlx::query("CREATE FUNCTION synthetic_reject_statistics_unit() RETURNS trigger LANGUAGE plpgsql AS $$ BEGIN IF NEW.ordinal=(SELECT unit_count-1 FROM validation_statistics_plan WHERE job_id=NEW.job_id) THEN RAISE EXCEPTION 'synthetic last statistics insert' USING ERRCODE='23514'; END IF; RETURN NEW; END $$")
                .execute(pool).await.unwrap();
            let trigger = if deferred {
                "CREATE CONSTRAINT TRIGGER synthetic_reject_statistics_unit AFTER INSERT ON validation_statistics_unit DEFERRABLE INITIALLY DEFERRED FOR EACH ROW EXECUTE FUNCTION synthetic_reject_statistics_unit()"
            } else {
                "CREATE TRIGGER synthetic_reject_statistics_unit BEFORE INSERT ON validation_statistics_unit FOR EACH ROW EXECUTE FUNCTION synthetic_reject_statistics_unit()"
            };
            sqlx::query(trigger).execute(pool).await.unwrap();
            let e = store
                .save_validation_statistics_plan(input.query(&lease), &|| Ok(()))
                .await
                .unwrap_err();
            assert!(
                matches!(e, AppError::Storage { ref code, .. } if code == "23514"),
                "{e}"
            );
            assert_eq!(
                snapshot(pool, input.id).await,
                before,
                "partial plan survived failure"
            );
            sqlx::query(
                "DROP TRIGGER synthetic_reject_statistics_unit ON validation_statistics_unit",
            )
            .execute(pool)
            .await
            .unwrap();
            sqlx::query("DROP FUNCTION synthetic_reject_statistics_unit()")
                .execute(pool)
                .await
                .unwrap();
        }
        interruption(pool, input, &lease).await;
        let rules = ValidationRules::baseline();
        for case in 0..3 {
            let mut q = input.query(&lease);
            match case {
                0 => q.reserved_bytes = rules.maximum_frozen_bytes,
                1 => q.previous_usage.source_bytes = rules.maximum_source_bytes,
                2 => q.previous_usage.reference_visits = rules.maximum_visits,
                _ => unreachable!(),
            }
            assert_eq!(
                store
                    .save_validation_statistics_plan(q, &|| Ok(()))
                    .await
                    .unwrap_err()
                    .code(),
                "capacity_exceeded"
            );
            assert_eq!(snapshot(pool, input.id).await, before);
        }
    }
    let started = std::time::Instant::now();
    let output = if boundaries {
        concurrent(pool, input, &lease).await
    } else {
        store
            .save_validation_statistics_plan(input.query(&lease), &|| Ok(()))
            .await
            .unwrap()
    };
    input.assert_write_record(&output);
    assert_eq!(output.generation(), 1);
    let after = snapshot(pool, input.id).await;
    assert_eq!(
        before["parent"], after["parent"],
        "registration advanced the parent"
    );
    if !fresh {
        assert_eq!(after, before, "duplicate rewrote original rows");
    }
    let usage = ValidationStatisticsUsage {
        source_bytes: output.source_bytes_used(),
        reference_visits: output.reference_visits(),
        workspace_peak_bytes: output.durable_usage().workspace_peak_bytes,
    };
    if boundaries {
        let original_clock = output.recorded_at();
        drop(output); // Caller loses the committed response; retry must use the same durable facts.
        let again = store
            .save_validation_statistics_plan(input.query(&lease), &|| Ok(()))
            .await
            .unwrap();
        input.assert_write_record(&again);
        assert_eq!(again.recorded_at(), original_clock);
        assert_eq!(snapshot(pool, input.id).await, after);
        let mut stale = lease.clone();
        stale.owner_token = Uuid::new_v4();
        assert_eq!(
            store
                .save_validation_statistics_plan(input.query(&stale), &|| Ok(()))
                .await
                .unwrap_err()
                .code(),
            "ownership_lost"
        );
        assert_eq!(snapshot(pool, input.id).await, after);
    }
    eprintln!(
        "statistics writer: fresh={fresh}, original complete plan/source/unit rows and response verified; failure/concurrent/retry matrix={boundaries}; seconds={:.3}, frozen_unit_seconds={}",
        started.elapsed().as_secs_f64(),
        lease.job.retry.unit_timeout_seconds
    );
    usage
}

async fn named(pool: &PgPool, name: &str) -> PgPool {
    sqlx::postgres::PgPoolOptions::new()
        .max_connections(1)
        .connect_with(
            pool.connect_options()
                .as_ref()
                .clone()
                .application_name(name),
        )
        .await
        .unwrap()
}
async fn waiting(pool: &PgPool, count: i64) {
    tokio::time::timeout(Duration::from_secs(2), async {
        loop {
            let n:i64=sqlx::query_scalar("SELECT count(*) FROM pg_stat_activity WHERE datname=current_database() AND application_name IN ('dx-statistics-write-a','dx-statistics-write-b') AND wait_event_type='Lock'")
                .fetch_one(pool).await.unwrap();
            if n == count { break; }
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
    }).await.expect("writer did not reach actual SQL lock wait");
}
async fn concurrent(
    pool: &PgPool,
    input: &Input,
    lease: &M1Lease,
) -> ValidationStatisticsRegistration {
    let pools = [
        named(pool, "dx-statistics-write-a").await,
        named(pool, "dx-statistics-write-b").await,
    ];
    let mut blocker = pool.begin().await.unwrap();
    sqlx::query("SELECT id FROM m1_job WHERE id=$1 FOR UPDATE")
        .bind(input.id)
        .execute(&mut *blocker)
        .await
        .unwrap();
    let mut handles = Vec::new();
    for pool in &pools {
        let (pool, input, lease) = (pool.clone(), input.clone(), lease.clone());
        handles.push(tokio::spawn(async move {
            PgStore::for_fixtures(pool)
                .save_validation_statistics_plan(input.query(&lease), &|| Ok(()))
                .await
        }));
    }
    waiting(pool, 2).await;
    assert!(handles.iter().all(|h| !h.is_finished()));
    blocker.rollback().await.unwrap();
    let a = handles.remove(0).await.unwrap().unwrap();
    let b = handles.remove(0).await.unwrap().unwrap();
    input.assert_write_record(&a);
    input.assert_write_record(&b);
    assert_eq!(a.recorded_at(), b.recorded_at());
    assert_eq!(a.initial_usage(), b.initial_usage());
    drop(b);
    for pool in pools {
        pool.close().await;
    }
    a
}

async fn interruption(pool: &PgPool, input: &Input, lease: &M1Lease) {
    let connection = named(pool, "dx-statistics-write-a").await;
    for cancel in [true, false] {
        let before = snapshot(pool, input.id).await;
        let mut blocker = pool.begin().await.unwrap();
        sqlx::query("SELECT id FROM m1_job WHERE id=$1 FOR UPDATE")
            .bind(input.id)
            .execute(&mut *blocker)
            .await
            .unwrap();
        let cancelled = Arc::new(AtomicBool::new(false));
        let (task_flag, task_pool, task_input, task_lease) = (
            cancelled.clone(),
            connection.clone(),
            input.clone(),
            lease.clone(),
        );
        let handle = tokio::spawn(async move {
            let store = PgStore::for_fixtures(task_pool);
            let check = || {
                if task_flag.load(Ordering::SeqCst) {
                    Err(DomainError::new("cancelled", "test", "cancelled").into())
                } else {
                    Ok(())
                }
            };
            let mut q = task_input.query(&task_lease);
            if !cancel {
                q.timeout_seconds = 1;
            }
            store.save_validation_statistics_plan(q, &check).await
        });
        waiting(pool, 1).await;
        if cancel {
            cancelled.store(true, Ordering::SeqCst);
        }
        let result: Result<_> = tokio::time::timeout(Duration::from_secs(2), handle)
            .await
            .unwrap()
            .unwrap();
        assert_eq!(
            result.unwrap_err().code(),
            if cancel { "cancelled" } else { "work_timeout" }
        );
        blocker.rollback().await.unwrap();
        tokio::time::timeout(
            Duration::from_secs(5),
            sqlx::query("SELECT 1").execute(&connection),
        )
        .await
        .unwrap()
        .unwrap();
        assert_eq!(snapshot(pool, input.id).await, before);
    }
    connection.close().await;
}

pub(super) async fn takeover(pool: &PgPool, case: &Case) {
    let (pool, input) = (pool.clone(), Input::from_case(case));
    tokio::spawn(async move {
        let store = PgStore::for_fixtures(pool.clone());
        let old = input.lease(&store).await;
        let before = snapshot(&pool, input.id).await;
        let next = Uuid::new_v4();
        let mut tx = pool.begin().await.unwrap();
        sqlx::query("UPDATE m1_attempt SET ended_at=clock_timestamp(),outcome='released' WHERE job_id=$1 AND generation=1")
            .bind(input.id).execute(&mut *tx).await.unwrap();
        sqlx::query("UPDATE m1_job SET generation=2,attempt_count=2,owner_token=$2,lease_until=clock_timestamp()+interval '1 hour' WHERE id=$1")
            .bind(input.id).bind(next).execute(&mut *tx).await.unwrap();
        sqlx::query("INSERT INTO m1_attempt(job_id,generation,owner_token) VALUES($1,2,$2)")
            .bind(input.id).bind(next).execute(&mut *tx).await.unwrap();
        tx.commit().await.unwrap();
        let mut current = input.lease(&store).await;
        current.owner_token = next;
        assert_eq!(store.save_validation_statistics_plan(input.query(&old), &|| Ok(())).await.unwrap_err().code(), "ownership_lost");
        let output = store.save_validation_statistics_plan(input.query(&current), &|| Ok(())).await.unwrap();
        input.assert_write_record(&output);
        assert_eq!(output.generation(), 1);
        assert_eq!(output.receipts().len(), 1);
        assert_eq!(output.receipts()[0].generation(), 1);
        drop(output);
        let after = snapshot(&pool, input.id).await;
        for field in ["plan", "sources", "units", "receipts"] { assert_eq!(before[field], after[field]); }
        for field in ["created_at", "checkpoint", "total_units", "deadline_at"] { assert_eq!(before["parent"][field], after["parent"][field]); }
        sqlx::query("UPDATE m1_attempt SET ended_at=clock_timestamp(),outcome='released' WHERE job_id=$1 AND generation=2")
            .bind(input.id).execute(&pool).await.unwrap();
        let closed = snapshot(&pool, input.id).await;
        let error = store.save_validation_statistics_plan(input.query(&current), &|| Ok(())).await.unwrap_err();
        assert!(matches!(error, AppError::Storage { ref code, .. } if code == "23514"), "{error}");
        assert_eq!(snapshot(&pool, input.id).await, closed, "historical receipt granted a closed attempt write access");
        store.cancel_m1(input.id).await.unwrap();
        assert_eq!(store.save_validation_statistics_plan(input.query(&current), &|| Ok(())).await.unwrap_err().code(), "ownership_lost");
        let original = store.validation_statistics_registration(ValidationStatisticsQuery {
            protocol_id: input.id, expected: &input.expected, reserved_bytes: input.reserved,
            previous_source_bytes: 17, previous_visits: input.visits, timeout_seconds: 300,
        }, &|| Ok(())).await.unwrap();
        input.assert_record(&original);
        // Read-only access has its own read budget; the historical execution totals remain intact.
        assert!(original.source_bytes_used() > 17 && original.reference_visits() > input.visits);
        assert_eq!(original.durable_usage().source_bytes as u64, after["receipts"][0]["source_bytes"].as_u64().unwrap());
        assert_eq!(original.generation(), 1);
        assert_eq!(original.receipts().len(), 1);
        eprintln!("statistics writer: takeover retains original clock/generation/prefix; stale/cancelled owner denied, terminal readonly recovery passed");
    }).await.unwrap();
}
