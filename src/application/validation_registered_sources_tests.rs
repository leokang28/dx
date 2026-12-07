use super::*;
use crate::{
    application::{
        validation_protocol::VALIDATION_PROTOCOL_VERSION,
        validation_release_binding::tests::fixture as declarations,
    },
    domain::replay::RetryPolicy,
};
use std::sync::atomic::{AtomicUsize, Ordering};

fn fixture() -> ValidationProtocolRequest {
    let (release, mut manifest, hypotheses) = declarations();
    for scenario in &mut manifest.scenarios {
        let source = match &mut scenario.evaluation {
            ValidationScenarioKind::Main { source }
            | ValidationScenarioKind::TrainingWindow { source, .. } => Some(source.as_mut()),
            _ => None,
        };
        if let Some(ValidationSourceSelection::RegisteredRun {
            research_build_fingerprint,
            comparison_build_fingerprint,
            ..
        }) = source
        {
            *research_build_fingerprint = crate::BUILD_FINGERPRINT.into();
            *comparison_build_fingerprint = crate::BUILD_FINGERPRINT.into();
        }
    }
    ValidationProtocolRequest {
        intent_key: "synthetic-registration-source-check".into(),
        protocol_version: VALIDATION_PROTOCOL_VERSION.into(),
        manifest,
        hypotheses,
        release,
        random_seed: "0123456789abcdef".into(),
        rules: ValidationRules::baseline(),
        retry: RetryPolicy::default(),
    }
}
fn query(request: &ValidationProtocolRequest) -> ValidationRegisteredSourceQuery<'_> {
    ValidationRegisteredSourceQuery {
        request,
        reserved_bytes: 0,
        previous_source_bytes: 0,
        previous_visits: 0,
    }
}

#[test]
fn complete_source_layout_keeps_original_choices_but_cannot_finish_without_actual_sources() {
    let request = fixture();
    let before = serde_json::to_vec(&request).unwrap();
    let p = RegisteredSourceBuilder::new(&query(&request), &|| Ok(())).unwrap();
    assert_eq!(p.len(), 3);
    assert_eq!(p.out.parent.total_stages(), 4);
    assert_eq!(p.out.parent.scenarios().len(), 5);
    assert_eq!(p.out.request, request.normalized().unwrap());
    assert!(matches!(
        p.out.parent.scenarios()[1].binding,
        Binding::ReusedMain { source_index: 0 }
    ));
    assert!(matches!(
        p.out.parent.scenarios()[3].binding,
        Binding::NoAlternativeSelected
    ));
    assert_eq!(
        p.research(0).unwrap().partitions,
        request.manifest.folds[0].partitions
    );
    assert!(p.research(3).is_err());
    assert!(p.finish(&|| Ok(())).is_err());
    assert_eq!(serde_json::to_vec(&request).unwrap(), before);
}

#[test]
fn undeployed_child_build_and_retrospective_selection_are_not_executable_new_sources() {
    let request = fixture();
    for field in ["research_build_fingerprint", "comparison_build_fingerprint"] {
        let mut json = serde_json::to_value(&request).unwrap();
        json["manifest"]["scenarios"][0]["evaluation"]["source"][field] =
            serde_json::json!("a".repeat(64));
        let wrong = serde_json::from_value(json).unwrap();
        assert!(RegisteredSourceBuilder::new(&query(&wrong), &|| Ok(())).is_err());
    }
    let mut review = request;
    for (i, s) in review.manifest.scenarios.iter_mut().enumerate() {
        if let ValidationScenarioKind::Main { source }
        | ValidationScenarioKind::TrainingWindow { source, .. } = &mut s.evaluation
        {
            **source = crate::application::validation_manifest::tests::original(i as u128 + 1);
        }
    }
    review.validate().unwrap();
    assert!(RegisteredSourceBuilder::new(&query(&review), &|| Ok(())).is_err());
}

#[test]
fn physical_and_alias_counts_keep_each_independent_limit_and_do_not_drop_empty_sources() {
    assert_eq!(candidates(0, 0, 65536, 4).unwrap(), (65536, 262144));
    assert!(candidates(0, 0, 65536, 5).is_err());
    assert!(candidates(262144, 0, 1, 1).is_err());
    assert!(candidates(0, 262144, 1, 1).is_err());
    assert!(candidates(0, 0, 65537, 1).is_err());
    assert!(candidates(0, 0, 2, usize::MAX).is_err());
    assert!(candidates(0, 0, 0, 0).is_err());
    assert_eq!(candidates(37, 42, 0, 3).unwrap(), (37, 42));
    assert_eq!(
        candidates(196608, 196608, 65536, 1).unwrap(),
        (262144, 262144)
    );
}

#[test]
fn caller_storage_source_bytes_and_visits_are_not_reset_by_a_new_preparation() {
    let request = fixture();
    let q = query(&request);
    let original = RegisteredSourceBuilder::new(&q, &|| Ok(())).unwrap();
    let mut q = query(&request);
    q.reserved_bytes = 12_000;
    q.previous_source_bytes = 31;
    q.previous_visits = 19;
    let p = RegisteredSourceBuilder::new(&q, &|| Ok(())).unwrap();
    assert_eq!(
        p.read_allowance().unwrap() + 4000,
        original.read_allowance().unwrap()
    );
    assert_eq!(
        p.source_bytes_remaining() + 31,
        request.rules.maximum_source_bytes
    );
    assert_eq!(p.out.reference_visits, original.out.reference_visits + 19);
    for (reserved, bytes, visits) in [
        (usize::MAX, 0, 0),
        (0, usize::MAX, 0),
        (0, 0, usize::MAX),
        (request.rules.maximum_frozen_bytes, 0, 0),
    ] {
        let mut q = query(&request);
        q.reserved_bytes = reserved;
        q.previous_source_bytes = bytes;
        q.previous_visits = visits;
        assert!(RegisteredSourceBuilder::new(&q, &|| Ok(())).is_err());
    }
}

#[test]
fn cancellation_during_normalization_and_parent_construction_returns_no_preparation() {
    let request = fixture();
    let calls = AtomicUsize::new(0);
    RegisteredSourceBuilder::new(&query(&request), &|| {
        calls.fetch_add(1, Ordering::SeqCst);
        Ok(())
    })
    .unwrap();
    let total = calls.load(Ordering::SeqCst);
    assert!(total > 4);
    for stop in [1, total / 2, total] {
        let calls = AtomicUsize::new(0);
        let result = RegisteredSourceBuilder::new(&query(&request), &|| {
            if calls.fetch_add(1, Ordering::SeqCst) + 1 >= stop {
                Err(crate::domain::error::DomainError::new(
                    "cancelled",
                    "synthetic_check",
                    "cancelled",
                )
                .into())
            } else {
                Ok(())
            }
        });
        assert_eq!(result.err().unwrap().code(), "cancelled");
    }
}
