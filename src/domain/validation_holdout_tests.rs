//! Independent first-use and replay cases. Synthetic facts do not establish database provenance.
use super::*;
use ValidationFirstUseRuleStatus as S;
use ValidationHoldoutAction as A;
use ValidationHoldoutReason as R;
use ValidationOriginalActionRule as O;
use std::sync::atomic::{AtomicUsize, Ordering};

fn at(micros: i64) -> DateTime<Utc> {
    DateTime::from_timestamp_micros(1_700_000_000_000_000 + micros).unwrap()
}
fn hash(n: usize) -> String {
    format!("{n:064x}")
}
pub(crate) fn fixture() -> ValidationHoldoutFacts {
    let identity = ValidationHoldoutIdentity {
        protocol_id: Uuid::from_u128(1),
        protocol_hash: hash(2),
        scope_hash: hash(3),
    };
    let reservation = ValidationHoldoutReservation {
        identity: identity.clone(),
        reserved_at: at(10),
    };
    let child = |n| ValidationHoldoutChild {
        intent_key: format!("original-child-{n}"),
        reservation: Some(reservation.clone()),
        registration: Some(ValidationHoldoutChildRegistration {
            job_id: Uuid::from_u128(n),
            registered_at: at(n as i64),
            first_result_at: Some(at(n as i64 + 1)),
        }),
    };
    ValidationHoldoutFacts {
        identity,
        mode: ValidationHoldoutMode::RegisteredRun,
        registered_at: Some(at(10)),
        reservation: Some(reservation.clone()),
        protected_observations: 132,
        declared_scenarios: 3,
        sources: vec![ValidationHoldoutSource {
            scenario_id: "main".into(),
            research: child(11),
            comparison: child(13),
        }],
        history: Some(ValidationHoldoutHistory {
            scope_hash: hash(3),
            checked_through: at(20),
            incomplete_reason: None,
            uses: vec![],
        }),
        evaluation: ValidationHoldoutEvaluation::NotStarted,
        as_of: at(20),
    }
}
fn assess(f: &ValidationHoldoutFacts, action: A) -> ValidationHoldoutRuleAssessment {
    let full =
        assess_validation_holdout_rules(f, action, 0, 0, &|| Ok::<(), DomainError>(())).unwrap();
    let first =
        assess_validation_first_use_rules(
            &f.first_use_facts(),
            0,
            0,
            &|| Ok::<(), DomainError>(()),
        )
        .unwrap();
    assert_eq!(first.identity, full.identity);
    assert_eq!(first.reservation_cutoff, full.reservation_cutoff);
    assert_eq!(first.history_records, full.history_records);
    assert_eq!(first.reference_visits, full.reference_visits);
    assert_eq!(
        first.reasons,
        full.reasons
            .iter()
            .filter(|r| **r != R::EvaluationBeforeReservation)
            .cloned()
            .collect::<Vec<_>>()
    );
    if !full.reasons.contains(&R::EvaluationBeforeReservation) {
        assert_eq!(first.first_use, full.first_use);
    }
    assert!(first.physical_evidence_required);
    assert!(!first.external_blindness_established);
    full
}

fn error(f: &ValidationHoldoutFacts) -> DomainError {
    assess_validation_holdout_rules(f, A::FirstEvaluation, 0, 0, &|| Ok::<(), DomainError>(()))
        .unwrap_err()
}
fn usage(n: usize, kind: ValidationHoldoutUseKind) -> ValidationHoldoutUse {
    ValidationHoldoutUse {
        evidence_hash: hash(100 + n),
        shared_observations: 1,
        original_stage: Some(ResearchStage::Test),
        kind,
        used_at: Some(at(9)),
        owner: None,
    }
}
fn seal(f: &mut ValidationHoldoutFacts) {
    f.evaluation = ValidationHoldoutEvaluation::Sealed {
        identity: f.identity.clone(),
        started_at: at(10),
        sealed_at: at(18),
        completed_scenarios: 3,
        result_hash: hash(9),
    };
}
fn bytes(v: &impl Serialize) -> Vec<u8> {
    serde_json::to_vec(v).unwrap()
}

#[test]
fn original_registration_and_complete_history_are_rules_not_physical_or_external_authority() {
    let f = fixture();
    let before = bytes(&f);
    let r = assess(&f, A::FirstEvaluation);
    assert_eq!(r.first_use, S::ConditionsMet);
    assert_eq!(r.action, O::BeginOriginal);
    assert_eq!(r.identity, f.identity);
    assert_eq!(r.reservation_cutoff, Some(at(10)));
    assert!(r.reasons.is_empty());
    assert!(r.physical_evidence_required);
    assert!(!r.external_blindness_established);
    assert_eq!(before, bytes(&f));
    // A declared, correctly reserved child need not already exist at the original admission.
    let mut pending = f;
    pending.sources[0].research.registration = None;
    pending.sources[0].comparison.registration = None;
    assert_eq!(
        assess(&pending, A::FirstEvaluation).first_use,
        S::ConditionsMet
    );
}

#[test]
fn partial_failed_cancelled_and_sealed_evaluations_do_not_become_a_second_first_run() {
    let mut f = fixture();
    for action in [A::ResumeOriginal, A::ReadOriginal] {
        assert_eq!(assess(&f, action).action, O::NotStarted);
    }
    f.evaluation = ValidationHoldoutEvaluation::Partial {
        identity: f.identity.clone(),
        started_at: at(12),
        completed_scenarios: 1,
    };
    assert_eq!(assess(&f, A::FirstEvaluation).action, O::ContinueOriginal);
    assert_eq!(assess(&f, A::ResumeOriginal).action, O::ContinueOriginal);
    assert_eq!(assess(&f, A::ReadOriginal).action, O::Incomplete);
    for evaluation in [
        ValidationHoldoutEvaluation::Failed {
            identity: f.identity.clone(),
            started_at: at(12),
            completed_scenarios: 1,
        },
        ValidationHoldoutEvaluation::Cancelled {
            identity: f.identity.clone(),
            started_at: at(12),
            completed_scenarios: 2,
        },
    ] {
        f.evaluation = evaluation;
        for action in [A::FirstEvaluation, A::ResumeOriginal, A::ReadOriginal] {
            assert_eq!(assess(&f, action).action, O::TerminalIncomplete);
        }
    }
    seal(&mut f);
    for action in [A::FirstEvaluation, A::ResumeOriginal, A::ReadOriginal] {
        assert_eq!(assess(&f, action).action, O::ReturnOriginalSeal);
    }
}

#[test]
fn every_original_stage_and_known_use_keeps_partial_overlap_exposure() {
    use ValidationHoldoutUseKind::*;
    for stage in [
        None,
        Some(ResearchStage::Train),
        Some(ResearchStage::Tune),
        Some(ResearchStage::Calibration),
        Some(ResearchStage::Test),
    ] {
        for kind in [VisibleLabel, ModelFit, ParameterSelection, PublishedResult] {
            let mut f = fixture();
            let mut u = usage(0, kind);
            u.original_stage = stage;
            f.history.as_mut().unwrap().uses.push(u);
            let r = assess(&f, A::FirstEvaluation);
            assert_eq!(r.first_use, S::Violated, "{stage:?} {kind:?}");
            assert_eq!(r.reasons, vec![R::PreviouslyUsed { record: 0 }]);
            assert_eq!(r.protected_observations, 132);
            assert_eq!(r.history_records, 1);
        }
    }
}

#[test]
fn original_cutoff_preserves_replay_and_new_protocol_cannot_borrow_old_seal_or_cutoff() {
    let mut original = fixture();
    seal(&mut original);
    let mut u = usage(0, ValidationHoldoutUseKind::PublishedResult);
    u.used_at = Some(at(15));
    original.history.as_mut().unwrap().uses.push(u);
    assert_eq!(
        assess(&original, A::ReadOriginal).first_use,
        S::ConditionsMet
    );
    // A different intent, build, threshold or name is already part of the complete protocol hash.
    for change in [0, 1, 2] {
        let mut f = original.clone();
        match change {
            0 => f.identity.protocol_id = Uuid::from_u128(90),
            1 => f.identity.protocol_hash = hash(90),
            _ => f.identity.scope_hash = hash(90),
        }
        assert_eq!(error(&f).code, "context_conflict");
    }
    // A newly bound protocol has its own later reservation; one common observation is sufficient.
    let mut next = fixture();
    next.identity.protocol_hash = hash(91);
    next.registered_at = Some(at(16));
    let reservation = ValidationHoldoutReservation {
        identity: next.identity.clone(),
        reserved_at: at(16),
    };
    next.reservation = Some(reservation.clone());
    let source = &mut next.sources[0];
    for c in [&mut source.research, &mut source.comparison] {
        c.reservation = Some(reservation.clone());
        c.registration = None;
    }
    next.history = original.history.clone();
    assert_eq!(assess(&next, A::FirstEvaluation).first_use, S::Violated);
    // Preserving the original seal after rebinding the new reservation still fails its identity.
    next.evaluation = original.evaluation;
    assert_eq!(error(&next).field, "validation_holdout_original_identity");
}

#[test]
fn same_parent_is_not_a_blanket_exemption_for_unreserved_children_old_times_or_training() {
    let mut f = fixture();
    let mut u = usage(0, ValidationHoldoutUseKind::PublishedResult);
    u.used_at = Some(at(10));
    u.owner = Some(ValidationHoldoutUseOwner {
        identity: f.identity.clone(),
        child_job_id: Some(Uuid::from_u128(11)),
    });
    f.history.as_mut().unwrap().uses.push(u);
    // Actual child is registered one microsecond later: a parent-id match cannot erase this use.
    assert_eq!(assess(&f, A::FirstEvaluation).first_use, S::Violated);
    f.sources[0]
        .research
        .registration
        .as_mut()
        .unwrap()
        .registered_at = at(10);
    // Its first visible result still occurs at 12: a clock at 10 cannot belong to that result.
    assert_eq!(assess(&f, A::FirstEvaluation).first_use, S::Violated);
    f.sources[0]
        .research
        .registration
        .as_mut()
        .unwrap()
        .first_result_at = Some(at(10));
    assert_eq!(assess(&f, A::FirstEvaluation).first_use, S::ConditionsMet);
    let mut unpublished = f.clone();
    unpublished.sources[0]
        .research
        .registration
        .as_mut()
        .unwrap()
        .first_result_at = None;
    assert_eq!(
        assess(&unpublished, A::FirstEvaluation).first_use,
        S::Violated
    );
    for stage in [
        None,
        Some(ResearchStage::Train),
        Some(ResearchStage::Tune),
        Some(ResearchStage::Calibration),
    ] {
        let mut other = f.clone();
        other.history.as_mut().unwrap().uses[0].original_stage = stage;
        assert_eq!(assess(&other, A::FirstEvaluation).first_use, S::Violated);
    }
    for kind in [
        ValidationHoldoutUseKind::ModelFit,
        ValidationHoldoutUseKind::ParameterSelection,
    ] {
        let mut other = f.clone();
        other.history.as_mut().unwrap().uses[0].kind = kind;
        assert_eq!(assess(&other, A::FirstEvaluation).first_use, S::Violated);
    }
    let mut absent = f.clone();
    absent.sources[0].research.reservation = None;
    assert!(
        assess(&absent, A::FirstEvaluation)
            .reasons
            .contains(&R::PreviouslyUsed { record: 0 })
    );
    let mut wrong = f.clone();
    wrong.history.as_mut().unwrap().uses[0]
        .owner
        .as_mut()
        .unwrap()
        .identity
        .protocol_hash = hash(77);
    assert_eq!(assess(&wrong, A::FirstEvaluation).first_use, S::Violated);
    f.history.as_mut().unwrap().uses[0].used_at = Some(at(9));
    assert_eq!(assess(&f, A::FirstEvaluation).first_use, S::Violated);
}

#[test]
fn reservation_competition_keeps_same_microsecond_receipts_distinct() {
    let mut f = fixture();
    let mut own = usage(0, ValidationHoldoutUseKind::EvaluationReservation);
    own.used_at = Some(at(10));
    own.owner = Some(ValidationHoldoutUseOwner {
        identity: f.identity.clone(),
        child_job_id: None,
    });
    f.history.as_mut().unwrap().uses.push(own.clone());
    assert_eq!(assess(&f, A::FirstEvaluation).first_use, S::ConditionsMet);
    let mut other = own;
    other.evidence_hash = hash(101);
    other.owner.as_mut().unwrap().identity.protocol_id = Uuid::from_u128(2);
    f.history.as_mut().unwrap().uses.push(other);
    assert_eq!(
        assess(&f, A::FirstEvaluation).reasons,
        vec![R::CompetingReservation { record: 1 }]
    );
}

#[test]
fn all_unknown_and_negative_reasons_survive_without_converting_missing_history_to_empty() {
    let mut f = fixture();
    f.registered_at = None;
    f.sources[0].research.reservation = None;
    let h = f.history.as_mut().unwrap();
    h.checked_through = at(9);
    h.incomplete_reason = Some("legacy rows unavailable".into());
    let mut u = usage(0, ValidationHoldoutUseKind::PublishedResult);
    u.used_at = None;
    h.uses = vec![
        u,
        usage(1, ValidationHoldoutUseKind::UnknownUse),
        usage(2, ValidationHoldoutUseKind::ModelFit),
    ];
    let r = assess(&f, A::FirstEvaluation);
    assert_eq!(r.first_use, S::Violated);
    assert_eq!(
        r.reasons,
        vec![
            R::RegistrationUnknown,
            R::ChildReservationUnknown {
                source: 0,
                comparison: false
            },
            R::HoldoutExposureUnknown,
            R::HistoryStopsBeforeReservation,
            R::UnknownUse { record: 0 },
            R::UnknownUse { record: 1 },
            R::PreviouslyUsed { record: 2 }
        ]
    );
    f.history = None;
    assert_eq!(assess(&f, A::FirstEvaluation).first_use, S::Unknown);
    f.reservation = None;
    let r = assess(&f, A::FirstEvaluation);
    assert!(r.reasons.contains(&R::ReservationUnknown));
    assert_eq!(r.first_use, S::Unknown);
}

#[test]
fn empty_and_disjoint_are_separate_from_unknown_and_reading_does_not_upgrade_a_review() {
    let mut f = fixture();
    f.protected_observations = 0;
    assert_eq!(assess(&f, A::FirstEvaluation).first_use, S::EmptyScope);
    f.history = None;
    assert_eq!(
        assess(&f, A::FirstEvaluation).reasons,
        vec![R::HoldoutExposureUnknown, R::EmptyScope]
    );
    let mut review = fixture();
    review.mode = ValidationHoldoutMode::RetrospectiveReview;
    review.sources.clear();
    review.reservation = None;
    review.history = None;
    seal(&mut review);
    let r = assess(&review, A::ReadOriginal);
    assert_eq!(r.first_use, S::Violated);
    assert_eq!(r.action, O::ReturnOriginalSeal);
    assert_eq!(
        r.reasons,
        vec![
            R::NotPreregistered,
            R::ReservationUnknown,
            R::HoldoutExposureUnknown
        ]
    );
    let mut disjoint = fixture();
    let mut u = usage(0, ValidationHoldoutUseKind::UnknownUse);
    u.shared_observations = 0;
    disjoint.history.as_mut().unwrap().uses.push(u);
    assert_eq!(
        assess(&disjoint, A::FirstEvaluation).first_use,
        S::ConditionsMet
    );
}

#[test]
fn microsecond_boundaries_and_original_chronology_are_not_string_or_rounded_comparisons() {
    let mut f = fixture();
    f.registered_at = Some(at(11));
    assert!(
        assess(&f, A::FirstEvaluation)
            .reasons
            .contains(&R::RegistrationAfterReservation)
    );
    f.registered_at = Some(at(10));
    f.sources[0]
        .research
        .registration
        .as_mut()
        .unwrap()
        .registered_at = at(9);
    assert!(
        assess(&f, A::FirstEvaluation)
            .reasons
            .contains(&R::ChildBeforeReservation {
                source: 0,
                comparison: false
            })
    );
    f.evaluation = ValidationHoldoutEvaluation::Partial {
        identity: f.identity.clone(),
        started_at: at(9),
        completed_scenarios: 0,
    };
    assert!(
        assess(&f, A::ResumeOriginal)
            .reasons
            .contains(&R::EvaluationBeforeReservation)
    );
    f.registered_at = Some(at(10) + chrono::Duration::nanoseconds(1));
    assert_eq!(error(&f).code, "invalid_timestamp");
    let mut future = fixture();
    future.history.as_mut().unwrap().checked_through = at(21);
    assert_eq!(error(&future).field, "validation_holdout_future_evidence");
    let mut inconsistent = fixture();
    inconsistent.sources[0]
        .comparison
        .registration
        .as_mut()
        .unwrap()
        .first_result_at = Some(at(12));
    assert_eq!(
        error(&inconsistent).field,
        "validation_holdout_child_result_clock"
    );
}

#[test]
fn missing_declared_children_duplicate_receipts_and_incomplete_or_mixed_seals_are_rejected() {
    let mut bad = fixture();
    bad.sources.clear();
    assert!(error(&bad).field.contains("missing_declared"));
    let mut bad = fixture();
    bad.sources[0].comparison.intent_key = bad.sources[0].research.intent_key.clone();
    assert!(error(&bad).field.contains("child_intent"));
    let mut bad = fixture();
    bad.sources[0]
        .comparison
        .registration
        .as_mut()
        .unwrap()
        .job_id = Uuid::from_u128(11);
    assert!(error(&bad).field.contains("child_job"));
    let mut bad = fixture();
    bad.history.as_mut().unwrap().scope_hash = hash(99);
    assert!(error(&bad).field.contains("history_scope"));
    let mut bad = fixture();
    let u = usage(0, ValidationHoldoutUseKind::PublishedResult);
    bad.history.as_mut().unwrap().uses = vec![u.clone(), u];
    assert!(error(&bad).field.contains("use_record"));
    let mut bad = fixture();
    seal(&mut bad);
    if let ValidationHoldoutEvaluation::Sealed {
        completed_scenarios,
        ..
    } = &mut bad.evaluation
    {
        *completed_scenarios = 2;
    }
    assert!(error(&bad).field.contains("incomplete_seal"));
    let mut bad = fixture();
    bad.sources[0]
        .research
        .reservation
        .as_mut()
        .unwrap()
        .identity
        .scope_hash = hash(99);
    assert!(error(&bad).field.contains("original_identity"));
}

#[test]
fn complete_late_history_preserves_every_original_record_beyond_a_page() {
    let mut f = fixture();
    let h = f.history.as_mut().unwrap();
    h.uses = (0..300)
        .map(|i| {
            let mut u = usage(i, ValidationHoldoutUseKind::PublishedResult);
            u.used_at = Some(at(11));
            u
        })
        .collect();
    h.uses[129].used_at = Some(at(9));
    h.uses[299].used_at = None;
    let r = assess(&f, A::FirstEvaluation);
    assert_eq!(r.history_records, 300);
    assert_eq!(
        r.reasons,
        vec![
            R::PreviouslyUsed { record: 129 },
            R::UnknownUse { record: 299 }
        ]
    );
    assert_eq!(r.first_use, S::Violated);
}

#[test]
fn all_sixteen_actual_sources_keep_both_child_reservations_and_the_last_failure() {
    let mut f = fixture();
    let first = f.sources[0].clone();
    f.declared_scenarios = 16;
    f.sources = (0..16)
        .map(|i| {
            let mut source = first.clone();
            source.scenario_id = format!("source-{i}");
            source.research.intent_key = format!("research-{i}");
            source.comparison.intent_key = format!("comparison-{i}");
            source.research.registration.as_mut().unwrap().job_id = Uuid::from_u128(100 + i * 2);
            source.comparison.registration.as_mut().unwrap().job_id = Uuid::from_u128(101 + i * 2);
            source
        })
        .collect();
    assert_eq!(assess(&f, A::FirstEvaluation).first_use, S::ConditionsMet);
    f.sources[15]
        .research
        .registration
        .as_mut()
        .unwrap()
        .registered_at = at(9);
    f.sources[15].comparison.reservation = None;
    let r = assess(&f, A::FirstEvaluation);
    assert_eq!(r.first_use, S::Violated);
    assert_eq!(
        r.reasons,
        vec![
            R::ChildBeforeReservation {
                source: 15,
                comparison: false
            },
            R::ChildReservationUnknown {
                source: 15,
                comparison: true
            },
        ]
    );
    f.sources.push(first);
    assert_eq!(error(&f).code, "capacity_exceeded");
}

#[test]
fn shared_byte_and_visit_boundaries_and_final_cancellation_preserve_original_facts() {
    let f = fixture();
    let before = bytes(&f);
    let limit = ValidationRules::baseline().maximum_frozen_bytes;
    let make = |visits, reserved| {
        assess_validation_holdout_rules(&f, A::FirstEvaluation, visits, reserved, &|| {
            Ok::<(), DomainError>(())
        })
    };
    let visits = make(0, 0).unwrap().reference_visits;
    let max = ValidationRules::baseline().maximum_visits;
    assert_eq!(make(max - visits, 0).unwrap().reference_visits, max);
    assert_eq!(
        make(max - visits + 1, 0).unwrap_err().code,
        "capacity_exceeded"
    );
    assert!(make(usize::MAX, 0).is_err());
    assert!(make(0, usize::MAX).is_err());
    let (mut lo, mut hi) = (0, limit);
    while lo + 1 < hi {
        let mid = (lo + hi) / 2;
        if make(0, mid).is_ok() {
            lo = mid;
        } else {
            hi = mid;
        }
    }
    assert!(make(0, lo).is_ok());
    assert!(make(0, lo + 1).is_err());
    let calls = AtomicUsize::new(0);
    assess_validation_holdout_rules(&f, A::FirstEvaluation, 0, 0, &|| {
        calls.fetch_add(1, Ordering::SeqCst);
        Ok::<(), DomainError>(())
    })
    .unwrap();
    for stop in 0..calls.load(Ordering::SeqCst) {
        let now = AtomicUsize::new(0);
        let r = assess_validation_holdout_rules(&f, A::FirstEvaluation, 0, 0, &|| {
            if now.fetch_add(1, Ordering::SeqCst) == stop {
                Err(DomainError::new(
                    "cancelled",
                    "synthetic",
                    "original remains",
                ))
            } else {
                Ok(())
            }
        });
        assert_eq!(r.unwrap_err().code, "cancelled");
        assert_eq!(bytes(&f), before);
    }
}

#[test]
fn record_and_observation_limits_reject_truncation_before_granting_any_rule_status() {
    let limit = ValidationRules::baseline().maximum_total_samples;
    let mut f = fixture();
    f.protected_observations = limit;
    assert_eq!(assess(&f, A::FirstEvaluation).protected_observations, limit);
    f.protected_observations = limit + 1;
    assert_eq!(error(&f).code, "capacity_exceeded");
    f.protected_observations = 132;
    let mut u = usage(0, ValidationHoldoutUseKind::PublishedResult);
    u.shared_observations = 133;
    f.history.as_mut().unwrap().uses = vec![u];
    assert_eq!(error(&f).field, "validation_holdout_use_record");
    // The count preflight must run even when the over-limit payload has malformed identities.
    let mut u = usage(0, ValidationHoldoutUseKind::UnknownUse);
    u.evidence_hash.clear();
    f.history.as_mut().unwrap().uses = vec![u; limit + 1];
    assert_eq!(error(&f).code, "capacity_exceeded");
}

#[test]
fn first_use_boundary_requires_no_later_progress_or_final_seal_claim() {
    let mut f = fixture();
    // This deliberately invalid later seal is rejected by the existing lifecycle API.
    // The separate first boundary has no lifecycle input and grants no action permission.
    seal(&mut f);
    if let ValidationHoldoutEvaluation::Sealed { result_hash, .. } = &mut f.evaluation {
        result_hash.clear();
    }
    assert_eq!(error(&f).field, "validation_holdout_incomplete_seal");
    let first =
        assess_validation_first_use_rules(
            &f.first_use_facts(),
            0,
            0,
            &|| Ok::<(), DomainError>(()),
        )
        .unwrap();
    assert_eq!(first.first_use, S::ConditionsMet);
    assert!(first.reasons.is_empty());
    let serialized = serde_json::to_value(first).unwrap();
    for key in [
        "action",
        "requested_action",
        "evaluation",
        "completed_scenarios",
        "result_hash",
    ] {
        assert!(serialized.get(key).is_none());
    }
}

#[test]
fn recorded_child_mismatch_is_a_negative_result_without_fabricating_a_research_child() {
    let mut f = fixture();
    f.sources[0].research.registration = None;
    assert_eq!(error(&f).field, "validation_holdout_child_order");
    let conflicts = [ValidationFirstChildConflict {
        source: 0,
        comparison: true,
    }];
    let mut first = f.first_use_facts();
    first.child_conflicts = &conflicts;
    let out =
        assess_validation_first_use_rules(&first, 0, 0, &|| Ok::<(), DomainError>(())).unwrap();
    assert_eq!(out.first_use, S::Violated);
    assert_eq!(
        out.reasons,
        vec![R::ChildOriginalMismatch {
            source: 0,
            comparison: true
        }]
    );
    assert!(f.sources[0].research.registration.is_none());
    let duplicate = [conflicts[0], conflicts[0]];
    first.child_conflicts = &duplicate;
    assert_eq!(
        assess_validation_first_use_rules(&first, 0, 0, &|| Ok::<(), DomainError>(()))
            .unwrap_err()
            .field,
        "validation_holdout_child_conflict"
    );
    let outside = [ValidationFirstChildConflict {
        source: 1,
        comparison: true,
    }];
    first.child_conflicts = &outside;
    assert_eq!(
        assess_validation_first_use_rules(&first, 0, 0, &|| Ok::<(), DomainError>(()))
            .unwrap_err()
            .field,
        "validation_holdout_child_conflict"
    );
}

#[test]
fn first_use_boundary_preserves_joint_capacity_prefix_and_original_cancellation() {
    let mut f = fixture();
    f.history.as_mut().unwrap().uses = vec![usage(0, ValidationHoldoutUseKind::ModelFit)];
    let first = f.first_use_facts();
    let rules = ValidationRules::baseline();
    let raw = encoded_size(&first, rules.maximum_frozen_bytes).unwrap();
    let workspace = 2 * raw + 128 + 128 * 1024;
    let base =
        assess_validation_first_use_rules(&first, 0, 0, &|| Ok::<(), DomainError>(())).unwrap();
    let prefix = rules.maximum_visits - base.reference_visits;
    let out = assess_validation_first_use_rules(
        &first,
        prefix,
        rules.maximum_frozen_bytes - workspace,
        &|| Ok::<(), DomainError>(()),
    )
    .unwrap();
    assert_eq!(out.reference_visits, rules.maximum_visits);
    assert_eq!(out.reasons, vec![R::PreviouslyUsed { record: 0 }]);
    assert_eq!(
        assess_validation_first_use_rules(&first, prefix + 1, 0, &|| Ok::<(), DomainError>(()))
            .unwrap_err()
            .code,
        "capacity_exceeded"
    );
    assert_eq!(
        assess_validation_first_use_rules(
            &first,
            0,
            rules.maximum_frozen_bytes - workspace + 1,
            &|| Ok::<(), DomainError>(())
        )
        .unwrap_err()
        .code,
        "capacity_exceeded"
    );
    let calls = AtomicUsize::new(0);
    assess_validation_first_use_rules(&first, 0, 0, &|| {
        calls.fetch_add(1, Ordering::SeqCst);
        Ok::<(), DomainError>(())
    })
    .unwrap();
    let total = calls.load(Ordering::SeqCst);
    for stop in [0, total / 2, total - 1] {
        let calls = AtomicUsize::new(0);
        let error = assess_validation_first_use_rules(&first, 0, 0, &|| {
            if calls.fetch_add(1, Ordering::SeqCst) == stop {
                Err(DomainError::new(
                    "cancelled",
                    "first_boundary",
                    "synthetic cancellation",
                ))
            } else {
                Ok(())
            }
        })
        .unwrap_err();
        assert_eq!(error.code, "cancelled");
    }
}
