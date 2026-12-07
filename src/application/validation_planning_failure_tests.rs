use super::*;
use crate::{
    application::validation_manifest::tests::{fixture, original},
    domain::error::DomainError,
};

fn ok() -> Result<()> {
    Ok(())
}
fn query(m: &ValidationManifest, kind: ValidationFailedChildKind) -> ValidationFailureQuery<'_> {
    ValidationFailureQuery {
        manifest: m,
        scenario_id: "main-1",
        kind,
        job_id: Uuid::from_u128(10),
        reserved_bytes: 0,
    }
}
fn job(b: &FailureBinding) -> M1Job {
    let ValidationSourceSelection::RegisteredRun {
        research,
        research_build_fingerprint,
        comparison,
        comparison_build_fingerprint,
    } = b.selection().unwrap()
    else {
        unreachable!()
    };
    let (build, retry) = match b.kind {
        ValidationFailedChildKind::Research => (research_build_fingerprint, &research.retry),
        ValidationFailedChildKind::Comparison => (comparison_build_fingerprint, &comparison.retry),
    };
    M1Job {
        id: b.job_id,
        kind: b.kind.job_kind().into(),
        manifest_id: Uuid::from_u128(11),
        state: "failed".into(),
        checkpoint: 0,
        total_units: 3,
        generation: 1,
        attempt_count: 1,
        retry: retry.clone(),
        build_fingerprint: build.clone(),
        deadline_at: "2026-12-02T08:00:00Z".parse().unwrap(),
        last_error: Some("synthetic_failure".into()),
    }
}

#[test]
fn terminal_failure_cancel_and_pending_are_distinct_with_all_progress_preserved() {
    let m = fixture();
    for kind in [
        ValidationFailedChildKind::Research,
        ValidationFailedChildKind::Comparison,
    ] {
        let b = FailureBinding::new(&query(&m, kind), &ok).unwrap();
        for state in [
            "queued",
            "running",
            "waiting",
            "retry_wait",
            "succeeded",
            "unknown",
        ] {
            let mut j = job(&b);
            j.state = state.into();
            assert!(b.check_job(&j).is_err(), "{state}");
        }
        let mut j = job(&b);
        j.checkpoint = 2;
        b.check_job(&j).unwrap();
        for error in [None, Some(String::new())] {
            j.last_error = error;
            assert!(b.check_job(&j).is_err());
        }
        j.state = "cancelled".into();
        j.last_error = None;
        b.check_job(&j).unwrap();
        // Cancellation may retain the earlier retry error, which must not be rewritten as its cause.
        j.last_error = Some("earlier_retry_error".into());
        b.check_job(&j).unwrap();
        j.generation = 0;
        j.attempt_count = 0;
        b.check_job(&j).unwrap();
        assert_eq!(j.checkpoint, 2);
    }
}

#[test]
fn wrong_child_identity_and_incoherent_terminal_metadata_are_rejected() {
    let m = fixture();
    let b = FailureBinding::new(&query(&m, ValidationFailedChildKind::Research), &ok).unwrap();
    let base = serde_json::to_value(job(&b)).unwrap();
    for (field, value) in [
        ("id", serde_json::json!(Uuid::from_u128(20))),
        ("kind", serde_json::json!("research_comparison")),
        ("manifest_id", serde_json::json!(Uuid::nil())),
        ("build_fingerprint", serde_json::json!("f".repeat(64))),
        ("total_units", serde_json::json!(0)),
        ("total_units", serde_json::json!(1025)),
        ("checkpoint", serde_json::json!(3)),
        ("generation", serde_json::json!(-1)),
        ("attempt_count", serde_json::json!(-1)),
    ] {
        let mut changed = base.clone();
        changed[field] = value;
        assert!(
            b.check_job(&serde_json::from_value(changed).unwrap())
                .is_err(),
            "{field}"
        );
    }
    let mut j = job(&b);
    j.retry.total_timeout_seconds -= 1;
    assert!(b.check_job(&j).is_err());
}

#[test]
fn failure_selection_requires_original_registered_source_not_alias_or_old_review() {
    let m = fixture();
    let q = query(&m, ValidationFailedChildKind::Research);
    FailureBinding::new(&q, &ok).unwrap();
    for id in ["cutoff", "alternative", "does-not-exist"] {
        let mut q = query(&m, ValidationFailedChildKind::Research);
        q.scenario_id = id;
        assert!(FailureBinding::new(&q, &ok).is_err());
    }
    let mut m = m;
    for (i, s) in m.scenarios.iter_mut().enumerate() {
        match &mut s.evaluation {
            ValidationScenarioKind::Main { source }
            | ValidationScenarioKind::TrainingWindow { source, .. } => {
                **source = original(i as u128 + 1)
            }
            _ => (),
        }
    }
    m.normalized().unwrap();
    assert!(FailureBinding::new(&query(&m, ValidationFailedChildKind::Research), &ok).is_err());
}

#[test]
fn original_decoding_and_caller_material_share_one_preallocation_budget() {
    let m = fixture();
    let b = FailureBinding::new(&query(&m, ValidationFailedChildKind::Research), &ok).unwrap();
    let max = ValidationRules::baseline().maximum_frozen_bytes;
    let n = (max - b.held - SCRATCH) / 6;
    assert!(b.admit(n).unwrap() <= max);
    assert!(b.admit(n + 1).is_err());
    assert!(b.admit(usize::MAX).is_err());
    let mut q = query(&m, ValidationFailedChildKind::Research);
    q.reserved_bytes = max;
    assert!(FailureBinding::new(&q, &ok).is_err());
    q.reserved_bytes = usize::MAX;
    assert!(FailureBinding::new(&q, &ok).is_err());
    q.reserved_bytes = 0;
    q.job_id = Uuid::nil();
    assert!(FailureBinding::new(&q, &ok).is_err());
}

#[test]
fn compact_failure_identity_preserves_error_progress_and_registration_clock_without_zero_counts() {
    let m = fixture();
    let b = FailureBinding::new(&query(&m, ValidationFailedChildKind::Research), &ok).unwrap();
    let facts = || RegistrationFacts {
        registered_at: "2026-12-02T07:00:00.123456Z".parse().unwrap(),
        request_hash: "a".repeat(64),
        root: "b".repeat(64),
        original: None,
    };
    let first = b
        .finish(job(&b), facts(), b.admit(10_000).unwrap(), &ok)
        .unwrap();
    let again = b
        .finish(job(&b), facts(), b.admit(20_000).unwrap(), &ok)
        .unwrap();
    assert_eq!(
        serde_json::to_vec(&first).unwrap(),
        serde_json::to_vec(&again).unwrap()
    );
    let value = serde_json::to_value(&first).unwrap();
    assert!(value.get("samples").is_none());
    assert!(value.get("pages").is_none());
    assert_eq!(first.job().last_error.as_deref(), Some("synthetic_failure"));
    let mut j = job(&b);
    j.checkpoint = 1;
    assert_ne!(
        first.content_hash(),
        b.finish(j, facts(), b.admit(10_000).unwrap(), &ok)
            .unwrap()
            .content_hash()
    );
    let mut changed = facts();
    changed.registered_at += chrono::Duration::microseconds(1);
    assert_ne!(
        first.content_hash(),
        b.finish(job(&b), changed, b.admit(10_000).unwrap(), &ok)
            .unwrap()
            .content_hash()
    );
    let mut changed = facts();
    changed.registered_at = job(&b).deadline_at + chrono::Duration::microseconds(1);
    assert!(
        b.finish(job(&b), changed, b.admit(10_000).unwrap(), &ok)
            .is_err()
    );
    let cancel = || Err(DomainError::new("cancelled", "synthetic", "cancelled").into());
    assert!(FailureBinding::new(&query(&m, ValidationFailedChildKind::Research), &cancel).is_err());
    assert!(
        b.finish(job(&b), facts(), b.admit(10_000).unwrap(), &cancel)
            .is_err()
    );
}
