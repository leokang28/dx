use super::*;
use crate::application::{
    validation_manifest::tests::original, validation_protocol::VALIDATION_PROTOCOL_VERSION,
    validation_release_binding::tests::fixture as declarations,
};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};

fn cancelled() -> AppError {
    crate::domain::error::DomainError::new("cancelled", "synthetic_check", "cancelled").into()
}

fn fixture(review: bool) -> ValidationProtocolRequest {
    let (release, mut manifest, hypotheses) = declarations();
    if review {
        for (i, s) in manifest.scenarios.iter_mut().enumerate() {
            if let ValidationScenarioKind::Main { source }
            | ValidationScenarioKind::TrainingWindow { source, .. } = &mut s.evaluation
            {
                **source = original(i as u128 + 1);
            }
        }
    }
    ValidationProtocolRequest {
        intent_key: "synthetic-retrospective-sources".into(),
        protocol_version: VALIDATION_PROTOCOL_VERSION.into(),
        manifest,
        hypotheses,
        release,
        random_seed: "0123456789abcdef".into(),
        rules: ValidationRules::baseline(),
        retry: Default::default(),
    }
}
fn query(request: &ValidationProtocolRequest) -> ValidationRetrospectiveSourceQuery<'_> {
    ValidationRetrospectiveSourceQuery {
        request,
        reserved_bytes: 0,
        previous_source_bytes: 0,
        previous_visits: 0,
    }
}

#[test]
fn complete_layout_keeps_aliases_unselected_and_all_sources_without_inventing_results() {
    let request = fixture(true);
    let before = serde_json::to_vec(&request).unwrap();
    let p = Builder::new(&query(&request), &|| Ok(())).unwrap();
    assert_eq!(p.len(), 3);
    assert_eq!(p.parent.total_stages(), 4);
    assert_eq!(*p.request, request.normalized().unwrap());
    assert_eq!(p.parent.scenarios().len(), 5);
    assert_eq!(
        p.parent.scenarios()[1].binding,
        Binding::ReusedMain { source_index: 0 }
    );
    assert_eq!(
        p.parent.scenarios()[3].binding,
        Binding::NoAlternativeSelected
    );
    assert_ne!(p.context(0).unwrap(), p.context(1).unwrap());
    assert!(p.context(3).is_err());
    assert_eq!(p.finish(&|| Ok(())).unwrap_err().code(), "context_conflict");
    assert_eq!(serde_json::to_vec(&request).unwrap(), before);
}

#[test]
fn caller_space_source_bytes_and_visits_remain_cumulative_before_the_first_read() {
    let request = fixture(true);
    let original = Builder::new(&query(&request), &|| Ok(())).unwrap();
    let mut q = query(&request);
    q.reserved_bytes = 12345;
    q.previous_source_bytes = 31;
    q.previous_visits = 19;
    let p = Builder::new(&q, &|| Ok(())).unwrap();
    assert_eq!(p.held().unwrap(), original.held().unwrap() + 12345);
    assert_eq!(p.source_bytes, 31);
    assert_eq!(p.visits, original.visits + 19);
    for (space, bytes, visits) in [
        (usize::MAX, 0, 0),
        (0, usize::MAX, 0),
        (0, 0, usize::MAX),
        (request.rules.maximum_frozen_bytes, 0, 0),
    ] {
        let q = ValidationRetrospectiveSourceQuery {
            request: &request,
            reserved_bytes: space,
            previous_source_bytes: bytes,
            previous_visits: visits,
        };
        assert_eq!(
            Builder::new(&q, &|| Ok(())).err().unwrap().code(),
            "capacity_exceeded"
        );
    }
}

#[test]
fn preparation_checks_cancellation_through_normalization_and_complete_parent_creation() {
    let request = fixture(true);
    let calls = AtomicUsize::new(0);
    Builder::new(&query(&request), &|| {
        calls.fetch_add(1, Ordering::SeqCst);
        Ok(())
    })
    .unwrap();
    let total = calls.load(Ordering::SeqCst);
    assert!(total > 4);
    for stop in [1, total / 2, total] {
        let calls = AtomicUsize::new(0);
        let error = Builder::new(&query(&request), &|| {
            if calls.fetch_add(1, Ordering::SeqCst) + 1 >= stop {
                Err(cancelled())
            } else {
                Ok(())
            }
        })
        .err()
        .unwrap();
        assert_eq!(error.code(), "cancelled");
    }
}

#[test]
fn nested_whole_seconds_cannot_reset_the_parent_deadline() {
    let start = Instant::now();
    let deadline = start + Duration::from_secs(300);
    for (millis, seconds) in [(0, 300), (1000, 299), (299000, 1), (299999, 1)] {
        assert_eq!(
            remaining_seconds(deadline, start + Duration::from_millis(millis)).unwrap(),
            seconds
        );
    }
    for millis in [300000, 300001] {
        assert_eq!(
            remaining_seconds(deadline, start + Duration::from_millis(millis))
                .unwrap_err()
                .code(),
            AppError::WorkTimeout.code()
        );
    }
}

struct Pending(AtomicBool);
impl ValidationComparisonOriginalRepository for Pending {
    async fn validation_comparison_original(
        &self,
        _: ValidationComparisonOriginalQuery<'_>,
        _: RegistrationSourceCheck<'_>,
    ) -> Result<ValidationComparisonOriginal> {
        self.0.store(true, Ordering::SeqCst);
        std::future::pending().await
    }
}

#[tokio::test]
async fn new_run_or_mixed_modes_are_rejected_before_any_physical_read() {
    let repo = Pending(AtomicBool::new(false));
    let request = fixture(false);
    assert_eq!(
        prepare_validation_retrospective_sources(&repo, query(&request), &|| Ok(()))
            .await
            .unwrap_err()
            .code(),
        "context_conflict"
    );
    let mut mixed = request;
    if let ValidationScenarioKind::Main { source } = &mut mixed.manifest.scenarios[0].evaluation {
        **source = original(1);
    }
    assert!(
        prepare_validation_retrospective_sources(&repo, query(&mixed), &|| Ok(()))
            .await
            .is_err()
    );
    assert!(!repo.0.load(Ordering::SeqCst));
}

#[tokio::test]
async fn a_pending_port_is_still_cancellable_and_has_one_bounded_deadline() {
    let mut request = fixture(true);
    let repo = Pending(AtomicBool::new(false));
    let error = prepare_validation_retrospective_sources(&repo, query(&request), &|| {
        if repo.0.load(Ordering::SeqCst) {
            Err(cancelled())
        } else {
            Ok(())
        }
    })
    .await
    .unwrap_err();
    assert!(repo.0.load(Ordering::SeqCst));
    assert_eq!(error.code(), "cancelled");
    request.retry.unit_timeout_seconds = 1;
    let error = tokio::time::timeout(
        Duration::from_secs(5),
        prepare_validation_retrospective_sources(&repo, query(&request), &|| Ok(())),
    )
    .await
    .expect("parent deadline must also bound a non-cooperating pending port")
    .unwrap_err();
    assert_eq!(error.code(), AppError::WorkTimeout.code());
}
