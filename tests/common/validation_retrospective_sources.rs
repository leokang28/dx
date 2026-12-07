//! Reuse existing actual comparisons; only the independent training-window child is additional.
use super::*;
use dx::application::{
    comparison_queries::{ComparisonQueryRepository, ComparisonReadContext, ComparisonViewRequest},
    comparison_runs::ComparisonRepository,
    error::Result,
    research_runs::ResearchRepository,
    validation_comparison_original::{
        ValidationComparisonOriginal, ValidationComparisonOriginalQuery,
        ValidationComparisonOriginalRepository,
    },
    validation_manifest::{ValidationModelAlternative, ValidationScenario, ValidationScenarioKind},
    validation_protocol::ValidationProtocolRequest,
    validation_registered_sources::RegistrationSourceCheck,
    validation_retrospective_sources::{
        ValidationRetrospectiveSourceQuery, prepare_validation_retrospective_sources,
    },
    validation_sensitivity::{
        ValidationSensitivityAssessment as A, ValidationSensitivityReason as Reason,
    },
    validation_sources::ValidationSourceSelection,
};
use std::sync::Mutex;

fn query(request: &ValidationProtocolRequest) -> ValidationRetrospectiveSourceQuery<'_> {
    ValidationRetrospectiveSourceQuery {
        request,
        reserved_bytes: 0,
        previous_source_bytes: 0,
        previous_visits: 0,
    }
}
fn source(context: &ComparisonReadContext) -> Box<ValidationSourceSelection> {
    Box::new(ValidationSourceSelection::RetrospectiveReview {
        comparison: context.clone(),
    })
}

#[derive(Clone)]
struct Read {
    job_id: Uuid,
    bytes: usize,
    visits: usize,
    reserved: usize,
    timeout: u32,
}
struct Observed {
    store: PgStore,
    reads: Mutex<Vec<Read>>,
}
impl ValidationComparisonOriginalRepository for Observed {
    async fn validation_comparison_original(
        &self,
        query: ValidationComparisonOriginalQuery<'_>,
        check: RegistrationSourceCheck<'_>,
    ) -> Result<ValidationComparisonOriginal> {
        self.reads.lock().unwrap().push(Read {
            job_id: query.context.job_id,
            bytes: query.previous_source_bytes,
            visits: query.previous_visits,
            reserved: query.reserved_bytes,
            timeout: query.timeout_seconds,
        });
        self.store
            .validation_comparison_original(query, check)
            .await
    }
}

async fn window(
    store: &PgStore,
    pool: &PgPool,
    main: &ComparisonReadContext,
) -> ComparisonReadContext {
    let mut comparison = store
        .comparison_registration(main.job_id)
        .await
        .unwrap()
        .request()
        .clone();
    let mut request = store
        .research_registration(comparison.original.job_id)
        .await
        .unwrap()
        .request;
    request.intent_key = "synthetic-retrospective-window-research".into();
    request.partitions.train.start -= chrono::Duration::days(1);
    let id = store.create_research_job(&request).await.unwrap().id;
    let original = super::comparison_samples::finish(store, id).await;
    comparison.original = original.context;
    comparison.intent_key = "synthetic-retrospective-window-comparison".into();
    comparison.retry.lease_seconds = 300;
    let id = store.create_comparison_job(&comparison).await.unwrap().id;
    let (_sender, stop) = watch::channel(false);
    run_m1_worker(store, &FrozenEvidenceOnly, stop, true, Some(id))
        .await
        .unwrap();
    assert_eq!(store.m1_job(id).await.unwrap().state, "succeeded");
    store
        .comparison_view(&ComparisonViewRequest {
            job_id: id,
            read_as_of: sqlx::query_scalar("SELECT clock_timestamp()")
                .fetch_one(pool)
                .await
                .unwrap(),
            through_units: None,
        })
        .await
        .unwrap()
        .context
}

pub(super) async fn assert_protocol(
    pool: &PgPool,
    store: &PgStore,
    request: &ValidationProtocolRequest,
    main: &ComparisonReadContext,
    alternate: &ComparisonReadContext,
) {
    let window = Box::pin(window(store, pool, main)).await;
    let mut request = request.clone();
    for s in &mut request.manifest.scenarios {
        match &mut s.evaluation {
            ValidationScenarioKind::Main { source: selected } => *selected = source(main),
            ValidationScenarioKind::TrainingWindow {
                source: selected, ..
            } => *selected = source(&window),
            _ => {}
        }
    }
    request.manifest.scenarios.push(ValidationScenario {
        scenario_id: "selected".into(),
        fold_id: "fold".into(),
        evaluation: ValidationScenarioKind::ModelVersion {
            main_scenario_id: "main".into(),
            alternative: ValidationModelAlternative::Selected {
                source: source(alternate),
            },
        },
    });
    request
        .release
        .required_scenario_ids
        .push("selected".into());
    request.retry.unit_timeout_seconds = 300;
    request.retry.progress_timeout_seconds = 360;
    let request = request.normalized().unwrap();
    let before = super::research_registration::old_products(pool).await;
    let mut previous = Vec::new();
    for context in [main, &window, alternate] {
        previous.push(super::comparison_worker::facts(pool, context.job_id).await);
    }
    let read_pool = super::comparison_body_queries::readonly(pool).await;
    let reader = Observed {
        store: PgStore::new(read_pool.clone()),
        reads: Mutex::new(Vec::new()),
    };
    let prepared = prepare_validation_retrospective_sources(&reader, query(&request), &|| Ok(()))
        .await
        .unwrap();
    assert_eq!(prepared.request(), &request);
    assert_eq!(prepared.sources().len(), 3);
    assert_eq!(prepared.parent().total_stages(), 4);
    assert_eq!(prepared.scenarios().len(), 5);
    assert_eq!(prepared.coverage().actual_sources, 3);
    assert_eq!(prepared.coverage().unselected_scenarios, 1);
    let expected = [
        A::OriginalSource,
        A::ThresholdReusesOriginal,
        A::TrainingWindowChanged,
        A::NoAlternativeSelected,
        A::ModelVersionSensitivityUnavailable,
    ];
    for (s, expected) in prepared.scenarios().iter().zip(expected) {
        assert_eq!(s.assessment, expected);
    }
    assert_eq!(prepared.scenarios()[1].source_index, Some(0));
    assert_eq!(prepared.scenarios()[3].source_index, None);
    assert_eq!(prepared.scenarios()[4].source_index, Some(2));
    assert!(
        prepared.scenarios()[4]
            .reasons
            .contains(&Reason::SameRegisteredModelRules)
    );
    assert!(
        prepared.scenarios()[4]
            .reasons
            .contains(&Reason::ModelVersionSensitivityUnavailable)
    );
    let mut physical = 0;
    for (index, (s, context)) in prepared
        .sources()
        .iter()
        .zip([main, &window, alternate])
        .enumerate()
    {
        let registration = store.comparison_registration(context.job_id).await.unwrap();
        let research = store
            .research_registration(registration.request().original.job_id)
            .await
            .unwrap();
        assert_eq!(s.source_index(), index);
        assert_eq!(s.parameters().research, research.request);
        assert_eq!(&s.parameters().comparison, registration.request());
        assert_eq!(
            serde_json::to_value(s.capabilities()).unwrap(),
            serde_json::to_value(&research.prepared.source.capabilities).unwrap()
        );
        assert_eq!(s.source_index_hash(), research.prepared.source.content_hash);
        assert_eq!(
            s.first_manifest_id(),
            research.prepared.source.day_sources[0].input_manifest_id
        );
        assert_eq!(s.planning().comparison_context(), context);
        assert_eq!(
            s.planning().original_counts().registered,
            research.prepared.preparation.samples.len()
        );
        assert_eq!(s.planning().models().len(), 7);
        physical += s.planning().original_counts().registered;
    }
    assert!(physical > 0);
    assert_eq!(prepared.coverage().physical.total_samples, Some(physical));
    assert_eq!(
        prepared.coverage().logical.total_samples,
        Some(
            physical
                + prepared.sources()[0]
                    .planning()
                    .original_counts()
                    .registered
        )
    );
    let reads = reader.reads.lock().unwrap().clone();
    assert_eq!(
        reads.iter().map(|r| r.job_id).collect::<Vec<_>>(),
        vec![main.job_id, window.job_id, alternate.job_id]
    );
    assert_eq!(reads[0].bytes, 0);
    for pair in reads.windows(2) {
        assert!(
            pair[1].bytes > pair[0].bytes
                && pair[1].visits > pair[0].visits
                && pair[1].reserved > pair[0].reserved
        );
        assert!(pair[1].timeout <= pair[0].timeout);
    }
    let rules = &request.rules;
    let mut exact = query(&request);
    exact.reserved_bytes = prepared.retained_bytes();
    exact.previous_source_bytes = rules.maximum_source_bytes - prepared.source_bytes_used();
    exact.previous_visits = rules.maximum_visits - prepared.reference_visits();
    let repeat = prepare_validation_retrospective_sources(&reader, exact, &|| Ok(()))
        .await
        .unwrap();
    assert_eq!(repeat.source_bytes_used(), rules.maximum_source_bytes);
    assert_eq!(repeat.reference_visits(), rules.maximum_visits);
    assert_eq!(
        serde_json::to_vec(&prepared).unwrap(),
        serde_json::to_vec(&repeat).unwrap()
    );
    drop(repeat);
    for bytes in [true, false] {
        let mut short = query(&request);
        short.reserved_bytes = prepared.retained_bytes();
        if bytes {
            short.previous_source_bytes =
                rules.maximum_source_bytes - prepared.source_bytes_used() + 1;
        } else {
            short.previous_visits = rules.maximum_visits - prepared.reference_visits() + 1;
        }
        assert_eq!(
            prepare_validation_retrospective_sources(&reader, short, &|| Ok(()))
                .await
                .unwrap_err()
                .code(),
            "capacity_exceeded"
        );
    }
    let mut wrong = request.clone();
    wrong.manifest.folds[0].partitions.train.start -= chrono::Duration::days(2);
    wrong.validate().unwrap();
    assert_eq!(
        prepare_validation_retrospective_sources(&reader, query(&wrong), &|| Ok(()))
            .await
            .unwrap_err()
            .code(),
        "context_conflict"
    );
    // A valid fixed partial context in the second actual source cannot become a successful subset.
    let partial = reader
        .store
        .comparison_view(&ComparisonViewRequest {
            job_id: window.job_id,
            read_as_of: window.read_as_of,
            through_units: Some(window.through_units - 1),
        })
        .await
        .unwrap();
    assert!(partial.partial);
    let mut partial_request = request.clone();
    if let ValidationScenarioKind::TrainingWindow {
        source: selected, ..
    } = &mut partial_request.manifest.scenarios[2].evaluation
    {
        *selected = source(&partial.context);
    }
    partial_request.validate().unwrap();
    reader.reads.lock().unwrap().clear();
    assert!(
        prepare_validation_retrospective_sources(&reader, query(&partial_request), &|| Ok(()))
            .await
            .is_err()
    );
    assert_eq!(
        reader
            .reads
            .lock()
            .unwrap()
            .iter()
            .map(|r| r.job_id)
            .collect::<Vec<_>>(),
        vec![main.job_id, window.job_id]
    );
    reader.reads.lock().unwrap().clear();
    let error = prepare_validation_retrospective_sources(&reader, query(&request), &|| {
        if reader.reads.lock().unwrap().len() >= 2 {
            Err(dx::domain::error::DomainError::new(
                "cancelled",
                "synthetic_between_sources",
                "cancelled",
            )
            .into())
        } else {
            Ok(())
        }
    })
    .await
    .unwrap_err();
    assert_eq!(error.code(), "cancelled");
    assert_eq!(reader.reads.lock().unwrap().len(), 2);
    assert_eq!(
        super::research_registration::old_products(pool).await,
        before
    );
    for (context, facts) in [main, &window, alternate].into_iter().zip(previous) {
        assert_eq!(
            super::comparison_worker::facts(pool, context.job_id).await,
            facts
        );
    }
    let count: i64 = sqlx::query_scalar("SELECT count(*) FROM validation_intent")
        .fetch_one(pool)
        .await
        .unwrap();
    assert_eq!(count, 0);
    println!(
        "complete retrospective preparation: sources=3, scenarios=5, physical={physical}, logical={}, bytes={}, visits={}, retained={}",
        prepared.coverage().logical.total_samples.unwrap(),
        prepared.source_bytes_used(),
        prepared.reference_visits(),
        prepared.retained_bytes()
    );
    read_pool.close().await;
}

pub(super) async fn assert_empty(
    pool: &PgPool,
    view: &dx::application::comparison_queries::ComparisonView,
) {
    let mut manifest = super::validation_evaluation::manifest(view, false);
    manifest.scenarios.push(ValidationScenario {
        scenario_id: "threshold".into(),
        fold_id: "fold".into(),
        evaluation: ValidationScenarioKind::Threshold {
            main_scenario_id: "main".into(),
            score_threshold: dx::domain::comparison_rules::ComparisonThreshold {
                comparison: view.configuration.score_threshold.comparison,
                threshold: "0.6".into(),
            },
        },
    });
    manifest.scenarios.push(ValidationScenario {
        scenario_id: "unselected".into(),
        fold_id: "fold".into(),
        evaluation: ValidationScenarioKind::ModelVersion {
            main_scenario_id: "main".into(),
            alternative: ValidationModelAlternative::NoAlternativeSelected {},
        },
    });
    let request = super::validation_planning_inventory::protocol(&manifest);
    let read_pool = super::comparison_body_queries::readonly(pool).await;
    let store = PgStore::new(read_pool.clone());
    let result = prepare_validation_retrospective_sources(&store, query(&request), &|| Ok(()))
        .await
        .unwrap();
    assert_eq!(result.sources().len(), 1);
    assert_eq!(result.parent().total_stages(), 2);
    assert_eq!(result.scenarios().len(), 3);
    assert_eq!(result.coverage().physical.total_samples, Some(0));
    assert_eq!(result.coverage().logical.total_samples, Some(0));
    assert!(result.sources()[0].planning().pages().is_empty());
    assert_eq!(result.sources()[0].planning().models().len(), 7);
    assert_eq!(result.scenarios()[2].assessment, A::NoAlternativeSelected);
    super::validation_preparation_storage::assert_empty_preparation(pool, &result).await;
    read_pool.close().await;
}
