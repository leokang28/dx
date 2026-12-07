//! Source binding needs actual restored publications; reuse them across every failure boundary.
use dx::{
    application::{
        error::{AppError, Result},
        validation_evaluation_source::ValidationEvaluationSource,
        validation_release_source::ValidationReleaseSource,
        validation_sensitivity_source::ValidationSensitivitySource,
    },
    domain::{policy::content_hash, validation_rules::ValidationRules},
};
use std::sync::atomic::{AtomicUsize, Ordering};

pub(super) fn assert_source(
    source: &ValidationEvaluationSource<'_>,
    parameters: &ValidationSensitivitySource,
    other_protocol: &ValidationEvaluationSource<'_>,
    reserved: usize,
) {
    let before = content_hash(&(source.view(), parameters)).unwrap();
    let start = parameters.reference_visits();
    let run = |prefix, held, check: &(dyn Fn() -> Result<()> + Sync)| {
        ValidationReleaseSource::capture(source, parameters, prefix, held, check)
    };
    let calls = AtomicUsize::new(0);
    let actual = run(start, reserved, &|| {
        calls.fetch_add(1, Ordering::SeqCst);
        Ok(())
    })
    .unwrap();
    let checks = calls.load(Ordering::SeqCst);
    let original = source.view().original.result.as_ref().unwrap();
    // Complete original conclusion is the contract, including every capability day and reason.
    assert_eq!(actual.original(), original);
    assert_eq!(actual.research_context(), &source.view().original.context);
    assert_eq!(actual.comparison_context(), &source.view().context);
    assert_eq!(actual.source_hash(), source.content_hash());
    assert_eq!(actual.scenario_id(), source.scenario_id());
    assert_eq!(actual.manifest_hash(), parameters.evidence().manifest_hash);
    assert_eq!(actual.sensitivity_hash(), parameters.content_hash());
    let content = &actual.original().content;
    assert_eq!(content.counts, source.view().original.counts);
    assert_eq!(content.capabilities, source.view().original.capabilities);
    assert_eq!(content.dependencies, source.view().original.dependencies);
    assert_eq!(content.capabilities.baselines.len(), 7);
    assert!(
        content
            .capabilities
            .sources
            .iter()
            .all(|d| d.families.len() == 11)
    );
    assert!(!content.model_fitted);
    assert!(!content.research_eligible); // Original preparation-stage facts, never overwritten.
    assert_eq!(
        content.empty_eligible_stages,
        original.content.empty_eligible_stages
    );
    assert_eq!(content.status, original.content.status);
    assert_eq!(actual.original().available_at, original.available_at);
    let serialized = serde_json::to_string(&actual).unwrap();
    assert!(!serialized.contains("owner_token"));
    let used = actual.reference_visits() - start;
    assert!(used >= content.capabilities.sources.len() * 12 + 7);
    let held = reserved + actual.retained_bytes();
    assert_eq!(
        serialized,
        serde_json::to_string(&run(actual.reference_visits(), held, &|| Ok(())).unwrap()).unwrap()
    );
    assert_eq!(
        run(start - 1, held, &|| Ok(())).unwrap_err().code(),
        "context_conflict"
    );
    assert_ne!(source.content_hash(), other_protocol.content_hash());
    assert_eq!(
        ValidationReleaseSource::capture(
            other_protocol,
            parameters,
            start,
            held + source.retained_bytes(),
            &|| Ok(())
        )
        .unwrap_err()
        .code(),
        "context_conflict"
    );
    for stop in [0, checks / 2, checks - 1] {
        calls.store(0, Ordering::SeqCst);
        assert_eq!(
            run(start, held, &|| {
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
    let rules = ValidationRules::baseline();
    assert_eq!(
        run(rules.maximum_visits - used, held, &|| Ok(()))
            .unwrap()
            .reference_visits(),
        rules.maximum_visits
    );
    assert_eq!(
        run(rules.maximum_visits - used + 1, held, &|| Ok(()))
            .unwrap_err()
            .code(),
        "capacity_exceeded"
    );
    assert_eq!(
        run(start, usize::MAX, &|| Ok(())).unwrap_err().code(),
        "capacity_exceeded"
    );
    let (mut low, mut high) = (held, rules.maximum_frozen_bytes);
    while low + 1 < high {
        let mid = low + (high - low) / 2;
        match run(start, mid, &|| Ok(())) {
            Ok(value) => {
                assert_eq!(value.content_hash(), actual.content_hash());
                low = mid;
            }
            Err(e) => {
                assert_eq!(e.code(), "capacity_exceeded");
                high = mid;
            }
        }
    }
    assert!(run(start, low, &|| Ok(())).is_ok());
    assert_eq!(
        run(start, high, &|| Ok(())).unwrap_err().code(),
        "capacity_exceeded"
    );
    assert_eq!(before, content_hash(&(source.view(), parameters)).unwrap());
}
