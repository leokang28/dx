//! Consume the existing two actual pages and zero-source fixture, without new SQLx setup.
use dx::{
    application::{
        comparison_queries::ComparisonView,
        error::AppError,
        validation_evaluation_pages::ValidationEvaluationPage,
        validation_evaluation_source::ValidationEvaluationSource,
        validation_manifest::{ValidationManifest, ValidationScenario, ValidationScenarioKind},
        validation_threshold::ValidationThresholdSource,
    },
    domain::{
        comparison_trigger::ComparisonTriggerState, validation_rules::ValidationRules,
        validation_scope::ValidationComponent,
    },
};
use std::sync::atomic::{AtomicUsize, Ordering};

pub(super) fn manifest(view: &ComparisonView) -> ValidationManifest {
    let mut m = super::validation_evaluation::manifest(view, false);
    let mut cutoff = view.configuration.score_threshold.clone();
    cutoff.threshold = if cutoff.value().unwrap().is_zero() {
        "1"
    } else {
        "0"
    }
    .into();
    m.scenarios.push(ValidationScenario {
        scenario_id: "threshold".into(),
        fold_id: "fold".into(),
        evaluation: ValidationScenarioKind::Threshold {
            main_scenario_id: "main".into(),
            score_threshold: cutoff,
        },
    });
    m
}

pub(super) fn assert_source<'s, 'a>(
    declaration: &ValidationManifest,
    main: &'s ValidationEvaluationSource<'a>,
    other: &ValidationEvaluationSource<'_>,
    reserved: usize,
) -> ValidationThresholdSource<'s, 'a> {
    let calls = AtomicUsize::new(0);
    let result =
        ValidationThresholdSource::bind(declaration, "threshold", main, 7, reserved, &|| {
            calls.fetch_add(1, Ordering::SeqCst);
            Ok(())
        })
        .unwrap();
    assert!(std::ptr::eq(result.main(), main));
    assert_eq!(result.scenario_id(), "threshold");
    assert_eq!(
        result.rule().policy().target(),
        &main.view().original.configuration.target
    );
    assert_eq!(
        result.rule().policy().outcome_event(),
        main.view().configuration.outcome_event.as_ref()
    );
    assert_ne!(
        result.rule().policy().content_hash(),
        result.rule().original_policy().content_hash()
    );
    let repeat = ValidationThresholdSource::bind(
        declaration,
        "threshold",
        main,
        100,
        reserved + result.retained_bytes(),
        &|| Ok(()),
    )
    .unwrap();
    assert_eq!(repeat.content_hash(), result.content_hash());
    assert_eq!(repeat.rule().content_hash(), result.rule().content_hash());
    drop(repeat);
    for name in ["main", "missing"] {
        assert!(
            ValidationThresholdSource::bind(declaration, name, main, 0, reserved, &|| Ok(()))
                .is_err()
        );
    }
    assert_eq!(
        ValidationThresholdSource::bind(declaration, "threshold", other, 0, reserved, &|| Ok(()))
            .err()
            .unwrap()
            .code(),
        "context_conflict"
    );
    let mut changed = declaration.clone();
    let ValidationScenarioKind::Threshold {
        score_threshold, ..
    } = &mut changed.scenarios[1].evaluation
    else {
        panic!("threshold")
    };
    score_threshold.threshold = "0.1234567890123456789012345678".into();
    assert!(
        ValidationThresholdSource::bind(&changed, "threshold", main, 0, reserved, &|| Ok(()))
            .is_err()
    );
    assert_eq!(
        ValidationThresholdSource::bind(declaration, "threshold", main, 0, usize::MAX, &|| Ok(()))
            .err()
            .unwrap()
            .code(),
        "capacity_exceeded"
    );
    assert_eq!(
        ValidationThresholdSource::bind(
            declaration,
            "threshold",
            main,
            ValidationRules::baseline().maximum_visits,
            reserved,
            &|| Ok(())
        )
        .err()
        .unwrap()
        .code(),
        "capacity_exceeded"
    );
    let last = calls.load(Ordering::SeqCst) - 1;
    calls.store(0, Ordering::SeqCst);
    assert_eq!(
        ValidationThresholdSource::bind(
            declaration,
            "threshold",
            main,
            0,
            reserved + result.retained_bytes(),
            &|| {
                if calls.fetch_add(1, Ordering::SeqCst) == last {
                    Err(AppError::WorkTimeout)
                } else {
                    Ok(())
                }
            }
        )
        .err()
        .unwrap()
        .code(),
        "work_timeout"
    );
    result
}

pub(super) fn assert_page(
    source: &ValidationThresholdSource<'_, '_>,
    page: &ValidationEvaluationPage,
    other: &ValidationEvaluationPage,
    previous_visits: usize,
    reserved: usize,
) -> usize {
    let before = serde_json::to_vec(page).unwrap();
    let calls = AtomicUsize::new(0);
    let result = source
        .project(page, previous_visits, reserved, &|| {
            calls.fetch_add(1, Ordering::SeqCst);
            Ok(())
        })
        .unwrap();
    let count = calls.load(Ordering::SeqCst);
    assert_eq!(result.source_hash(), source.content_hash());
    assert_eq!(result.original_source_hash(), page.source_hash());
    assert_eq!(result.original_page_hash(), page.content_hash());
    assert_eq!(result.ordinal(), page.ordinal());
    assert_eq!(result.rule_hash(), source.rule().content_hash());
    assert_eq!(result.rows().len(), page.rows().len());
    assert_eq!(result.starting_reference_visits(), previous_visits);
    assert!(result.reference_visits() > previous_visits);
    for (derived, original) in result.rows().iter().zip(page.rows()) {
        assert!(std::ptr::eq(derived.original(), original));
        for c in ValidationComponent::ALL {
            let actual = derived.component(c);
            let old = original.component(c);
            assert!(std::ptr::eq(actual.original().score(), old.score()));
            assert!(std::ptr::eq(actual.original().model(), old.model()));
            assert_eq!(
                actual.state(),
                match old.score().score.as_deref() {
                    Some(v) if source.rule().policy().score_threshold().matches(v).unwrap() =>
                        ComparisonTriggerState::Triggered,
                    Some(_) => ComparisonTriggerState::NotTriggered,
                    None => ComparisonTriggerState::Unknown,
                }
            );
        }
    }
    let again = source
        .project(
            page,
            result.reference_visits(),
            reserved + result.retained_bytes(),
            &|| Ok(()),
        )
        .unwrap();
    assert_eq!(
        serde_json::to_vec(&result).unwrap(),
        serde_json::to_vec(&again).unwrap()
    );
    drop(again);
    assert_eq!(
        source
            .project(other, previous_visits, reserved, &|| Ok(()))
            .unwrap_err()
            .code(),
        "context_conflict"
    );
    assert!(
        source
            .project(page, source.reference_visits() - 1, reserved, &|| Ok(()))
            .is_err()
    );
    for (visits, space) in [
        (previous_visits, usize::MAX),
        (ValidationRules::baseline().maximum_visits, reserved),
    ] {
        assert_eq!(
            source
                .project(page, visits, space, &|| Ok(()))
                .unwrap_err()
                .code(),
            "capacity_exceeded"
        );
    }
    for stop in [0, count / 2, count - 1] {
        calls.store(0, Ordering::SeqCst);
        assert_eq!(
            source
                .project(
                    page,
                    previous_visits,
                    reserved + result.retained_bytes(),
                    &|| {
                        if calls.fetch_add(1, Ordering::SeqCst) == stop {
                            Err(AppError::WorkTimeout)
                        } else {
                            Ok(())
                        }
                    }
                )
                .unwrap_err()
                .code(),
            "work_timeout"
        );
    }
    assert_eq!(serde_json::to_vec(page).unwrap(), before);
    result.reference_visits()
}
