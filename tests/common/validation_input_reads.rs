//! Read-port assertions share existing complete, cross-page and empty upstream fixtures.
use super::*;
use dx::{
    application::{
        comparison_queries::{ComparisonReadContext, ComparisonView},
        validation_dependencies::ValidationDependencySource,
        validation_evaluation_pages::ValidationEvaluationProgress,
        validation_input_reads::{
            ValidationInputQuery, ValidationInputReader, ValidationInputRepository,
            ValidationInputUsage,
        },
        validation_manifest::{
            ValidationModelAlternative, ValidationScenario, ValidationScenarioKind,
        },
        validation_registration::{
            ValidationRegistrationRepository, ValidationRegistrationRequest,
        },
    },
    domain::validation_rules::ValidationRules,
};
use serde_json::Value;
use std::{
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
    time::{Duration, Instant},
};

fn query(id: Uuid, context: &ComparisonReadContext) -> ValidationInputQuery<'_> {
    ValidationInputQuery {
        protocol_id: id,
        scenario_id: "main",
        comparison: context,
        reserved_bytes: 0,
        previous_source_bytes: 0,
        previous_visits: 0,
        timeout_seconds: 300,
    }
}

pub(super) async fn register(
    store: &PgStore,
    view: &ComparisonView,
    registered: bool,
) -> (Uuid, String) {
    let mut manifest = super::validation_evaluation::manifest(view, registered);
    if registered {
        let mut threshold = view.configuration.score_threshold.clone();
        threshold.threshold = if threshold.threshold == "0.6" {
            "0.7"
        } else {
            "0.6"
        }
        .into();
        manifest.scenarios.extend([
            ValidationScenario {
                scenario_id: "threshold".into(),
                fold_id: "fold".into(),
                evaluation: ValidationScenarioKind::Threshold {
                    main_scenario_id: "main".into(),
                    score_threshold: threshold,
                },
            },
            ValidationScenario {
                scenario_id: "unselected".into(),
                fold_id: "fold".into(),
                evaluation: ValidationScenarioKind::ModelVersion {
                    main_scenario_id: "main".into(),
                    alternative: ValidationModelAlternative::NoAlternativeSelected {},
                },
            },
        ]);
    }
    let mut request = super::validation_planning_inventory::protocol(&manifest);
    request.intent_key = format!("synthetic-input-port-{registered}");
    // This factory also serves pure planning tests, whose default is ten seconds.
    // Actual cross-page restoration uses the same bounded limit as the read session.
    request.retry.unit_timeout_seconds = 300;
    request.retry.progress_timeout_seconds = 360;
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
    (
        registration.job().id,
        registration.document().parent().protocol_hash().into(),
    )
}

async fn protocol_row(pool: &PgPool, id: Uuid) -> Value {
    sqlx::query_scalar("SELECT jsonb_build_object('job',to_jsonb(j),'intent',to_jsonb(i),'preparation',to_jsonb(p)) FROM m1_job j JOIN validation_intent i ON i.job_id=j.id JOIN validation_preparation p ON p.job_id=j.id WHERE j.id=$1")
        .bind(id).fetch_one(pool).await.unwrap()
}

pub(super) async fn assert_complete(pool: &PgPool, store: &PgStore, view: &ComparisonView) {
    let (id, protocol_hash) = register(store, view, false).await;
    let before = protocol_row(pool, id).await;
    let facts = super::comparison_worker::facts(pool, view.context.job_id).await;
    let expected: Vec<(Value, Value)> = sqlx::query_as(
        "SELECT i.content,p.content FROM comparison_input i JOIN comparison_prediction_batch p ON p.job_id=i.job_id AND p.input_page=i.ordinal WHERE i.job_id=$1 ORDER BY i.ordinal",
    ).bind(view.context.job_id).fetch_all(pool).await.unwrap();
    assert_eq!(expected.len(), view.plan.input_pages().len());
    let read_pool = super::comparison_body_queries::readonly(pool).await;
    let reader_store = PgStore::for_fixtures(read_pool.clone());
    let caller = 3 * serde_json::to_vec(&expected).unwrap().len()
        + 3 * serde_json::to_vec(view).unwrap().len()
        + 8192;
    let mut request = query(id, &view.context);
    request.reserved_bytes = caller;
    request.previous_source_bytes = 17;
    request.previous_visits = 19;
    let reader = reader_store
        .validation_inputs(request, &|| Ok(()))
        .await
        .unwrap();
    let actual = reader.inputs();
    if expected.is_empty() {
        super::validation_market_days::assert_range(&reader, store, 8192).await;
    }
    let mut storage = super::validation_evaluation_storage::Case::new(actual);
    assert_eq!(actual.registration().job().id, id);
    let frozen: Value =
        sqlx::query_scalar("SELECT frozen_input FROM research_intent WHERE job_id=$1")
            .bind(actual.original().research().job_id)
            .fetch_one(pool)
            .await
            .unwrap();
    assert_eq!(
        serde_json::to_value(&actual.original().research().prepared).unwrap(),
        frozen
    );
    let source = actual.source(caller, &|| reader.check()).unwrap();
    assert_eq!(&source.view().context, &view.context);
    assert_eq!(source.view().original.counts, view.original.counts);
    let dependencies =
        ValidationDependencySource::bind(&source, actual.original().research(), 0, &|| {
            reader.check()
        })
        .unwrap();
    assert_eq!(actual.dependency_hash(), dependencies.content_hash());
    let mut progress = ValidationEvaluationProgress::new(&source).unwrap();
    let mut freeze = super::validation_input_preparation::Checks::new(
        actual,
        &source,
        &dependencies,
        caller,
        &|| reader.check(),
    );
    let mut usage = reader.usage().unwrap();
    assert!(usage.source_bytes > 17 && usage.reference_visits > 19);
    for (ordinal, (input, prediction)) in expected.iter().enumerate() {
        let page = reader
            .page(
                ordinal,
                8192 + freeze.workspace() + storage.retained_bytes(),
            )
            .await
            .unwrap();
        assert_eq!(page.protocol_id(), id);
        assert_eq!(page.protocol_hash(), protocol_hash);
        assert_eq!(page.scenario_id(), "main");
        assert_eq!(page.source_index(), actual.source_index());
        assert_eq!(page.source_hash(), source.content_hash());
        assert_eq!(serde_json::to_value(page.input().frozen()).unwrap(), *input);
        assert_eq!(
            serde_json::to_value(&page.prediction().prediction).unwrap(),
            *prediction
        );
        let evaluation = progress
            .accept(
                page.input(),
                page.prediction(),
                page.publication(),
                8192 + freeze.workspace() + storage.retained_bytes(),
                &|| reader.check(),
            )
            .unwrap();
        dependencies
            .verify_page(&evaluation, page.retained_bytes(), &|| reader.check())
            .unwrap();
        let frozen = freeze.accept(&page, &evaluation, storage.retained_bytes(), &|| {
            reader.check()
        });
        storage.capture(&frozen);
        let next = reader.usage().unwrap();
        assert!(
            next.source_bytes > usage.source_bytes
                && next.reference_visits > usage.reference_visits
        );
        usage = next;
    }
    let scan = progress.finish(&|| reader.check()).unwrap();
    let complete = freeze.finish(&scan, storage.retained_bytes(), &|| reader.check());
    storage.complete(&complete);
    assert_eq!(scan.pages(), expected.len());
    assert_eq!(scan.original_counts(), &view.original.counts);
    assert_eq!(scan.model_rows(), view.original.counts.registered * 7);
    assert_eq!(scan.components(), view.original.counts.registered * 8);
    assert_eq!(
        reader.page(expected.len(), 0).await.unwrap_err().code(),
        "context_conflict"
    );
    drop(dependencies);
    drop(source);
    assert_eq!(reader.close().await.unwrap(), usage);
    let storage = storage.assert_storage(pool).await;
    storage.assert_registered_empty(pool).await;
    assert_eq!(
        sqlx::query_scalar::<_, i32>("SELECT 1")
            .fetch_one(&read_pool)
            .await
            .unwrap(),
        1
    );
    assert_eq!(read_pool.size(), 1);
    assert_eq!(protocol_row(pool, id).await, before);
    assert_eq!(
        super::comparison_worker::facts(pool, view.context.job_id).await,
        facts
    );
    read_pool.close().await;
    eprintln!(
        "validation input port: original {} samples/{} pages and all dependencies, one readonly connection; bytes={} visits={}",
        view.original.counts.registered,
        expected.len(),
        usage.source_bytes,
        usage.reference_visits
    );
    if expected.len() > 1 {
        let request = serde_json::from_value(before["intent"]["payload"].clone()).unwrap();
        super::validation_statistics_recovery::verify(pool, &request).await;
    } else if expected.is_empty() {
        super::validation_statistics_recovery::prepare_only(pool, id).await;
    }
}

pub(super) async fn assert_boundaries(pool: &PgPool, store: &PgStore, view: &ComparisonView) {
    assert_eq!(view.plan.input_pages().len(), 1);
    // A declared new-run source can be read after its actual children published. Reading
    // does not claim they executed for this parent or that Test was previously unexposed.
    let (id, _) = register(store, view, true).await;
    let one = super::comparison_body_queries::readonly(pool).await;
    let store = PgStore::for_fixtures(one.clone());
    let reader = store
        .validation_inputs(query(id, &view.context), &|| Ok(()))
        .await
        .unwrap();
    let first = reader.page(0, 0).await.unwrap();
    let after_first = reader.usage().unwrap();
    let second = reader.page(0, first.retained_bytes()).await.unwrap();
    assert_eq!(
        serde_json::to_value(first.input().frozen()).unwrap(),
        serde_json::to_value(second.input().frozen()).unwrap()
    );
    let usage = reader.usage().unwrap();
    assert!(
        usage.source_bytes > after_first.source_bytes
            && usage.reference_visits > after_first.reference_visits
    );
    assert_eq!(
        reader
            .page(0, ValidationRules::baseline().maximum_frozen_bytes)
            .await
            .unwrap_err()
            .code(),
        "capacity_exceeded"
    );
    assert_eq!(reader.usage().unwrap(), usage);
    drop(first);
    drop(second);
    reader.close().await.unwrap();
    assert_exact_budget(&store, id, &view.context, usage).await;
    // Range retries have their own cumulative read scope; preserve the original page-budget oracle.
    let range_reader = store
        .validation_inputs(query(id, &view.context), &|| Ok(()))
        .await
        .unwrap();
    let material_store = PgStore::for_fixtures(pool.clone());
    super::validation_market_days::assert_range(&range_reader, &material_store, 8192).await;
    range_reader.close().await.unwrap();
    Box::pin(assert_snapshot(pool, &store, id, &view.context)).await;
    Box::pin(assert_interruptions(pool, &one, &store, id, &view.context)).await;
    for scenario in ["unselected", "missing"] {
        let mut request = query(id, &view.context);
        request.scenario_id = scenario;
        assert_eq!(
            store
                .validation_inputs(request, &|| Ok(()))
                .await
                .err()
                .unwrap()
                .code(),
            "context_conflict"
        );
    }
    let mut threshold = query(id, &view.context);
    threshold.scenario_id = "threshold";
    let reader = store
        .validation_inputs(threshold, &|| Ok(()))
        .await
        .unwrap();
    assert_eq!(reader.inputs().source_index(), 0);
    let page = reader.page(0, 0).await.unwrap();
    assert_eq!(page.scenario_id(), "threshold");
    assert_eq!(
        page.prediction().prediction.samples().len(),
        view.original.counts.registered
    );
    reader.close().await.unwrap();
    one.close().await;
    eprintln!(
        "validation input port: actual declared source, page rereads and exact shared limits verified"
    );
}

async fn replace_input(pool: &PgPool, id: Uuid, value: &Value) {
    // Deliberate damage is confined to this synthetic fixture, and restored before asserting.
    let mut tx = pool.begin().await.unwrap();
    sqlx::query("SET LOCAL session_replication_role=replica")
        .execute(&mut *tx)
        .await
        .unwrap();
    assert_eq!(
        sqlx::query("UPDATE comparison_input SET content=$2 WHERE job_id=$1 AND ordinal=0")
            .bind(id)
            .bind(value)
            .execute(&mut *tx)
            .await
            .unwrap()
            .rows_affected(),
        1
    );
    tx.commit().await.unwrap();
}

async fn assert_snapshot(
    pool: &PgPool,
    store: &PgStore,
    id: Uuid,
    context: &ComparisonReadContext,
) {
    let saved: Value =
        sqlx::query_scalar("SELECT content FROM comparison_input WHERE job_id=$1 AND ordinal=0")
            .bind(context.job_id)
            .fetch_one(pool)
            .await
            .unwrap();
    let reader = store
        .validation_inputs(query(id, context), &|| Ok(()))
        .await
        .unwrap();
    let mut damaged = saved.clone();
    damaged["header_hash"] = Value::String("0".repeat(64));
    assert_ne!(damaged, saved);
    replace_input(pool, context.job_id, &damaged).await;
    // The page call occurs after an actual committed change, on the original read session.
    let original = reader.page(0, 0).await;
    reader.close().await.unwrap();
    let later = store
        .validation_inputs(query(id, context), &|| Ok(()))
        .await;
    replace_input(pool, context.job_id, &saved).await;
    assert_eq!(
        serde_json::to_value(original.unwrap().input().frozen()).unwrap(),
        saved
    );
    assert_eq!(later.err().unwrap().code(), "context_conflict");
    let mut incomplete = context.clone();
    incomplete.through_units -= 1;
    assert_eq!(
        store
            .validation_inputs(query(id, &incomplete), &|| Ok(()))
            .await
            .err()
            .unwrap()
            .code(),
        "context_conflict"
    );
    eprintln!(
        "validation input port: one snapshot across page calls; later same-root damage and incomplete publication rejected"
    );
}

fn cancelled() -> dx::application::error::AppError {
    dx::domain::error::DomainError::new("cancelled", "synthetic_input_port", "cancelled").into()
}

async fn assert_interruptions(
    pool: &PgPool,
    one: &PgPool,
    store: &PgStore,
    id: Uuid,
    context: &ComparisonReadContext,
) {
    let stop = AtomicBool::new(false);
    let check = || {
        if stop.load(Ordering::SeqCst) {
            Err(cancelled())
        } else {
            Ok(())
        }
    };
    let began = Instant::now();
    let mut request = query(id, context);
    request.timeout_seconds = 30;
    let reader = store.validation_inputs(request, &check).await.unwrap();
    drop(reader.page(0, 0).await.unwrap());
    let used = reader.usage().unwrap();
    stop.store(true, Ordering::SeqCst);
    assert_eq!(reader.page(0, 0).await.unwrap_err().code(), "cancelled");
    assert_eq!(reader.usage().unwrap(), used);
    stop.store(false, Ordering::SeqCst);
    drop(reader.page(0, 0).await.unwrap());
    // Deliberately reach the opening deadline. A fresh per-page timeout would accept this read.
    tokio::time::sleep_until((began + Duration::from_millis(30_025)).into()).await;
    assert_eq!(reader.page(0, 0).await.unwrap_err().code(), "work_timeout");
    assert_eq!(reader.close().await.unwrap_err().code(), "work_timeout");
    let backend: i32 = sqlx::query_scalar("SELECT pg_backend_pid()")
        .fetch_one(one)
        .await
        .unwrap();
    let mut lock = pool.begin().await.unwrap();
    sqlx::query("LOCK TABLE validation_preparation IN ACCESS EXCLUSIVE MODE")
        .execute(&mut *lock)
        .await
        .unwrap();
    let flag = Arc::new(AtomicBool::new(false));
    let (owned_store, ctx, child_flag) = (store.clone(), context.clone(), flag.clone());
    let child = tokio::spawn(async move {
        let check = || {
            if child_flag.load(Ordering::SeqCst) {
                Err(cancelled())
            } else {
                Ok(())
            }
        };
        owned_store
            .validation_inputs(query(id, &ctx), &check)
            .await
            .err()
            .expect("blocked reader unexpectedly opened")
    });
    tokio::time::timeout(Duration::from_secs(3), async {
        loop {
            let waiting: bool = sqlx::query_scalar("SELECT EXISTS(SELECT 1 FROM pg_stat_activity WHERE pid=$1 AND datname=current_database() AND wait_event_type='Lock')")
                .bind(backend).fetch_one(pool).await.unwrap();
            if waiting { break; }
            assert!(!child.is_finished());
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    }).await.expect("input reader never reached actual SQL lock");
    flag.store(true, Ordering::SeqCst);
    assert_eq!(
        tokio::time::timeout(Duration::from_secs(2), child)
            .await
            .unwrap()
            .unwrap()
            .code(),
        "cancelled"
    );
    let mut timed = query(id, context);
    timed.timeout_seconds = 1;
    assert_eq!(
        store
            .validation_inputs(timed, &|| Ok(()))
            .await
            .err()
            .unwrap()
            .code(),
        "work_timeout"
    );
    lock.rollback().await.unwrap();
    assert_eq!(
        sqlx::query_scalar::<_, i32>("SELECT 1")
            .fetch_one(one)
            .await
            .unwrap(),
        1
    );
    for seconds in [0, 301] {
        let mut invalid = query(id, context);
        invalid.timeout_seconds = seconds;
        assert_eq!(
            store
                .validation_inputs(invalid, &|| Ok(()))
                .await
                .err()
                .unwrap()
                .code(),
            "context_conflict"
        );
    }
    eprintln!(
        "validation input port: cancellation between pages and at real SQL lock, original session deadline and connection release verified"
    );
}

pub(super) async fn assert_cancelled_partial(
    pool: &PgPool,
    store: &PgStore,
    view: &ComparisonView,
) {
    assert_eq!(
        store.m1_job(view.context.job_id).await.unwrap().state,
        "cancelled"
    );
    let facts = super::comparison_worker::facts(pool, view.context.job_id).await;
    let (id, _) = register(store, view, true).await;
    let one = super::comparison_body_queries::readonly(pool).await;
    let store = PgStore::for_fixtures(one.clone());
    assert_eq!(
        store
            .validation_inputs(query(id, &view.context), &|| Ok(()))
            .await
            .err()
            .unwrap()
            .code(),
        "context_conflict"
    );
    assert_eq!(
        super::comparison_worker::facts(pool, view.context.job_id).await,
        facts
    );
    one.close().await;
    eprintln!(
        "validation input port: cancelled partial publication stays readable by its original model API but cannot become complete evaluation input"
    );
}

async fn assert_exact_budget(
    store: &PgStore,
    id: Uuid,
    context: &ComparisonReadContext,
    used: ValidationInputUsage,
) {
    let rules = ValidationRules::baseline();
    let mut exact = query(id, context);
    exact.previous_source_bytes = rules.maximum_source_bytes - used.source_bytes;
    exact.previous_visits = rules.maximum_visits - used.reference_visits;
    let reader = store.validation_inputs(exact, &|| Ok(())).await.unwrap();
    for _ in 0..2 {
        drop(reader.page(0, 0).await.unwrap());
    }
    assert_eq!(
        reader.usage().unwrap(),
        ValidationInputUsage {
            source_bytes: rules.maximum_source_bytes,
            reference_visits: rules.maximum_visits
        }
    );
    assert_eq!(
        reader.page(0, 0).await.unwrap_err().code(),
        "capacity_exceeded"
    );
    reader.close().await.unwrap();
    for bytes in [true, false] {
        let mut short = query(id, context);
        if bytes {
            short.previous_source_bytes = rules.maximum_source_bytes - used.source_bytes + 1;
        } else {
            short.previous_visits = rules.maximum_visits - used.reference_visits + 1;
        }
        let reader = store.validation_inputs(short, &|| Ok(())).await.unwrap();
        drop(reader.page(0, 0).await.unwrap());
        assert_eq!(
            reader.page(0, 0).await.unwrap_err().code(),
            "capacity_exceeded"
        );
        drop(reader);
    }
}
