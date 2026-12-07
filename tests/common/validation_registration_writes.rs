//! Actual atomic writes, using the existing full upstream fixture once per source mode.
use super::*;
use dx::application::{
    error::AppError,
    validation_protocol::ValidationProtocolRequest,
    validation_registration::{
        ValidationRegistration, ValidationRegistrationRepository, ValidationRegistrationRequest,
    },
};
use std::{collections::BTreeMap, time::Duration};

pub(super) fn renamed(
    request: &ValidationProtocolRequest,
    name: &str,
) -> ValidationProtocolRequest {
    let mut request = request.clone();
    request.intent_key = format!("synthetic-write-{name}");
    for (index, s) in request.manifest.scenarios.iter_mut().enumerate() {
        let source = match &mut s.evaluation {
            ValidationScenarioKind::Main { source }
            | ValidationScenarioKind::TrainingWindow { source, .. } => Some(source),
            ValidationScenarioKind::ModelVersion {
                alternative: ValidationModelAlternative::Selected { source },
                ..
            } => Some(source),
            _ => None,
        };
        if let Some(source) = source
            && let ValidationSourceSelection::RegisteredRun {
                research,
                comparison,
                ..
            } = source.as_mut()
        {
            research.intent_key = format!("synthetic-write-{name}-r-{index}");
            comparison.intent_key = format!("synthetic-write-{name}-c-{index}");
        }
    }
    request
}
fn query(request: &ValidationProtocolRequest) -> ValidationRegistrationRequest<'_> {
    ValidationRegistrationRequest {
        request,
        reserved_bytes: 0,
        previous_source_bytes: 0,
        previous_visits: 0,
    }
}
pub(super) async fn rows(pool: &PgPool) -> BTreeMap<&'static str, Vec<Value>> {
    let mut rows = BTreeMap::new();
    for table in [
        "m1_job",
        "m1_intent_reservation",
        "validation_intent",
        "validation_scenario",
        "validation_stage",
        "validation_child_reservation",
        "validation_preparation",
        "validation_preparation_source",
    ] {
        rows.insert(
            table,
            sqlx::query_scalar(AssertSqlSafe(format!(
                "SELECT to_jsonb(t) FROM {table} t ORDER BY to_jsonb(t)::text"
            )))
            .fetch_all(pool)
            .await
            .unwrap(),
        );
    }
    rows
}
fn equal(a: &ValidationRegistration, b: &ValidationRegistration) {
    assert_eq!(
        serde_json::to_value(a.job()).unwrap(),
        serde_json::to_value(b.job()).unwrap()
    );
    assert_eq!(a.document().content(), b.document().content());
    assert_eq!(a.registered_at(), b.registered_at());
    assert_eq!(a.prepared_at(), b.prepared_at());
    assert_eq!(
        serde_json::to_value(a.children()).unwrap(),
        serde_json::to_value(b.children()).unwrap()
    );
}

async fn concurrent(
    pool: &PgPool,
    stores: &[PgStore; 2],
    requests: [&ValidationProtocolRequest; 2],
) -> [dx::application::error::Result<ValidationRegistration>; 2] {
    let mut lock = pool.begin().await.unwrap();
    sqlx::query("LOCK TABLE validation_intent IN SHARE MODE")
        .execute(&mut *lock)
        .await
        .unwrap();
    let mut handles = Vec::new();
    for (store, request) in stores.iter().cloned().zip(requests) {
        let request = request.clone();
        handles.push(tokio::spawn(async move {
            store
                .create_validation_job(query(&request), &|| Ok(()))
                .await
        }));
    }
    // Force overlapping first registrations: one waits on the registration table and
    // its competitor waits on the unique intent. A sequential retry is not this proof.
    tokio::time::timeout(Duration::from_secs(30), async {
        loop {
            let waiting: i64 = sqlx::query_scalar("SELECT count(*) FROM pg_stat_activity WHERE datname=current_database() AND application_name IN ('dx-validation-write-a','dx-validation-write-b') AND wait_event_type='Lock'")
                .fetch_one(pool).await.unwrap();
            if waiting == 2 { break; }
            assert!(handles.iter().all(|h| !h.is_finished()), "writer ended before concurrent lock overlap");
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
    }).await.expect("no actual overlapping registration transactions");
    lock.rollback().await.unwrap();
    [
        handles.remove(0).await.unwrap(),
        handles.remove(0).await.unwrap(),
    ]
}

pub(super) async fn exercise(
    pool: &PgPool,
    template: &ValidationProtocolRequest,
    mode: &'static str,
) {
    // The combined SQLx fixture/harness adds substantial debug polling frames (recorded
    // in the GDB evidence). Exercise the real repository on its own default-stack task,
    // as the overlapping callers above already do, while preserving all original inputs.
    let (pool, template) = (pool.clone(), template.clone());
    tokio::spawn(async move { exercise_inner(&pool, &template, mode).await })
        .await
        .unwrap();
}

async fn exercise_inner(pool: &PgPool, template: &ValidationProtocolRequest, mode: &str) {
    let request = renamed(template, mode);
    let pools = [
        sqlx::postgres::PgPoolOptions::new()
            .max_connections(1)
            .connect_with(
                pool.connect_options()
                    .as_ref()
                    .clone()
                    .application_name("dx-validation-write-a"),
            )
            .await
            .unwrap(),
        sqlx::postgres::PgPoolOptions::new()
            .max_connections(1)
            .connect_with(
                pool.connect_options()
                    .as_ref()
                    .clone()
                    .application_name("dx-validation-write-b"),
            )
            .await
            .unwrap(),
    ];
    let stores = [
        PgStore::for_fixtures(pools[0].clone()),
        PgStore::for_fixtures(pools[1].clone()),
    ];
    let [a, b] = concurrent(pool, &stores, [&request, &request]).await;
    let (a, b) = (a.unwrap(), b.unwrap());
    equal(&a, &b);
    assert_eq!(a.document().request(), &request.normalized().unwrap());
    assert_eq!(a.job().state, "queued");
    assert_eq!(a.job().total_units, a.document().parent().total_stages());
    assert_eq!(a.children().len(), if mode == "registered" { 4 } else { 0 });
    let left = renamed(template, &format!("{mode}-different-race"));
    let mut right = left.clone();
    right.random_seed = "fedcba9876543210".into();
    let results = concurrent(pool, &stores, [&left, &right]).await;
    assert_eq!(results.iter().filter(|r| r.is_ok()).count(), 1);
    for error in results.iter().filter_map(|r| r.as_ref().err()) {
        assert_eq!(error.code(), "context_conflict");
    }
    assert_eq!(
        sqlx::query_scalar::<_, i64>("SELECT count(*) FROM m1_job WHERE intent_key=$1")
            .bind(&left.intent_key)
            .fetch_one(pool)
            .await
            .unwrap(),
        1
    );
    let stable = rows(pool).await;
    // Discard both committed responses, as a caller losing the response would do.
    let id = a.job().id;
    drop((a, b));
    let retry = stores[0]
        .create_validation_job(query(&request), &|| Ok(()))
        .await
        .unwrap();
    assert_eq!(retry.job().id, id);
    assert_eq!(
        rows(pool).await,
        stable,
        "lost-response retry added or rewrote facts"
    );
    let mut different = request.clone();
    different.random_seed = "fedcba9876543210".into();
    assert_eq!(
        stores[0]
            .create_validation_job(query(&different), &|| Ok(()))
            .await
            .unwrap_err()
            .code(),
        "context_conflict"
    );
    assert_eq!(rows(pool).await, stable);
    if mode == "registered" {
        // A different parent cannot steal the same reserved child intents; the parent,
        // global intent and every earlier write must all roll back with that failure.
        let mut conflicting = request.clone();
        conflicting.intent_key.push_str("-other");
        assert!(
            stores[0]
                .create_validation_job(query(&conflicting), &|| Ok(()))
                .await
                .is_err()
        );
        assert_eq!(
            rows(pool).await,
            stable,
            "failed child reservation left partial registration"
        );
    }
    rollback_at_last_write(pool, &stores[0], template, mode).await;
    if mode == "registered" {
        cancelled_write(pool, &stores[0], &pools[0], template).await;
    }
    for case in 0..3 {
        let fresh = renamed(template, &format!("{mode}-over-budget-{case}"));
        let mut q = query(&fresh);
        let rules = dx::domain::validation_rules::ValidationRules::baseline();
        match case {
            0 => q.reserved_bytes = rules.maximum_frozen_bytes,
            1 => q.previous_source_bytes = rules.maximum_source_bytes,
            2 => q.previous_visits = rules.maximum_visits,
            _ => unreachable!(),
        }
        assert_eq!(
            stores[0]
                .create_validation_job(q, &|| Ok(()))
                .await
                .unwrap_err()
                .code(),
            "capacity_exceeded"
        );
        assert_eq!(rows(pool).await, stable);
    }
    let state = if mode == "registered" {
        "failed"
    } else {
        "cancelled"
    };
    sqlx::query(
        "UPDATE m1_job SET state=$2,last_error='synthetic complete terminal reason' WHERE id=$1",
    )
    .bind(id)
    .bind(state)
    .execute(pool)
    .await
    .unwrap();
    let terminal = rows(pool).await;
    let restored = stores[0]
        .create_validation_job(query(&request), &|| Ok(()))
        .await
        .unwrap();
    assert_eq!(restored.job().state, state);
    assert_eq!(
        restored.job().last_error.as_deref(),
        Some("synthetic complete terminal reason")
    );
    assert_eq!(restored.document().content(), retry.document().content());
    assert_eq!(restored.registered_at(), retry.registered_at());
    assert_eq!(
        rows(pool).await,
        terminal,
        "terminal retry changed durable facts"
    );
    if mode == "registered" {
        same_algorithm_refused(pool, &stores[0], template).await;
    }
    for p in pools {
        p.close().await;
    }
    println!(
        "actual {mode} registration: overlapping transactions, complete retry, terminal state and atomic rollback verified"
    );
}

async fn same_algorithm_refused(
    pool: &PgPool,
    store: &PgStore,
    template: &ValidationProtocolRequest,
) {
    let mut selected = template.clone();
    let source = selected
        .manifest
        .scenarios
        .iter()
        .find_map(|s| match &s.evaluation {
            ValidationScenarioKind::Main { source } => Some(source.clone()),
            _ => None,
        })
        .unwrap();
    let scenario = selected
        .manifest
        .scenarios
        .iter_mut()
        .find(|s| matches!(s.evaluation, ValidationScenarioKind::ModelVersion { .. }))
        .unwrap();
    if let ValidationScenarioKind::ModelVersion { alternative, .. } = &mut scenario.evaluation {
        *alternative = ValidationModelAlternative::Selected { source };
    }
    let request = renamed(&selected, "registered-selected");
    let before = rows(pool).await;
    let error = store
        .create_validation_job(query(&request), &|| Ok(()))
        .await
        .unwrap_err();
    assert!(matches!(error, AppError::Domain(ref d)
        if d.code == "invalid_schema" && d.field == "validation_model_version"));
    // New intent keys cannot make the same algorithm an alternative version.
    // Reject the declaration without reserving a parent or any child intent.
    assert_eq!(rows(pool).await, before);
}

pub(super) async fn zero(store: &PgStore, template: &ValidationProtocolRequest) {
    // GDB identifies this actual registration under the combined zero-source fixture
    // as exceeding the default stack. Match the existing nonempty fixture isolation.
    let (store, template) = (store.clone(), template.clone());
    tokio::spawn(async move { zero_inner(&store, &template).await })
        .await
        .unwrap();
}
async fn zero_inner(store: &PgStore, template: &ValidationProtocolRequest) {
    let request = renamed(template, "zero-runtime");
    let first = store
        .create_validation_job(query(&request), &|| Ok(()))
        .await
        .unwrap();
    assert_eq!(
        first.document().content()["coverage"]["physical"]["total_samples"],
        json!(0)
    );
    assert_eq!(first.job().total_units, 2);
    assert!(first.children().is_empty());
    let again = store
        .create_validation_job(query(&request), &|| Ok(()))
        .await
        .unwrap();
    equal(&first, &again);
}

async fn cancelled_write(
    pool: &PgPool,
    store: &PgStore,
    one: &PgPool,
    template: &ValidationProtocolRequest,
) {
    use std::sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    };
    let before = rows(pool).await;
    let backend: i32 = sqlx::query_scalar("SELECT pg_backend_pid()")
        .fetch_one(one)
        .await
        .unwrap();
    let mut lock = pool.begin().await.unwrap();
    sqlx::query("LOCK TABLE validation_intent IN SHARE MODE")
        .execute(&mut *lock)
        .await
        .unwrap();
    let cancelled = Arc::new(AtomicBool::new(false));
    let (writer, flag, request) = (
        store.clone(),
        cancelled.clone(),
        renamed(template, "cancelled-write"),
    );
    let child = tokio::spawn(async move {
        writer
            .create_validation_job(query(&request), &|| {
                if flag.load(Ordering::SeqCst) {
                    Err(dx::domain::error::DomainError::new(
                        "cancelled",
                        "synthetic_check",
                        "cancelled",
                    )
                    .into())
                } else {
                    Ok(())
                }
            })
            .await
    });
    tokio::time::timeout(Duration::from_secs(30),async {
        loop {
            let waiting:bool=sqlx::query_scalar("SELECT EXISTS(SELECT 1 FROM pg_stat_activity WHERE pid=$1 AND wait_event_type='Lock')").bind(backend).fetch_one(pool).await.unwrap();
            if waiting {break;}
            assert!(!child.is_finished(),"writer ended before actual write wait");
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
    }).await.unwrap();
    cancelled.store(true, Ordering::SeqCst);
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
    sqlx::query("SELECT 1").execute(one).await.unwrap();
    assert_eq!(rows(pool).await, before);
    let mut lock = pool.begin().await.unwrap();
    sqlx::query("LOCK TABLE m1_job IN ACCESS EXCLUSIVE MODE")
        .execute(&mut *lock)
        .await
        .unwrap();
    let mut request = renamed(template, "timed-write");
    request.retry.unit_timeout_seconds = 1;
    assert!(matches!(
        store
            .create_validation_job(query(&request), &|| Ok(()))
            .await,
        Err(AppError::WorkTimeout)
    ));
    lock.rollback().await.unwrap();
    sqlx::query("SELECT 1").execute(one).await.unwrap();
    assert_eq!(rows(pool).await, before);
}

async fn rollback_at_last_write(
    pool: &PgPool,
    store: &PgStore,
    template: &ValidationProtocolRequest,
    mode: &str,
) {
    let before = rows(pool).await;
    sqlx::query("CREATE FUNCTION synthetic_reject_validation_anchor() RETURNS trigger LANGUAGE plpgsql AS $$ BEGIN RAISE EXCEPTION 'synthetic last insert failure' USING ERRCODE='23514'; END $$")
        .execute(pool).await.unwrap();
    for deferred in [false, true] {
        let statement = if deferred {
            "CREATE CONSTRAINT TRIGGER synthetic_reject_validation_anchor AFTER INSERT ON validation_preparation_source DEFERRABLE INITIALLY DEFERRED FOR EACH ROW EXECUTE FUNCTION synthetic_reject_validation_anchor()"
        } else {
            "CREATE TRIGGER synthetic_reject_validation_anchor BEFORE INSERT ON validation_preparation_source FOR EACH ROW EXECUTE FUNCTION synthetic_reject_validation_anchor()"
        };
        sqlx::query(statement).execute(pool).await.unwrap();
        let request = renamed(template, &format!("{mode}-last-write-{deferred}"));
        let error = store
            .create_validation_job(query(&request), &|| Ok(()))
            .await
            .unwrap_err();
        assert!(
            matches!(error, AppError::Storage { ref code, .. } if code=="23514"),
            "{error}"
        );
        assert_eq!(
            rows(pool).await,
            before,
            "last write / commit failure left partial registration"
        );
        sqlx::query(
            "DROP TRIGGER synthetic_reject_validation_anchor ON validation_preparation_source",
        )
        .execute(pool)
        .await
        .unwrap();
    }
    sqlx::query("DROP FUNCTION synthetic_reject_validation_anchor()")
        .execute(pool)
        .await
        .unwrap();
}
