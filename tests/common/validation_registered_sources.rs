//! Reuse the two actual source-index fixtures; do not rebuild upstream for each registration check.
use super::*;
use dx::application::{
    error::AppError,
    research_source_index::ResearchSourceIndex,
    validation_manifest::{
        ValidationManifest, ValidationModelAlternative, ValidationScenario, ValidationScenarioKind,
    },
    validation_protocol::ValidationProtocolRequest,
    validation_registered_sources::{
        ValidationRegisteredSourceQuery, ValidationRegisteredSourceRepository,
    },
    validation_sources::{ValidationComparisonTemplate, ValidationSourceSelection},
};
use dx::domain::{
    comparison_rules::{ComparisonRules, ComparisonThreshold},
    research_request::{ResearchComparison, ResearchRunRequest},
    validation_scope::{ValidationComponent, ValidationFold},
};
use std::sync::{
    Arc,
    atomic::{AtomicBool, Ordering},
};
use std::time::Duration;

pub(super) fn protocol(research: &ResearchRunRequest) -> ValidationProtocolRequest {
    let source = |mut r: ResearchRunRequest, key: &str| {
        r.intent_key = format!("synthetic-registration-source-{key}");
        ValidationSourceSelection::RegisteredRun {
            research: Box::new(r),
            research_build_fingerprint: dx::BUILD_FINGERPRINT.into(),
            comparison: Box::new(ValidationComparisonTemplate {
                intent_key: format!("synthetic-registration-comparison-{key}"),
                score_threshold: ComparisonThreshold {
                    comparison: ResearchComparison::Ge,
                    threshold: "0.5".into(),
                },
                outcome_event: None,
                rules: ComparisonRules::baseline(),
                retry: Default::default(),
            }),
            comparison_build_fingerprint: dx::BUILD_FINGERPRINT.into(),
        }
    };
    let mut window = research.clone();
    window.partitions.train.start -= chrono::Duration::days(1);
    let manifest = ValidationManifest {
        target: research.target.clone(),
        track: research.track,
        components: ValidationComponent::ALL,
        folds: vec![ValidationFold {
            fold_id: "fold".into(),
            partitions: research.partitions.clone(),
        }],
        final_holdout_fold_id: "fold".into(),
        scenarios: vec![
            ValidationScenario {
                scenario_id: "main".into(),
                fold_id: "fold".into(),
                evaluation: ValidationScenarioKind::Main {
                    source: Box::new(source(research.clone(), "main")),
                },
            },
            ValidationScenario {
                scenario_id: "threshold".into(),
                fold_id: "fold".into(),
                evaluation: ValidationScenarioKind::Threshold {
                    main_scenario_id: "main".into(),
                    score_threshold: ComparisonThreshold {
                        comparison: ResearchComparison::Ge,
                        threshold: "0.6".into(),
                    },
                },
            },
            ValidationScenario {
                scenario_id: "window".into(),
                fold_id: "fold".into(),
                evaluation: ValidationScenarioKind::TrainingWindow {
                    main_scenario_id: "main".into(),
                    partitions: window.partitions.clone(),
                    source: Box::new(source(window, "window")),
                },
            },
            ValidationScenario {
                scenario_id: "alternative".into(),
                fold_id: "fold".into(),
                evaluation: ValidationScenarioKind::ModelVersion {
                    main_scenario_id: "main".into(),
                    alternative: ValidationModelAlternative::NoAlternativeSelected {},
                },
            },
        ],
    };
    let mut request = super::validation_planning_inventory::protocol(&manifest);
    request.retry.unit_timeout_seconds = 300;
    request.retry.progress_timeout_seconds = 360;
    request.retry.total_timeout_seconds = 86400;
    request.normalized().unwrap()
}
fn query(request: &ValidationProtocolRequest) -> ValidationRegisteredSourceQuery<'_> {
    ValidationRegisteredSourceQuery {
        request,
        reserved_bytes: 0,
        previous_source_bytes: 0,
        previous_visits: 0,
    }
}
pub(super) async fn assert_complete(
    pool: &PgPool,
    reader: &PgStore,
    read_pool: &PgPool,
    research: &ResearchRunRequest,
    original: &ResearchSourceIndex,
) {
    let request = protocol(research);
    let input = serde_json::to_vec(&request).unwrap();
    let before = super::research_registration::old_products(pool).await;
    let jobs: i64 = sqlx::query_scalar("SELECT count(*) FROM m1_job")
        .fetch_one(pool)
        .await
        .unwrap();
    let result = reader
        .validation_registered_sources(query(&request), &|| Ok(()))
        .await
        .unwrap();
    assert_eq!(result.sources().len(), 2);
    assert_eq!(result.parent().total_stages(), 3);
    assert_eq!(result.parent().scenarios().len(), 4);
    assert_eq!(result.sources()[0].scenario_id(), "main");
    assert_eq!(result.sources()[1].scenario_id(), "window");
    assert_eq!(result.sources()[0].source_index(), 0);
    assert_eq!(result.sources()[1].source_index(), 1);
    assert_eq!(
        result.sources()[0].source_index_hash(),
        original.content_hash
    );
    assert_eq!(
        result.sources()[0].first_manifest_id(),
        original.day_sources[0].input_manifest_id
    );
    assert_eq!(result.sources()[0].candidates(), &original.counts);
    assert_eq!(
        serde_json::to_vec(result.sources()[0].capabilities()).unwrap(),
        serde_json::to_vec(&original.capabilities).unwrap()
    );
    assert!(result.sources()[0].capabilities().matrix.limited_scope);
    assert!(!result.sources()[0].capabilities().matrix.research_eligible);
    assert_eq!(
        result.observed_physical_candidates(),
        2 * original.counts.registered_samples
    );
    assert_eq!(
        result.observed_scenario_candidates(),
        3 * original.counts.registered_samples
    );
    assert!(result.source_bytes_used() > 0);
    assert!(result.reference_visits() > result.parent().reference_visits());
    assert!(result.retained_bytes() > 0);
    let mut exact = query(&request);
    exact.previous_source_bytes = request.rules.maximum_source_bytes - result.source_bytes_used();
    exact.previous_visits = 17;
    let repeated = reader
        .validation_registered_sources(exact, &|| Ok(()))
        .await
        .unwrap();
    assert_eq!(result.content_hash(), repeated.content_hash());
    assert_eq!(
        serde_json::to_vec(&result).unwrap(),
        serde_json::to_vec(&repeated).unwrap()
    );
    assert_eq!(
        repeated.source_bytes_used(),
        request.rules.maximum_source_bytes
    );
    assert_eq!(repeated.reference_visits(), result.reference_visits() + 17);
    let mut short = query(&request);
    short.previous_source_bytes =
        request.rules.maximum_source_bytes - result.source_bytes_used() + 1;
    assert_eq!(
        reader
            .validation_registered_sources(short, &|| Ok(()))
            .await
            .unwrap_err()
            .code(),
        "capacity_exceeded"
    );
    assert_interrupted(pool, reader, read_pool, &request).await;
    let mut wrong = request.clone();
    if let ValidationScenarioKind::TrainingWindow { source, .. } =
        &mut wrong.manifest.scenarios[2].evaluation
        && let ValidationSourceSelection::RegisteredRun { research, .. } = source.as_mut()
    {
        research.histories[0].prefix_hash = "a".repeat(64);
    }
    assert!(
        reader
            .validation_registered_sources(query(&wrong), &|| Ok(()))
            .await
            .is_err()
    );
    assert_eq!(serde_json::to_vec(&request).unwrap(), input);
    assert_eq!(
        super::research_registration::old_products(pool).await,
        before
    );
    assert_eq!(
        sqlx::query_scalar::<_, i64>("SELECT count(*) FROM m1_job")
            .fetch_one(pool)
            .await
            .unwrap(),
        jobs
    );
    assert_eq!(
        sqlx::query_scalar::<_, i64>("SELECT count(*) FROM validation_intent")
            .fetch_one(pool)
            .await
            .unwrap(),
        0
    );
    eprintln!(
        "registered-source preflight: {} original candidates, {} physical / {} logical, {} shared source bytes; readonly single connection, exact/short budget and cancellation checked",
        original.counts.registered_samples,
        result.observed_physical_candidates(),
        result.observed_scenario_candidates(),
        result.source_bytes_used()
    );
}
pub(super) async fn assert_corrupt(store: &PgStore, research: &ResearchRunRequest) {
    let request = protocol(research);
    assert!(
        store
            .validation_registered_sources(query(&request), &|| Ok(()))
            .await
            .is_err()
    );
}

async fn assert_interrupted(
    pool: &PgPool,
    reader: &PgStore,
    read_pool: &PgPool,
    request: &ValidationProtocolRequest,
) {
    let backend: i32 = sqlx::query_scalar("SELECT pg_backend_pid()")
        .fetch_one(read_pool)
        .await
        .unwrap();
    let mut lock = pool.begin().await.unwrap();
    sqlx::query("LOCK TABLE m1_job IN ACCESS EXCLUSIVE MODE")
        .execute(&mut *lock)
        .await
        .unwrap();
    let cancelled = Arc::new(AtomicBool::new(false));
    let (store, request_copy, flag) = (reader.clone(), request.clone(), cancelled.clone());
    let child = tokio::spawn(async move {
        store
            .validation_registered_sources(query(&request_copy), &|| {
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
    tokio::time::timeout(Duration::from_secs(2),async {
        loop {
            let waiting:bool=sqlx::query_scalar("SELECT EXISTS(SELECT 1 FROM pg_stat_activity WHERE pid=$1 AND datname=current_database() AND wait_event_type='Lock')")
                .bind(backend).fetch_one(pool).await.unwrap();
            if waiting {break;}
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    }).await.expect("source reader did not reach the actual database wait");
    cancelled.store(true, Ordering::SeqCst);
    let error = tokio::time::timeout(Duration::from_secs(2), child)
        .await
        .unwrap()
        .unwrap()
        .unwrap_err();
    assert_eq!(error.code(), "cancelled");
    let mut timed = request.clone();
    timed.retry.unit_timeout_seconds = 1;
    assert!(matches!(
        reader
            .validation_registered_sources(query(&timed), &|| Ok(()))
            .await,
        Err(AppError::WorkTimeout)
    ));
    lock.rollback().await.unwrap();
    assert_eq!(
        sqlx::query_scalar::<_, i32>("SELECT 1")
            .fetch_one(read_pool)
            .await
            .unwrap(),
        1
    );
}
