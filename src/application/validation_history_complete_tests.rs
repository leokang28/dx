//! Synthetic mapping invariants only; whole physical composition is proved by reused PG chains.
use super::*;
use crate::{
    application::error::AppError,
    domain::{
        research_partitions::ResearchStage,
        validation_holdout::{
            ValidationHoldoutIdentity, ValidationHoldoutUseKind as K, ValidationHoldoutUseOwner,
        },
    },
};
use std::sync::atomic::{AtomicUsize, Ordering};
fn key(n: u8) -> ValidationObservationKey {
    ValidationObservationKey {
        session_date: chrono::NaiveDate::from_ymd_opt(2026, 1, 1).unwrap(),
        observation_id: format!("{n:064x}"),
    }
}
fn record(
    kind: K,
    certainty: ValidationHistoryUseCertainty,
    keys: &[ValidationObservationKey],
) -> ValidationHistoryUseRecord {
    let unknown = matches!(
        certainty,
        ValidationHistoryUseCertainty::Possible | ValidationHistoryUseCertainty::Unknown
    );
    ValidationHistoryUseRecord {
        origin: ValidationHistoryUseOrigin::Research {
            source_index: 0,
            use_index: 0,
        },
        job_id: Uuid::from_u128(1),
        evidence_unit: Some(1),
        certainty,
        facts: ValidationHoldoutUse {
            evidence_hash: "a".repeat(64),
            shared_observations: keys.len(),
            original_stage: Some(ResearchStage::Train),
            kind,
            used_at: (!unknown).then(|| DateTime::from_timestamp(1000, 0).unwrap()),
            owner: None,
        },
        physical_rows: Some(7),
        label_counts: Some([3, 2, 2]),
        eligible_rows: Some(3),
        scope_rows: Some(3),
        used_rows: (!unknown).then_some(3),
        overlap_physical_rows: Some(keys.len()),
        observations: keys.to_vec(),
        unknown_reason: unknown.then(|| "original synthetic gap".into()),
    }
}
fn builder(keys: &[ValidationObservationKey]) -> Records<'_> {
    Records {
        observations: keys,
        held: 0,
        bytes: 0,
        visits: 19,
        records: vec![],
    }
}
#[test]
fn unknown_envelope_keeps_full_denominators_without_a_use_clock_or_owner() {
    let keys = [key(1), key(2)];
    let mut b = builder(&keys);
    for certainty in [
        ValidationHistoryUseCertainty::Possible,
        ValidationHistoryUseCertainty::Unknown,
    ] {
        b.push(record(K::UnknownUse, certainty, &keys), &|| Ok(()))
            .unwrap();
    }
    for r in b.records {
        assert_eq!(r.physical_rows(), Some(7));
        assert_eq!(r.label_counts(), Some(&[3, 2, 2]));
        assert_eq!(r.eligible_rows(), Some(3));
        assert_eq!(r.used_rows(), None);
        assert_eq!(r.facts().shared_observations, 2);
        assert!(r.facts().used_at.is_none());
        assert!(r.facts().owner.is_none());
    }
}
#[test]
fn not_executed_has_no_actual_overlap_but_retains_original_eligible_rows() {
    let mut b = builder(&[]);
    let mut r = record(K::ModelFit, ValidationHistoryUseCertainty::NotExecuted, &[]);
    r.used_rows = Some(0);
    r.scope_rows = Some(0);
    r.overlap_physical_rows = Some(0);
    b.push(r, &|| Ok(())).unwrap();
    let r = &b.records[0];
    assert_eq!(r.physical_rows(), Some(7));
    assert_eq!(r.eligible_rows(), Some(3));
    assert_eq!(r.used_rows(), Some(0));
    assert_eq!(r.facts().shared_observations, 0);
    let keys = [key(1)];
    let mut r = record(
        K::ModelFit,
        ValidationHistoryUseCertainty::NotExecuted,
        &keys,
    );
    r.used_rows = Some(0);
    assert_eq!(
        builder(&keys).push(r, &|| Ok(())).unwrap_err().code(),
        "context_conflict"
    );
}
#[test]
fn unknown_use_cannot_acquire_clock_owner_or_confirmed_status() {
    for case in 0..5 {
        let mut r = record(K::UnknownUse, ValidationHistoryUseCertainty::Possible, &[]);
        match case {
            0 => r.facts.used_at = Some(DateTime::from_timestamp(1000, 0).unwrap()),
            1 => {
                r.facts.owner = Some(ValidationHoldoutUseOwner {
                    identity: ValidationHoldoutIdentity {
                        protocol_id: Uuid::from_u128(1),
                        protocol_hash: "a".repeat(64),
                        scope_hash: "b".repeat(64),
                    },
                    child_job_id: Some(Uuid::from_u128(2)),
                })
            }
            2 => r.certainty = ValidationHistoryUseCertainty::Confirmed,
            3 => r.unknown_reason = None,
            _ => r.facts.kind = K::ModelFit,
        }
        assert_eq!(
            builder(&[]).push(r, &|| Ok(())).unwrap_err().code(),
            "context_conflict"
        );
    }
}
#[test]
fn zero_overlap_unknown_is_kept_without_inventing_global_scan_incompleteness() {
    let mut b = builder(&[]);
    b.push(
        record(K::UnknownUse, ValidationHistoryUseCertainty::Unknown, &[]),
        &|| Ok(()),
    )
    .unwrap();
    assert_eq!(b.records.len(), 1);
    assert_eq!(b.records[0].facts().shared_observations, 0);
    assert_eq!(
        b.records[0].unknown_reason(),
        Some("original synthetic gap")
    );
}
#[test]
fn overlap_must_be_complete_canonical_current_keys_without_duplicates() {
    let current = [key(1), key(2)];
    for wrong in [vec![key(3)], vec![key(2), key(1)], vec![key(1), key(1)]] {
        let r = record(
            K::PublishedResult,
            ValidationHistoryUseCertainty::Confirmed,
            &wrong,
        );
        assert_eq!(
            builder(&current).push(r, &|| Ok(())).unwrap_err().code(),
            "context_conflict"
        );
    }
    let mut r = record(
        K::PublishedResult,
        ValidationHistoryUseCertainty::Confirmed,
        &current,
    );
    r.facts.shared_observations = 1;
    assert_eq!(
        builder(&current).push(r, &|| Ok(())).unwrap_err().code(),
        "context_conflict"
    );
}
#[test]
fn complete_mapping_keeps_shared_visit_limit_space_admission_and_cancellation() {
    let keys = [key(1), key(2)];
    let mut b = builder(&keys);
    b.push(
        record(K::ModelFit, ValidationHistoryUseCertainty::Confirmed, &keys),
        &|| Ok(()),
    )
    .unwrap();
    let rules = ValidationRules::baseline();
    let delta = b.visits - 19;
    let mut b = builder(&keys);
    b.visits = rules.maximum_visits - delta;
    b.push(
        record(K::ModelFit, ValidationHistoryUseCertainty::Confirmed, &keys),
        &|| Ok(()),
    )
    .unwrap();
    assert_eq!(b.visits, rules.maximum_visits);
    let mut b = builder(&keys);
    b.visits = rules.maximum_visits - delta + 1;
    assert_eq!(
        b.push(
            record(K::ModelFit, ValidationHistoryUseCertainty::Confirmed, &keys),
            &|| Ok(())
        )
        .unwrap_err()
        .code(),
        "capacity_exceeded"
    );
    let mut b = builder(&keys);
    b.held = rules.maximum_frozen_bytes;
    assert_eq!(b.admit(1, 0).unwrap_err().code(), "capacity_exceeded");
    assert_eq!(
        builder(&keys).admit(usize::MAX, 0).unwrap_err().code(),
        "capacity_exceeded"
    );
    let calls = AtomicUsize::new(0);
    let mut b = builder(&keys);
    assert_eq!(
        b.push(
            record(K::ModelFit, ValidationHistoryUseCertainty::Confirmed, &keys),
            &|| {
                if calls.fetch_add(1, Ordering::Relaxed) >= 1 {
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
    assert!(b.records.is_empty());
}
