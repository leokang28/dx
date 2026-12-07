//! Extend actual full/zero publications once; all negative cases reuse the same proof.
use dx::{
    application::{
        comparison_model_restoration::RestoredComparisonModels,
        error::{AppError, Result},
        validation_evaluation_source::ValidationEvaluationSource,
        validation_planning_source::ValidationPlanningSource,
        validation_rolling_labels::ValidationRollingLabelSource,
        validation_sensitivity_source::{
            ValidationSensitivitySource, registered_validation_model_rules,
        },
    },
    domain::{
        comparison_models::comparison_model_schema, policy::content_hash,
        validation_rules::ValidationRules,
    },
};
use std::sync::atomic::{AtomicUsize, Ordering};

pub(super) fn assert_source(
    source: &ValidationEvaluationSource<'_>,
    planning: &ValidationPlanningSource,
    labels: &ValidationRollingLabelSource,
    models: &RestoredComparisonModels,
    other_protocol: &ValidationEvaluationSource<'_>,
    reserved: usize,
) {
    let before = content_hash(&(source.content_hash(), source.view(), planning, labels)).unwrap();
    let start = planning.reference_visits().max(labels.reference_visits());
    let make = |visits, held, check: &(dyn Fn() -> Result<()> + Sync)| {
        ValidationSensitivitySource::capture(source, planning, labels, visits, held, check)
    };
    let calls = AtomicUsize::new(0);
    let actual = make(start, reserved, &|| {
        calls.fetch_add(1, Ordering::SeqCst);
        Ok(())
    })
    .unwrap();
    let checks = calls.load(Ordering::SeqCst);
    let evidence = actual.evidence();
    let parameters = actual.parameters();
    assert_eq!(evidence.manifest_hash, planning.manifest_hash());
    assert_eq!(evidence.source_hash, source.content_hash());
    assert_eq!(evidence.scenario_id, source.scenario_id());
    assert_eq!(evidence.planning_hash, planning.content_hash());
    assert_eq!(evidence.research, source.view().original.context);
    assert_eq!(evidence.comparison, source.view().context);
    assert_eq!(evidence.original_counts, source.view().original.counts);
    assert_eq!(evidence.models, planning.models());
    assert_eq!(evidence.models.len(), 7);
    assert_eq!(evidence.model_set_hash, models.content_hash());
    assert_eq!(
        evidence.training_hash,
        models.training().training().content_hash()
    );
    assert_eq!(evidence.labels_hash, labels.content_hash());
    assert_eq!(
        evidence.dependency_source_hash,
        labels.dependency_source_hash()
    );
    assert_eq!(evidence.projection_hash, labels.projection_hash());
    assert_eq!(evidence.preparation_hash, labels.preparation_hash());
    assert_eq!(evidence.partition_hash, labels.partition_hash());
    assert_eq!(evidence.isolation_hash, labels.isolation_hash());
    assert_eq!(evidence.dependency_hash, labels.dependency_hash());
    assert_eq!(evidence.outcomes_hash, labels.outcomes_hash());
    assert_eq!(parameters.research, source.view().original.configuration);
    assert_eq!(parameters.comparison, source.view().configuration);
    assert_eq!(
        parameters.schema,
        comparison_model_schema(
            &source.view().original.capabilities,
            &source.view().configuration.rules
        )
        .unwrap()
    );
    assert_eq!(
        actual.registered_rules(),
        &registered_validation_model_rules().unwrap()[0]
    );
    let serialized = serde_json::to_string(&actual).unwrap();
    assert!(!serialized.contains("owner_token"));
    assert_eq!(actual.starting_reference_visits(), start);
    let used = actual.reference_visits() - start;
    assert!(used >= evidence.models.len());
    let held = reserved + actual.retained_bytes();
    let again = make(actual.reference_visits(), held, &|| Ok(())).unwrap();
    assert_eq!(serialized, serde_json::to_string(&again).unwrap());
    let held = held + again.retained_bytes();
    assert_eq!(
        make(start - 1, held, &|| Ok(())).unwrap_err().code(),
        "context_conflict"
    );
    for stop in [0, checks / 2, checks - 1] {
        calls.store(0, Ordering::SeqCst);
        assert_eq!(
            make(start, held, &|| {
                if calls.fetch_add(1, Ordering::SeqCst) == stop {
                    Err(AppError::WorkTimeout)
                } else {
                    Ok(())
                }
            })
            .unwrap_err()
            .code(),
            "work_timeout"
        );
    }
    let maximum = ValidationRules::baseline().maximum_visits;
    let boundary = make(maximum - used, held, &|| Ok(())).unwrap();
    assert_eq!(boundary.reference_visits(), maximum);
    assert_eq!(boundary.content_hash(), actual.content_hash());
    let held = held + boundary.retained_bytes();
    assert_eq!(
        make(maximum - used + 1, held, &|| Ok(()))
            .unwrap_err()
            .code(),
        "capacity_exceeded"
    );
    assert_eq!(
        make(start, usize::MAX, &|| Ok(())).unwrap_err().code(),
        "capacity_exceeded"
    );
    // Locate the joint reservation edge without weakening the registered memory limit.
    let mut low = held;
    let mut high = ValidationRules::baseline().maximum_frozen_bytes;
    while low + 1 < high {
        let mid = low + (high - low) / 2;
        match make(start, mid, &|| Ok(())) {
            Ok(value) => {
                assert_eq!(value.content_hash(), actual.content_hash());
                low = mid;
            }
            Err(error) => {
                assert_eq!(error.code(), "capacity_exceeded");
                high = mid;
            }
        }
    }
    assert!(make(start, low, &|| Ok(())).is_ok());
    assert_eq!(
        make(start, high, &|| Ok(())).unwrap_err().code(),
        "capacity_exceeded"
    );
    assert_eq!(
        before,
        content_hash(&(source.content_hash(), source.view(), planning, labels)).unwrap()
    );
    super::validation_release_source::assert_source(source, &actual, other_protocol, held);
}
