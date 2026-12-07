//! One original fixture for the physical boundary between the two historical source scans.
use super::*;
use dx::application::{
    error::AppError,
    validation_registration::{ValidationRegistrationRepository, ValidationRegistrationRequest},
    validation_registration_scope::{
        ValidationRegistrationScopeQuery, ValidationRegistrationScopes,
    },
    validation_source_history::{
        ValidationSourceHistory, ValidationSourceHistoryQuery, ValidationSourceHistoryRepository,
    },
};
use dx::domain::validation_rules::ValidationRules;
use std::{sync::atomic::AtomicBool, time::Duration};

fn query(scopes: &ValidationRegistrationScopes) -> ValidationSourceHistoryQuery<'_> {
    ValidationSourceHistoryQuery {
        scopes,
        reserved_bytes: 0,
        previous_source_bytes: scopes.source_bytes_used(),
        previous_visits: scopes.reference_visits(),
        timeout_seconds: 300,
    }
}
async fn assert_inventory(pool: &PgPool, history: &ValidationSourceHistory) {
    assert!(
        history.reservations().reservations().is_empty(),
        "unstarted registrations are not reservations"
    );
    assert_eq!(
        history.reservations().snapshot_revision(),
        history.research().snapshot_revision()
    );
    assert_eq!(
        history.reservations().snapshot_read_at(),
        history.research().snapshot_read_at()
    );
    super::super::validation_history_catalog::assert_catalog(pool, history).await;
    let research = history.research();
    let comparisons = history.comparisons();
    assert_eq!(
        research.snapshot_revision(),
        comparisons.snapshot_revision()
    );
    assert_eq!(research.snapshot_read_at(), comparisons.snapshot_read_at());
    let expected: Vec<Uuid> =
        sqlx::query_scalar("SELECT id FROM m1_job WHERE kind='research_experiment' ORDER BY id")
            .fetch_all(pool)
            .await
            .unwrap();
    assert_eq!(
        research
            .sources()
            .iter()
            .map(|s| s.job_id())
            .collect::<Vec<_>>(),
        expected
    );
    let expected: Vec<Uuid> =
        sqlx::query_scalar("SELECT id FROM m1_job WHERE kind='research_comparison' ORDER BY id")
            .fetch_all(pool)
            .await
            .unwrap();
    assert_eq!(
        comparisons
            .sources()
            .iter()
            .map(|s| s.context().job_id)
            .collect::<Vec<_>>(),
        expected
    );
    assert!(research.sources().iter().any(|s| !s.rows().is_empty()));
    assert!(
        comparisons
            .sources()
            .iter()
            .any(|s| !s.original().rows().is_empty())
    );
    // Existing publication assertions compare actual bodies/receipts, not mocked ports.
    super::research_publications::assert_projection(pool, research).await;
    super::comparison_publications::assert_projection(pool, comparisons).await;
    for source in comparisons.sources() {
        assert_eq!(source.context().read_as_of, research.snapshot_read_at());
    }
    assert!(history.source_bytes_used() > research.source_bytes_used());
    assert!(history.source_bytes_used() > comparisons.source_bytes_used());
    assert!(history.reference_visits() > comparisons.reference_visits());
    assert!(history.reference_visits() > research.reference_visits());
    // The pure use projection follows both physical scans, so it must inherit their
    // complete visit prefix and keep the other source section in its live workspace.
    super::history_uses::assert_projection(pool, history).await;
    let other_bytes =
        serde_json::to_vec(history).unwrap().len() - serde_json::to_vec(research).unwrap().len();
    let uses = dx::application::validation_research_uses::prepare_validation_research_uses(
        research,
        other_bytes,
        history.reference_visits(),
        &|| Ok(()),
    )
    .unwrap();
    assert!(std::ptr::eq(uses.original(), research));
    assert!(uses.reference_visits() > history.reference_visits());
    assert!(uses.retained_bytes() >= serde_json::to_vec(history).unwrap().len());
    let increments = uses.reference_visits() - history.reference_visits();
    let comparison_reserved = serde_json::to_vec(history).unwrap().len()
        - serde_json::to_vec(comparisons).unwrap().len()
        + serde_json::to_vec(&uses).unwrap().len();
    let comparison_uses =
        dx::application::validation_comparison_uses::prepare_validation_comparison_uses(
            comparisons,
            comparison_reserved,
            uses.reference_visits(),
            &|| Ok(()),
        )
        .unwrap();
    assert!(std::ptr::eq(comparison_uses.original(), comparisons));
    assert!(comparison_uses.reference_visits() > uses.reference_visits());
    assert!(comparison_uses.retained_bytes() >= comparison_reserved);
    drop(comparison_uses);
    let maximum = ValidationRules::baseline().maximum_visits;
    drop(uses);
    let exact = dx::application::validation_research_uses::prepare_validation_research_uses(
        research,
        other_bytes,
        maximum - increments,
        &|| Ok(()),
    )
    .unwrap();
    assert_eq!(exact.reference_visits(), maximum);
    drop(exact);
    assert_eq!(
        dx::application::validation_research_uses::prepare_validation_research_uses(
            research,
            other_bytes,
            maximum - increments + 1,
            &|| Ok(()),
        )
        .unwrap_err()
        .code(),
        "capacity_exceeded"
    );
    assert!(
        comparisons.retained_bytes()
            >= research.retained_bytes() + 3 * serde_json::to_vec(comparisons).unwrap().len()
    );
}

async fn relation_blocked(pool: &PgPool, pid: i32, relation: &str) {
    let began = std::time::Instant::now();
    let observed = tokio::time::timeout(Duration::from_secs(2), async {
        loop {
            let blocked: bool = sqlx::query_scalar(
                "SELECT EXISTS(SELECT 1 FROM pg_locks l JOIN pg_stat_activity a ON a.pid=l.pid WHERE l.pid=$1 AND l.locktype='relation' AND l.relation=$2::text::regclass AND NOT l.granted AND a.wait_event_type='Lock' AND cardinality(pg_blocking_pids(l.pid))>0)",
            ).bind(pid).bind(relation).fetch_one(pool).await.unwrap();
            if blocked { break; }
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
    }).await;
    if observed.is_err() {
        let diagnostic: Option<(String, Option<String>, Option<String>, String)> = sqlx::query_as(
            "SELECT state,wait_event_type,wait_event,left(query,400) FROM pg_stat_activity WHERE pid=$1",
        ).bind(pid).fetch_optional(pool).await.unwrap();
        panic!("reader never reached locked relation {relation}: {diagnostic:?}");
    }
    println!(
        "source history barrier: {relation} actual relation lock observed after {:.3}s",
        began.elapsed().as_secs_f64()
    );
}

async fn cumulative_budget(
    reader: &PgStore,
    scopes: &ValidationRegistrationScopes,
    base: &ValidationSourceHistory,
) {
    let rules = ValidationRules::baseline();
    let bytes = base.source_bytes_used() - scopes.source_bytes_used();
    let visits = base.reference_visits() - scopes.reference_visits();
    let mut exact = query(scopes);
    exact.previous_source_bytes = rules.maximum_source_bytes - bytes;
    exact.previous_visits = rules.maximum_visits - visits;
    let full = reader
        .validation_source_history(exact, &|| Ok(()))
        .await
        .unwrap();
    assert_eq!(full.source_bytes_used(), rules.maximum_source_bytes);
    assert_eq!(full.reference_visits(), rules.maximum_visits);
    assert_eq!(
        full.research().sources().len(),
        base.research().sources().len()
    );
    assert_eq!(
        full.comparisons().sources().len(),
        base.comparisons().sources().len()
    );
    for source_bytes in [true, false] {
        let mut short = query(scopes);
        if source_bytes {
            short.previous_source_bytes = rules.maximum_source_bytes - bytes + 1;
        } else {
            short.previous_visits = rules.maximum_visits - visits + 1;
        }
        assert_eq!(
            reader
                .validation_source_history(short, &|| Ok(()))
                .await
                .unwrap_err()
                .code(),
            "capacity_exceeded"
        );
        let mut reset = query(scopes);
        if source_bytes {
            reset.previous_source_bytes = scopes.source_bytes_used() - 1;
        } else {
            reset.previous_visits = scopes.reference_visits() - 1;
        }
        assert_eq!(
            reader
                .validation_source_history(reset, &|| Ok(()))
                .await
                .unwrap_err()
                .code(),
            "context_conflict"
        );
    }
    let mut held = query(scopes);
    held.reserved_bytes = rules.maximum_frozen_bytes;
    assert_eq!(
        reader
            .validation_source_history(held, &|| Ok(()))
            .await
            .unwrap_err()
            .code(),
        "capacity_exceeded"
    );
}

async fn concurrent_boundary(
    pool: &PgPool,
    one: &PgPool,
    reader: &PgStore,
    scopes: &ValidationRegistrationScopes,
    base: &ValidationSourceHistory,
) {
    let pid: i32 = sqlx::query_scalar("SELECT pg_backend_pid()")
        .fetch_one(one)
        .await
        .unwrap();
    let original = base.research().sources()[0].job_id();
    let comparison = base.comparisons().sources()[0].context().job_id;
    let original_body: Value =
        sqlx::query_scalar("SELECT content FROM comparison_input WHERE job_id=$1 AND ordinal=0")
            .bind(comparison)
            .fetch_one(pool)
            .await
            .unwrap();
    let mut writer = pool.begin().await.unwrap();
    sqlx::query("LOCK TABLE comparison_input IN ACCESS EXCLUSIVE MODE")
        .execute(&mut *writer)
        .await
        .unwrap();
    let added = Uuid::new_v4();
    let write = async {
        relation_blocked(pool, pid, "comparison_input").await;
        // The first section is finished. Commit a complete new research registration and
        // corrupt an existing comparison body before the comparison section can read it.
        super::history_barrier::copy_research(&mut writer, original, added, true)
            .await
            .unwrap();
        sqlx::query("SET LOCAL session_replication_role=replica")
            .execute(&mut *writer)
            .await
            .unwrap();
        sqlx::query("UPDATE comparison_input SET content=jsonb_set(content,'{header_hash}',to_jsonb(repeat('f',64))) WHERE job_id=$1 AND ordinal=0")
            .bind(comparison).execute(&mut *writer).await.unwrap();
        writer.commit().await.unwrap();
    };
    let (old, ()) = tokio::join!(
        reader.validation_source_history(query(scopes), &|| Ok(())),
        write
    );
    // Restore even if the main assertion fails, keeping the original fixture intact.
    let next = reader
        .validation_source_history(query(scopes), &|| Ok(()))
        .await;
    let mut restore = pool.begin().await.unwrap();
    sqlx::query("SET LOCAL session_replication_role=replica")
        .execute(&mut *restore)
        .await
        .unwrap();
    sqlx::query("UPDATE comparison_input SET content=$2 WHERE job_id=$1 AND ordinal=0")
        .bind(comparison)
        .bind(original_body)
        .execute(&mut *restore)
        .await
        .unwrap();
    restore.commit().await.unwrap();
    let old = old.expect("comparison scan saw a later snapshot than the original research scan");
    assert_eq!(
        old.research().snapshot_revision(),
        base.research().snapshot_revision()
    );
    assert_eq!(
        old.comparisons().snapshot_revision(),
        old.research().snapshot_revision()
    );
    assert_eq!(
        old.comparisons().snapshot_read_at(),
        old.research().snapshot_read_at()
    );
    assert_eq!(
        old.research().sources().len(),
        base.research().sources().len()
    );
    assert!(old.research().sources().iter().all(|s| s.job_id() != added));
    assert_eq!(
        next.unwrap_err().code(),
        "context_conflict",
        "a fresh scan must reject the physical same-root corruption"
    );
    let rejected = sqlx::query("SELECT lock_validation_history($1)")
        .bind(old.research().snapshot_revision())
        .execute(pool)
        .await
        .unwrap_err();
    assert_eq!(
        rejected.as_database_error().unwrap().code().as_deref(),
        Some("40001")
    );
    let fresh = reader
        .validation_source_history(query(scopes), &|| Ok(()))
        .await
        .unwrap();
    assert!(fresh.research().snapshot_revision() > old.research().snapshot_revision());
    assert!(
        fresh
            .research()
            .sources()
            .iter()
            .any(|s| s.job_id() == added)
    );
    assert_inventory(pool, &fresh).await;
    println!(
        "source history: commit and same-root damage between sections stay outside the original RR; fresh damage and stale revision rejected"
    );
}

async fn interrupted(
    pool: &PgPool,
    one: &PgPool,
    reader: &PgStore,
    scopes: &ValidationRegistrationScopes,
) {
    for (relation, cancel) in [
        ("validation_preparation", true),
        ("validation_preparation", false),
        ("comparison_input", true),
        ("comparison_input", false),
    ] {
        let pid: i32 = sqlx::query_scalar("SELECT pg_backend_pid()")
            .fetch_one(one)
            .await
            .unwrap();
        let mut lock = pool.begin().await.unwrap();
        sqlx::query(match relation {
            "validation_preparation" => {
                "LOCK TABLE validation_preparation IN ACCESS EXCLUSIVE MODE"
            }
            _ => "LOCK TABLE comparison_input IN ACCESS EXCLUSIVE MODE",
        })
        .execute(&mut *lock)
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
        let wait = async {
            relation_blocked(pool, pid, relation).await;
            if cancel {
                stop.store(true, Ordering::SeqCst);
            }
        };
        let (result, ()) = tokio::join!(reader.validation_source_history(q, &check), wait);
        assert_eq!(result.unwrap_err().code(), "work_timeout");
        lock.rollback().await.unwrap();
        // The one-connection pool must be released, with no transaction left active.
        let readonly: String = sqlx::query_scalar("SHOW default_transaction_read_only")
            .fetch_one(one)
            .await
            .unwrap();
        assert_eq!(readonly, "on");
    }
    reader
        .validation_source_history(query(scopes), &|| Ok(()))
        .await
        .unwrap();
    println!(
        "source history: exact shared byte/visit limits and cancellation/deadline in parent restoration and the comparison section reject the entire read; single read-only connection recovered"
    );
}

async fn parent_snapshot(
    pool: &PgPool,
    one: &PgPool,
    reader: &PgStore,
    scopes: &ValidationRegistrationScopes,
    base: &ValidationSourceHistory,
) {
    let saved: Value =
        sqlx::query_scalar("SELECT content FROM validation_preparation WHERE job_id=$1")
            .bind(scopes.protocol_id())
            .fetch_one(pool)
            .await
            .unwrap();
    let pid: i32 = sqlx::query_scalar("SELECT pg_backend_pid()")
        .fetch_one(one)
        .await
        .unwrap();
    let mut writer = pool.begin().await.unwrap();
    sqlx::query("LOCK TABLE validation_preparation IN ACCESS EXCLUSIVE MODE")
        .execute(&mut *writer)
        .await
        .unwrap();
    let change = async {
        // The revision/clock query established the snapshot, but the complete
        // parent body has not yet been read. A separate registration transaction
        // would see the later damaged body or need another pool connection.
        relation_blocked(pool, pid, "validation_preparation").await;
        sqlx::query("SET LOCAL session_replication_role=replica")
            .execute(&mut *writer)
            .await
            .unwrap();
        sqlx::query("UPDATE validation_preparation SET content=content||'{\"unexpected\":true}'::jsonb WHERE job_id=$1")
            .bind(scopes.protocol_id()).execute(&mut *writer).await.unwrap();
        writer.commit().await.unwrap();
    };
    let (old, ()) = tokio::join!(
        reader.validation_source_history(query(scopes), &|| Ok(())),
        change
    );
    let fresh = reader
        .validation_source_history(query(scopes), &|| Ok(()))
        .await;
    let mut restore = pool.begin().await.unwrap();
    sqlx::query("SET LOCAL session_replication_role=replica")
        .execute(&mut *restore)
        .await
        .unwrap();
    sqlx::query("UPDATE validation_preparation SET content=$2 WHERE job_id=$1")
        .bind(scopes.protocol_id())
        .bind(saved)
        .execute(&mut *restore)
        .await
        .unwrap();
    restore.commit().await.unwrap();
    let old = old.expect("parent restoration left the original source-history snapshot");
    assert_eq!(
        old.research().snapshot_revision(),
        base.research().snapshot_revision()
    );
    assert_eq!(
        old.research().sources().len(),
        base.research().sources().len()
    );
    assert_eq!(
        old.comparisons().sources().len(),
        base.comparisons().sources().len()
    );
    assert!(fresh.is_err(), "fresh history accepted damaged parent body");
    assert_eq!(fresh.unwrap_err().code(), "context_conflict");
    assert_inventory(pool, &old).await;
    println!(
        "source history parent: actual complete restoration shares the revision snapshot on one read-only connection; later same-root damage rejected by the next read"
    );
}

async fn parent_integrity(pool: &PgPool, reader: &PgStore, scopes: &ValidationRegistrationScopes) {
    // Keep the published roots and the previously prepared scopes unchanged. The
    // snapshot must still verify the actual complete parent and its physical clock.
    for (name, select, damage, restore) in [
        (
            "preparation body",
            "SELECT content FROM validation_preparation WHERE job_id=$1",
            "UPDATE validation_preparation SET content=content||'{\"unexpected\":true}'::jsonb WHERE job_id=$1",
            "UPDATE validation_preparation SET content=$2 WHERE job_id=$1",
        ),
        (
            "scenario relation",
            "SELECT declaration FROM validation_scenario WHERE job_id=$1 AND ordinal=0",
            "UPDATE validation_scenario SET declaration=declaration-'fold_id' WHERE job_id=$1 AND ordinal=0",
            "UPDATE validation_scenario SET declaration=$2 WHERE job_id=$1 AND ordinal=0",
        ),
        (
            "future preparation clock",
            "SELECT to_jsonb(recorded_at) FROM validation_preparation WHERE job_id=$1",
            "UPDATE validation_preparation SET recorded_at=clock_timestamp()+interval '1 day' WHERE job_id=$1",
            "UPDATE validation_preparation SET recorded_at=($2::jsonb#>>'{}')::timestamptz WHERE job_id=$1",
        ),
    ] {
        let saved: Value = sqlx::query_scalar(select)
            .bind(scopes.protocol_id())
            .fetch_one(pool)
            .await
            .unwrap();
        let mut tx = pool.begin().await.unwrap();
        sqlx::query("SET LOCAL session_replication_role=replica")
            .execute(&mut *tx)
            .await
            .unwrap();
        assert_eq!(
            sqlx::query(damage)
                .bind(scopes.protocol_id())
                .execute(&mut *tx)
                .await
                .unwrap()
                .rows_affected(),
            1
        );
        tx.commit().await.unwrap();
        let result = reader
            .validation_source_history(query(scopes), &|| Ok(()))
            .await;
        // Restore before checking the result, including the deliberately failing baseline.
        let mut tx = pool.begin().await.unwrap();
        sqlx::query("SET LOCAL session_replication_role=replica")
            .execute(&mut *tx)
            .await
            .unwrap();
        assert_eq!(
            sqlx::query(restore)
                .bind(scopes.protocol_id())
                .bind(saved)
                .execute(&mut *tx)
                .await
                .unwrap()
                .rows_affected(),
            1
        );
        tx.commit().await.unwrap();
        assert!(result.is_err(), "history accepted invalid parent {name}");
        assert_eq!(result.unwrap_err().code(), "context_conflict", "{name}");
    }
    println!(
        "source history parent: same-root preparation and relational corruption plus future original preparation clock rejected"
    );
}

#[sqlx::test(migrations = "./migrations")]
async fn source_history_uses_one_snapshot_and_cumulative_budget(pool: PgPool) {
    tokio::spawn(async move { Box::pin(exercise(&pool)).await })
        .await
        .unwrap();
}
async fn exercise(pool: &PgPool) {
    let (store, _, request, _) = super::super::validation_schema::ready(pool).await;
    let registration = store
        .create_validation_job(
            ValidationRegistrationRequest {
                request: &request,
                reserved_bytes: 0,
                previous_source_bytes: 0,
                previous_visits: 0,
            },
            &|| Ok(()),
        )
        .await
        .unwrap();
    let scopes = store
        .validation_registration_scopes(
            ValidationRegistrationScopeQuery {
                registration: &registration,
                reserved_bytes: 0,
                previous_source_bytes: registration.source_bytes_used(),
                previous_visits: registration.reference_visits(),
                timeout_seconds: 300,
            },
            &|| Ok(()),
        )
        .await
        .unwrap();
    drop(registration);
    let one = super::super::comparison_body_queries::readonly(pool).await;
    let reader = PgStore::for_fixtures(one.clone());
    parent_integrity(pool, &reader, &scopes).await;
    let base = reader
        .validation_source_history(query(&scopes), &|| Ok(()))
        .await
        .unwrap();
    assert_inventory(pool, &base).await;
    parent_snapshot(pool, &one, &reader, &scopes, &base).await;
    cumulative_budget(&reader, &scopes, &base).await;
    concurrent_boundary(pool, &one, &reader, &scopes, &base).await;
    drop(base);
    interrupted(pool, &one, &reader, &scopes).await;
    super::super::validation_history_complete::exercise(pool, &reader, &scopes).await;
    one.close().await;
}
