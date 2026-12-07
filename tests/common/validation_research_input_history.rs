//! Actual prior frozen inputs in existing PostgreSQL fixtures, not complete use-history claims.
use super::*;
use dx::application::{
    error::AppError,
    research_runs::ResearchRepository,
    validation_registration_scope::ValidationRegistrationScopes,
    validation_research_input_history::{
        ValidationResearchInputHistoryQuery as Query, ValidationResearchInputHistoryRepository,
    },
};
use dx::domain::{
    policy::content_hash, research_partitions::ResearchStage, validation_rules::ValidationRules,
};
use std::{
    collections::BTreeSet,
    sync::atomic::{AtomicBool, Ordering},
    time::{Duration, Instant},
};

fn query(scopes: &ValidationRegistrationScopes) -> Query<'_> {
    Query {
        scopes,
        reserved_bytes: 0,
        previous_source_bytes: scopes.source_bytes_used(),
        previous_visits: scopes.reference_visits(),
        timeout_seconds: 300,
    }
}
async fn readonly(pool: &PgPool) -> PgPool {
    super::super::comparison_body_queries::readonly(pool).await
}
pub(super) async fn assert_projection(pool: &PgPool, scopes: &ValidationRegistrationScopes) {
    let one = readonly(pool).await;
    let store = PgStore::for_fixtures(one.clone());
    let before = super::writes::rows(pool).await;
    assert!(scopes.source_bytes_used() > 0 && scopes.reference_visits() > 0);
    for source_bytes in [true, false] {
        let mut q = query(scopes);
        if source_bytes {
            q.previous_source_bytes -= 1;
        } else {
            q.previous_visits -= 1;
        }
        assert_eq!(
            store
                .validation_research_input_history(q, &|| Ok(()))
                .await
                .unwrap_err()
                .code(),
            "context_conflict",
            "history scan must not reset the actual scope's accumulated budget"
        );
    }
    let input = store
        .validation_research_input_history(query(scopes), &|| Ok(()))
        .await
        .unwrap();
    super::research_publications::assert_projection(pool, &input).await;
    let ids: Vec<Uuid> =
        sqlx::query_scalar("SELECT id FROM m1_job WHERE kind='research_experiment' ORDER BY id")
            .fetch_all(pool)
            .await
            .unwrap();
    assert_eq!(
        input
            .sources()
            .iter()
            .map(|s| s.job_id())
            .collect::<Vec<_>>(),
        ids
    );
    let mut overlaps = 0;
    for source in input.sources() {
        let original = store.research_registration(source.job_id()).await.unwrap();
        let mut purposes = [0; 5];
        let mut labels = [0; 3];
        let mut keys = BTreeSet::new();
        let mut visible = BTreeSet::new();
        let mut n = 0;
        for page in &original.prepared.preparation.batches {
            let batch = original
                .prepared
                .batch(page.ordinal, &original.request.rules)
                .unwrap();
            for sample in &batch.samples {
                let actual = &source.rows()[n];
                assert_eq!(sample.ordinal, n);
                n += 1;
                let snapshot = &sample.candidate.snapshot;
                let expected =
                    dx::application::validation_observation_scope::ValidationObservationKey {
                        session_date: snapshot.context.session_date,
                        observation_id: content_hash(&(
                            "validation-daily-observation-v1",
                            snapshot.context.session_date,
                            &snapshot.observation.origin,
                            &snapshot.observation.members,
                        ))
                        .unwrap(),
                    };
                assert_eq!(actual.key(), &expected);
                let stage = match sample.partition.membership {
                    dx::domain::research_partitions::ResearchPartitionMembership::Assigned { stage, .. } => Some(stage),
                    dx::domain::research_partitions::ResearchPartitionMembership::OutsideRegisteredIntervals {} => None,
                };
                assert_eq!(actual.stage(), stage);
                assert_eq!(actual.label(), sample.outcome.label.as_ref());
                let slot = stage.map_or(4, |s| {
                    ResearchStage::ALL.iter().position(|p| *p == s).unwrap()
                });
                purposes[slot] += 1;
                labels[actual.label().map_or(2, |l| usize::from(l.value.is_none()))] += 1;
                let target = (&original.request.target).into();
                let overlap = scopes
                    .sources()
                    .iter()
                    .find(|s| {
                        s.test().target() == target
                            && s.test().observations().binary_search(&expected).is_ok()
                    })
                    .map(|s| s.source_index());
                assert_eq!(actual.scope_source(), overlap);
                if overlap.is_some() {
                    keys.insert(expected.clone());
                    if actual.label().is_some_and(|l| l.value.is_some()) {
                        visible.insert(expected);
                    }
                }
            }
        }
        assert_eq!(
            source.rows().len(),
            original.prepared.preparation.samples.len()
        );
        assert_eq!(source.purpose_counts(), &purposes);
        assert_eq!(source.label_counts(), &labels);
        assert_eq!(source.overlap_unique_observations(), keys.len());
        assert_eq!(source.visible_overlap_unique_observations(), visible.len());
        overlaps += keys.len();
    }
    assert_eq!(
        super::writes::rows(pool).await,
        before,
        "read-only section changed facts"
    );
    assert_eq!(
        input.snapshot_revision(),
        super::history_barrier::revision(pool).await
    );
    println!(
        "actual prior research input section: {} complete originals, {overlaps} canonical overlaps; all original rows, labels and five purposes retained on one readonly connection",
        input.sources().len()
    );
    one.close().await;
}

async fn blocked(pool: &PgPool, pid: i32) {
    let deadline = Instant::now() + Duration::from_secs(5);
    loop {
        let waiting:bool=sqlx::query_scalar("SELECT EXISTS(SELECT 1 FROM pg_stat_activity WHERE pid=$1 AND wait_event_type='Lock' AND cardinality(pg_blocking_pids(pid))>0)")
            .bind(pid).fetch_one(pool).await.unwrap();
        if waiting {
            return;
        }
        assert!(
            Instant::now() < deadline,
            "history reader never reached the protocol-table lock"
        );
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
}
pub(super) async fn advanced(pool: PgPool, scopes: ValidationRegistrationScopes) {
    tokio::spawn(async move { advanced_inner(&pool, &scopes).await })
        .await
        .unwrap();
}
async fn advanced_inner(pool: &PgPool, scopes: &ValidationRegistrationScopes) {
    let one = readonly(pool).await;
    let store = PgStore::for_fixtures(one.clone());
    let original: Uuid = sqlx::query_scalar(
        "SELECT job_id FROM research_intent WHERE expected_samples=0 ORDER BY job_id LIMIT 1",
    )
    .fetch_one(pool)
    .await
    .unwrap();
    let original_body: Value =
        sqlx::query_scalar("SELECT frozen_input FROM research_intent WHERE job_id=$1")
            .bind(original)
            .fetch_one(pool)
            .await
            .unwrap();
    // Reuse one real zero-row source to cross the 64-source catalogue boundary.
    let mut tx = pool.begin().await.unwrap();
    let mut copies = Vec::new();
    for _ in 0..65 {
        let id = Uuid::new_v4();
        super::history_barrier::copy_research(&mut tx, original, id, true)
            .await
            .unwrap();
        copies.push(id);
    }
    tx.commit().await.unwrap();
    for (id, state) in [(copies[0], "failed"), (copies[1], "cancelled")] {
        sqlx::query("UPDATE m1_job SET state=$2 WHERE id=$1")
            .bind(id)
            .bind(state)
            .execute(pool)
            .await
            .unwrap();
    }
    let base = store
        .validation_research_input_history(query(scopes), &|| Ok(()))
        .await
        .unwrap();
    assert!(base.sources().len() > 64);
    super::super::validation_history_catalog::across_source_pages(pool, &store, scopes).await;
    let actual: Vec<Uuid> =
        sqlx::query_scalar("SELECT id FROM m1_job WHERE kind='research_experiment' ORDER BY id")
            .fetch_all(pool)
            .await
            .unwrap();
    assert_eq!(
        base.sources()
            .iter()
            .map(|s| s.job_id())
            .collect::<Vec<_>>(),
        actual
    );
    assert!(base.sources().iter().all(|s| s.rows().is_empty()));
    let body = serde_json::to_value(base.sources()).unwrap();
    for (id, state) in [(copies[0], "failed"), (copies[1], "cancelled")] {
        assert!(
            body.as_array()
                .unwrap()
                .iter()
                .any(|s| s["job_id"] == json!(id) && s["state_at_snapshot"] == state)
        );
    }
    let rules = ValidationRules::baseline();
    let added_bytes = base.source_bytes_used() - scopes.source_bytes_used();
    let added_visits = base.reference_visits() - scopes.reference_visits();
    for boundary in 0..2 {
        let mut exact = query(scopes);
        if boundary == 0 {
            exact.previous_source_bytes = rules.maximum_source_bytes - added_bytes;
        } else {
            exact.previous_visits = rules.maximum_visits - added_visits;
        }
        let result = store
            .validation_research_input_history(exact, &|| Ok(()))
            .await
            .unwrap();
        assert_eq!(serde_json::to_value(result.sources()).unwrap(), body);
        assert_eq!(
            if boundary == 0 {
                result.source_bytes_used()
            } else {
                result.reference_visits()
            },
            if boundary == 0 {
                rules.maximum_source_bytes
            } else {
                rules.maximum_visits
            }
        );
        let mut short = query(scopes);
        if boundary == 0 {
            short.previous_source_bytes = rules.maximum_source_bytes - added_bytes + 1;
        } else {
            short.previous_visits = rules.maximum_visits - added_visits + 1;
        }
        assert_eq!(
            store
                .validation_research_input_history(short, &|| Ok(()))
                .await
                .unwrap_err()
                .code(),
            "capacity_exceeded"
        );
    }
    let mut full = query(scopes);
    full.reserved_bytes = rules.maximum_frozen_bytes;
    assert_eq!(
        store
            .validation_research_input_history(full, &|| Ok(()))
            .await
            .unwrap_err()
            .code(),
        "capacity_exceeded"
    );
    for timeout in [0, 301] {
        let mut q = query(scopes);
        q.timeout_seconds = timeout;
        assert_eq!(
            store
                .validation_research_input_history(q, &|| Ok(()))
                .await
                .unwrap_err()
                .code(),
            "context_conflict"
        );
    }
    assert_eq!(
        store
            .validation_research_input_history(query(scopes), &|| Err(AppError::WorkTimeout))
            .await
            .unwrap_err()
            .code(),
        "work_timeout"
    );

    // The initial revision SELECT has already established RR before this independent table lock.
    let pid: i32 = sqlx::query_scalar("SELECT pg_backend_pid()")
        .fetch_one(&one)
        .await
        .unwrap();
    let mut blocker = pool.begin().await.unwrap();
    sqlx::query("LOCK TABLE validation_preparation IN ACCESS EXCLUSIVE MODE")
        .execute(&mut *blocker)
        .await
        .unwrap();
    let new_id = Uuid::new_v4();
    let write = async {
        blocked(pool, pid).await;
        let mut tx = pool.begin().await.unwrap();
        super::history_barrier::copy_research(&mut tx, original, new_id, true)
            .await
            .unwrap();
        tx.commit().await.unwrap();
        blocker.commit().await.unwrap();
    };
    let (scanned, ()) = tokio::join!(
        store.validation_research_input_history(query(scopes), &|| Ok(())),
        write
    );
    let scanned = scanned.unwrap();
    assert_eq!(scanned.snapshot_revision(), base.snapshot_revision());
    assert_eq!(
        serde_json::to_value(scanned.sources()).unwrap(),
        body,
        "one scan mixed old and new snapshots"
    );
    let error = sqlx::query("SELECT lock_validation_history($1)")
        .bind(scanned.snapshot_revision())
        .execute(pool)
        .await
        .unwrap_err();
    assert_eq!(
        error.as_database_error().unwrap().code().as_deref(),
        Some("40001")
    );
    let fresh = store
        .validation_research_input_history(query(scopes), &|| Ok(()))
        .await
        .unwrap();
    assert!(fresh.snapshot_revision() > scanned.snapshot_revision());
    assert!(fresh.sources().iter().any(|s| s.job_id() == new_id));

    // Cancellation/timeout return no section, release their transaction, and permit a fresh read.
    for cancellation in [true, false] {
        let pid: i32 = sqlx::query_scalar("SELECT pg_backend_pid()")
            .fetch_one(&one)
            .await
            .unwrap();
        let mut blocker = pool.begin().await.unwrap();
        sqlx::query("LOCK TABLE validation_preparation IN ACCESS EXCLUSIVE MODE")
            .execute(&mut *blocker)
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
        if !cancellation {
            q.timeout_seconds = 1;
        }
        let wait = async {
            blocked(pool, pid).await;
            if cancellation {
                stop.store(true, Ordering::SeqCst);
            }
        };
        let (result, ()) = tokio::join!(store.validation_research_input_history(q, &check), wait);
        assert_eq!(result.unwrap_err().code(), "work_timeout");
        blocker.rollback().await.unwrap();
        store
            .validation_research_input_history(query(scopes), &|| Ok(()))
            .await
            .unwrap();
    }
    let saved: Value =
        sqlx::query_scalar("SELECT frozen_input FROM research_intent WHERE job_id=$1")
            .bind(new_id)
            .fetch_one(pool)
            .await
            .unwrap();
    let mut tx = pool.begin().await.unwrap();
    sqlx::query("SET LOCAL session_replication_role=replica")
        .execute(&mut *tx)
        .await
        .unwrap();
    sqlx::query("UPDATE research_intent SET frozen_input=jsonb_set(frozen_input,'{preparation,counts,registered}','1') WHERE job_id=$1")
        .bind(new_id).execute(&mut *tx).await.unwrap();
    tx.commit().await.unwrap();
    assert_eq!(
        store
            .validation_research_input_history(query(scopes), &|| Ok(()))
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
    sqlx::query("UPDATE research_intent SET frozen_input=$2 WHERE job_id=$1")
        .bind(new_id)
        .bind(saved)
        .execute(&mut *tx)
        .await
        .unwrap();
    tx.commit().await.unwrap();
    let final_read = store
        .validation_research_input_history(query(scopes), &|| Ok(()))
        .await
        .unwrap();
    assert_eq!(
        serde_json::to_value(final_read.sources()).unwrap(),
        serde_json::to_value(fresh.sources()).unwrap()
    );
    assert_eq!(
        sqlx::query_scalar::<_, Value>("SELECT frozen_input FROM research_intent WHERE job_id=$1")
            .bind(original)
            .fetch_one(pool)
            .await
            .unwrap(),
        original_body
    );
    println!(
        "prior research input history: {} actual sources across64, failed/cancelled retained; exact cumulative bounds, single RR concurrent registration, corruption, cancellation and timeout verified",
        final_read.sources().len()
    );
    one.close().await;
}
