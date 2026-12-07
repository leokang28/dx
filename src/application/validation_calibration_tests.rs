//! Source selection/isolation tests reuse original model computations; PAV arithmetic has its own oracle.
use super::*;
use crate::{
    application::{
        error::AppError,
        validation_cohorts::tests::{common, no_event},
        validation_row::tests::Fixture,
    },
    domain::{
        comparison_detection::tests::Data,
        comparison_scaling::tests::value,
        comparison_statistics::tests::{label, stage},
        error::DomainError,
        research_partitions::ResearchStage,
        validation_pav::ValidationPavStatus,
    },
};
use ValidationComponent as C;
use std::sync::{
    OnceLock,
    atomic::{AtomicUsize, Ordering},
};

pub(crate) fn fixture() -> &'static Fixture {
    static INPUT: OnceLock<Fixture> = OnceLock::new();
    INPUT.get_or_init(|| {
        let mut cases = common().cases.clone();
        for i in 0..80 {
            let mut c = cases[51].clone();
            stage(&mut c, ResearchStage::Calibration);
            label(&mut c, if i % 2 == 0 { "1" } else { "3" });
            c.isolation.interval.sample_id = format!("{:064x}", cases.len());
            cases.push(c);
        }
        Fixture::from_cases(cases, ResearchTrack::Common, true)
    })
}
fn state(rows: &[ValidationEvaluationRow], track: ResearchTrack, component: C) -> CalibrationState {
    CalibrationState::new(
        "synthetic-source",
        rows.first().unwrap().policy().clone(),
        track,
        component,
        rows.len(),
        &ValidationRules::baseline(),
    )
    .unwrap()
}
fn collect(f: &Fixture, track: ResearchTrack, component: C) -> CalibrationState {
    let rows = f.bound_rows();
    let mut s = state(&rows, track, component);
    for (page, chunk) in rows.chunks(128).enumerate() {
        s.accept(chunk, &content_hash(&(page, chunk)).unwrap(), 0, &|| Ok(()))
            .unwrap();
    }
    s
}
fn cancelled() -> AppError {
    DomainError::new("cancelled", "synthetic-validation", "cancelled").into()
}

pub(crate) fn original_fit(f: &Fixture, track: ResearchTrack, component: C) -> ValidationPavFit {
    collect(f, track, component)
        .finish(0, &|| Ok(()))
        .unwrap()
        .numeric
}
pub(crate) fn original_support_evidence(
    f: &Fixture,
    component: C,
) -> (
    ValidationSideCounts,
    BTreeMap<String, ValidationCalibrationGroupCounts>,
    ValidationPavFit,
) {
    let mut s = collect(f, ResearchTrack::Common, component);
    let fitting = s.finish(0, &|| Ok(())).unwrap();
    (
        s.counts.remove(&Purpose::CalibrationFit).unwrap(),
        fitting.combined_groups,
        fitting.numeric,
    )
}
fn fingerprint(s: &CalibrationState) -> Vec<u8> {
    serde_json::to_vec(&(
        s.accepted,
        &s.last_sample,
        &s.model_set,
        &s.chain,
        &s.counts,
        &s.chunks,
        s.retained,
    ))
    .unwrap()
}

#[test]
fn complete_calibration_merges_cross_page_ties_and_keeps_original_groups_and_all_denominators() {
    let s = collect(fixture(), ResearchTrack::Common, C::B0Historical);
    assert_eq!(s.chunks.len(), 2);
    assert_eq!(s.counts[&Purpose::TrainDiagnostic].registered, 34);
    assert_eq!(s.counts[&Purpose::TuneDiagnostic].registered, 9);
    assert_eq!(s.counts[&Purpose::TestEvaluation].registered, 7);
    assert_eq!(s.counts[&Purpose::OutsideRegisteredIntervals].registered, 1);
    let counts = &s.counts[&Purpose::CalibrationFit];
    assert_eq!(
        (
            counts.registered,
            counts.eligible_events,
            counts.not_triggered
        ),
        (81, 81, 81)
    );
    let fit = s.finish(0, &|| Ok(())).unwrap();
    assert_eq!(fit.numeric.status(), ValidationPavStatus::Fitted);
    assert_eq!(
        (
            fit.numeric.positive_samples(),
            fit.numeric.negative_samples()
        ),
        (40, 41)
    );
    assert_eq!(fit.numeric.groups().len(), 1);
    assert_eq!(fit.numeric.groups()[0].original_score, "2");
    assert_eq!(
        (
            fit.numeric.blocks()[0].positive,
            fit.numeric.blocks()[0].samples
        ),
        (40, 81)
    );
    for (group, samples, positive) in [(0, 26, 13), (1, 27, 13), (2, 28, 14)] {
        let key = content_hash(&("synthetic-combined", group)).unwrap();
        assert_eq!(
            fit.combined_groups[&key],
            ValidationCalibrationGroupCounts { samples, positive }
        );
    }
    assert_eq!(fit.combined_groups.len(), 3);
    assert_eq!(
        serde_json::to_vec(&fit).unwrap(),
        serde_json::to_vec(&s.finish(0, &|| Ok(())).unwrap()).unwrap()
    );
}

#[test]
fn test_scores_labels_and_unknowns_cannot_change_calibration_fit_or_dependency_input() {
    let before = collect(fixture(), ResearchTrack::Common, C::B1);
    let mut cases = fixture().cases.clone();
    for c in &mut cases {
        if c.isolation.stage == Some(ResearchStage::Test) {
            label(c, "999");
            value(c, 0, "999");
        }
    }
    let original_id = cases[51].isolation.interval.sample_id.clone();
    cases[51].unknown();
    cases[51].isolation.interval.sample_id = original_id;
    for (original, changed) in fixture().cases.iter().zip(&cases) {
        assert_eq!(
            original.isolation.interval.sample_id,
            changed.isolation.interval.sample_id
        );
        assert_eq!(original.isolation.stage, changed.isolation.stage);
    }
    let policy = before.policy.clone();
    let frozen = Data::with_policy(
        fixture().cases.clone(),
        ResearchTrack::Common,
        policy.clone(),
    );
    let predictions = frozen.render_cases(&cases, &policy);
    let changed = Fixture::from_predictions(cases, ResearchTrack::Common, policy, predictions);
    let after = collect(&changed, ResearchTrack::Common, C::B1);
    assert_eq!(before.model_set, after.model_set);
    assert_ne!(before.chain, after.chain);
    assert_ne!(
        before.counts[&Purpose::TestEvaluation],
        after.counts[&Purpose::TestEvaluation]
    );
    assert_eq!(
        serde_json::to_vec(&before.finish(0, &|| Ok(())).unwrap()).unwrap(),
        serde_json::to_vec(&after.finish(0, &|| Ok(())).unwrap()).unwrap()
    );
}

#[test]
fn original_calibration_exclusions_are_counted_and_detector_keeps_its_own_scope() {
    let mut cases = fixture().cases.clone();
    for variant in 0..5 {
        let mut c = cases[51].clone();
        stage(&mut c, ResearchStage::Calibration);
        match variant {
            0 => c.unknown(),
            1 => c.missing("price_momentum_5"),
            2 => c.isolate(false),
            3 => {
                let l = c.label.as_mut().unwrap();
                l.temporal_eligible = false;
                l.content_hash = l.fingerprint().unwrap();
                c.isolate(true);
            }
            4 => value(&mut c, 0, "79228162514264337593543950335"),
            _ => unreachable!(),
        }
        c.isolation.interval.sample_id = format!("{:064x}", cases.len());
        cases.push(c);
    }
    for track in [ResearchTrack::Common, ResearchTrack::Detector] {
        let f = Fixture::from_cases(cases.clone(), track, true);
        for component in [C::B1, C::B0Historical] {
            let s = collect(&f, track, component);
            let counts = &s.counts[&Purpose::CalibrationFit];
            assert_eq!((counts.registered, counts.unknown_labels), (86, 1));
            let expected = match (track, component) {
                (_, C::B1) => 81,
                (ResearchTrack::Common, _) => 82,
                (ResearchTrack::Detector, _) => 83,
            };
            assert_eq!(counts.eligible_events, expected);
            let fit = s.finish(0, &|| Ok(())).unwrap();
            assert_eq!(fit.numeric.eligible_samples(), expected);
            assert_eq!(
                fit.combined_groups
                    .values()
                    .map(|c| c.samples)
                    .sum::<usize>(),
                expected
            );
        }
    }
}

#[test]
fn every_original_component_is_separate_and_no_event_empty_or_single_class_never_invents_blocks() {
    let mut hashes = std::collections::BTreeSet::new();
    for component in C::ALL {
        let s = collect(common(), ResearchTrack::Common, component);
        let f = s.finish(0, &|| Ok(())).unwrap();
        assert_eq!(
            f.numeric.eligible_samples(),
            s.counts[&Purpose::CalibrationFit].eligible_events
        );
        assert!(f.numeric.blocks().is_empty());
        assert!(hashes.insert(f.input_hash));
    }
    let s = collect(no_event(), ResearchTrack::Common, C::B1);
    assert_eq!(s.counts[&Purpose::CalibrationFit].eligible_responses, 1);
    let f = s.finish(0, &|| Ok(())).unwrap();
    assert_eq!(f.numeric.status(), ValidationPavStatus::NotApplicable);
    assert!(f.combined_groups.is_empty());
    let mut s = state(&common().bound_rows(), ResearchTrack::Common, C::B1);
    assert!(s.finish(0, &|| Ok(())).is_err());
    s.expected = 0; // Private numeric collection test; actual zero source requires a real full scan.
    let f = s.finish(0, &|| Ok(())).unwrap();
    assert_eq!(f.numeric.status(), ValidationPavStatus::NoEligibleSamples);
    assert!(s.counts.values().all(|c| c.registered == 0));
}

#[test]
fn original_order_policy_track_and_seven_model_identity_are_required_before_advancing() {
    let rows = fixture().bound_rows();
    let mut s = state(&rows, ResearchTrack::Common, C::B0Historical);
    let before = fingerprint(&s);
    assert!(s.accept(&rows[1..129], "bad-order", 0, &|| Ok(())).is_err());
    assert!(s.accept(&rows[..127], "short-page", 0, &|| Ok(())).is_err());
    assert_eq!(before, fingerprint(&s));
    s.track = ResearchTrack::Detector;
    assert!(
        s.accept(&rows[..128], "wrong-track", 0, &|| Ok(()))
            .is_err()
    );
    s.track = ResearchTrack::Common;
    s.policy = no_event().bound_row(0).policy().clone();
    assert!(
        s.accept(&rows[..128], "wrong-policy", 0, &|| Ok(()))
            .is_err()
    );
    s.policy = rows[0].policy().clone();
    s.accept(&rows[..128], "first", 0, &|| Ok(())).unwrap();
    let before = fingerprint(&s);
    assert!(s.finish(0, &|| Ok(())).is_err());
    let mut changed = fixture().cases.clone();
    label(&mut changed[0], "3");
    let other = Fixture::from_cases(changed, ResearchTrack::Common, true).bound_rows();
    assert!(
        s.accept(&other[128..], "different-model", 0, &|| Ok(()))
            .is_err()
    );
    assert_eq!(before, fingerprint(&s));
    s.accept(&rows[128..], "second", 0, &|| Ok(())).unwrap();
    assert!(s.accept(&rows[128..], "duplicate", 0, &|| Ok(())).is_err());
    s.finish(0, &|| Ok(())).unwrap();
}

#[test]
fn every_small_page_and_fit_cancellation_preserves_the_full_prefix() {
    let rows = common().bound_rows();
    let mut s = state(&rows, ResearchTrack::Common, C::B0Historical);
    let calls = AtomicUsize::new(0);
    s.accept(&rows, "page", 0, &|| {
        calls.fetch_add(1, Ordering::SeqCst);
        Ok(())
    })
    .unwrap();
    for at in 0..calls.load(Ordering::SeqCst) {
        let mut retry = state(&rows, ResearchTrack::Common, C::B0Historical);
        let before = fingerprint(&retry);
        let n = AtomicUsize::new(0);
        assert_eq!(
            retry
                .accept(&rows, "page", 0, &|| {
                    if n.fetch_add(1, Ordering::SeqCst) == at {
                        Err(cancelled())
                    } else {
                        Ok(())
                    }
                })
                .unwrap_err()
                .code(),
            "cancelled"
        );
        assert_eq!(before, fingerprint(&retry));
    }
    calls.store(0, Ordering::SeqCst);
    let result = s
        .finish(0, &|| {
            calls.fetch_add(1, Ordering::SeqCst);
            Ok(())
        })
        .unwrap();
    let before = fingerprint(&s);
    for at in 0..calls.load(Ordering::SeqCst) {
        let n = AtomicUsize::new(0);
        assert_eq!(
            s.finish(0, &|| {
                if n.fetch_add(1, Ordering::SeqCst) == at {
                    Err(cancelled())
                } else {
                    Ok(())
                }
            })
            .unwrap_err()
            .code(),
            "cancelled"
        );
        assert_eq!(before, fingerprint(&s));
    }
    assert_eq!(
        serde_json::to_vec(&result).unwrap(),
        serde_json::to_vec(&s.finish(0, &|| Ok(())).unwrap()).unwrap()
    );
}

#[test]
fn page_and_fit_share_a_precise_capacity_edge_with_other_retained_inputs() {
    let rows = common().bound_rows();
    let mut s = state(&rows, ResearchTrack::Common, C::B1);
    let mut low = 0;
    let mut high = s.rules.maximum_frozen_bytes;
    while low + 1 < high {
        let mid = low + (high - low) / 2;
        let mut candidate = state(&rows, ResearchTrack::Common, C::B1);
        if candidate.accept(&rows, "page", mid, &|| Ok(())).is_ok() {
            low = mid;
        } else {
            high = mid;
        }
    }
    for reserved in [high, usize::MAX] {
        let before = fingerprint(&s);
        assert_eq!(
            s.accept(&rows, "page", reserved, &|| Ok(()))
                .unwrap_err()
                .code(),
            "capacity_exceeded"
        );
        assert_eq!(before, fingerprint(&s));
    }
    s.accept(&rows, "page", low, &|| Ok(())).unwrap();
    low = 0;
    high = s.rules.maximum_frozen_bytes;
    while low + 1 < high {
        let mid = low + (high - low) / 2;
        if s.finish(mid, &|| Ok(())).is_ok() {
            low = mid;
        } else {
            high = mid;
        }
    }
    let baseline = s.finish(0, &|| Ok(())).unwrap();
    assert_eq!(
        serde_json::to_vec(&baseline).unwrap(),
        serde_json::to_vec(&s.finish(low, &|| Ok(())).unwrap()).unwrap()
    );
    assert_eq!(
        s.finish(high, &|| Ok(())).unwrap_err().code(),
        "capacity_exceeded"
    );
    let rules = ValidationRules::baseline();
    assert!(
        CalibrationState::new(
            "source",
            rows[0].policy().clone(),
            ResearchTrack::Common,
            C::B1,
            rules.maximum_samples + 1,
            &rules
        )
        .is_err()
    );
}

#[test]
fn frozen_calibration_restores_original_observations_and_groups_without_replacing_blocks() {
    let s = collect(fixture(), ResearchTrack::Common, C::B0Historical);
    let original = s.finish(0, &|| Ok(())).unwrap();
    let body = serde_json::to_value(&original).unwrap();
    let prefix = fingerprint(&s);
    let pointer = original.numeric.blocks().as_ptr();
    let restored = s
        .finish_with(0, Some(original.numeric), &|| Ok(()))
        .unwrap();
    verify_frozen_fitting(&restored, &body, &|| Ok(())).unwrap();
    assert_eq!(serde_json::to_value(&restored).unwrap(), body);
    assert_eq!(restored.numeric.blocks().as_ptr(), pointer);
    assert_eq!(fingerprint(&s), prefix);
    assert_eq!(restored.numeric.eligible_samples(), 81);
    assert_eq!(s.counts[&Purpose::TestEvaluation].registered, 7);
    assert_eq!(restored.combined_groups.len(), 3);

    // The old v1 fit root alone cannot attest the saved group names or counts.
    for fault in 0..4 {
        let mut changed = body.clone();
        let groups = changed["combined_groups"].as_object_mut().unwrap();
        let key = groups.keys().next().unwrap().clone();
        match fault {
            0 => {
                let counts = groups.remove(&key).unwrap();
                groups.insert("f".repeat(64), counts);
            }
            1 => {
                groups.get_mut(&key).unwrap()["positive"] = 0.into();
            }
            2 => {
                groups.remove(&key);
            }
            _ => changed["input_hash"] = "e".repeat(64).into(),
        }
        assert!(
            verify_frozen_fitting(&restored, &changed, &|| Ok(())).is_err(),
            "fault{fault}"
        );
    }
}

#[test]
fn original_frozen_input_rejects_changed_sample_and_preserves_dependency_identity() {
    let s = collect(fixture(), ResearchTrack::Common, C::B0Historical);
    let body = serde_json::to_value(s.finish(0, &|| Ok(())).unwrap()).unwrap();
    let decode = || {
        crate::domain::validation_pav::restoration::restore_validation_pav(
            &body["numeric"],
            &s.policy,
            &s.rules,
            0,
            &|| Ok::<(), AppError>(()),
        )
        .unwrap()
    };
    let mut changed = collect(fixture(), ResearchTrack::Common, C::B0Historical);
    let row = changed.chunks.iter_mut().flatten().next().unwrap();
    let original_id = row.sample_id.clone();
    row.sample_id = "f".repeat(64);
    let prefix = fingerprint(&changed);
    assert_eq!(
        changed
            .finish_with(0, Some(decode()), &|| Ok(()))
            .unwrap_err()
            .code(),
        "context_conflict"
    );
    assert_eq!(fingerprint(&changed), prefix);
    let row = changed.chunks.iter_mut().flatten().next().unwrap();
    row.sample_id = original_id;
    row.combined_group_id = "e".repeat(64);
    // Numeric observations match, but the original application input and complete groups differ.
    let other = changed.finish_with(0, Some(decode()), &|| Ok(())).unwrap();
    assert_eq!(
        other.numeric.content_hash(),
        body["numeric"]["content_hash"]
    );
    assert_ne!(other.input_hash, body["input_hash"]);
    assert!(verify_frozen_fitting(&other, &body, &|| Ok(())).is_err());
}

#[test]
fn frozen_calibration_final_cancel_and_capacity_preserve_the_collected_prefix() {
    let s = collect(common(), ResearchTrack::Common, C::B0Historical);
    let body = serde_json::to_value(s.finish(0, &|| Ok(())).unwrap()).unwrap();
    let decode = || {
        crate::domain::validation_pav::restoration::restore_validation_pav(
            &body["numeric"],
            &s.policy,
            &s.rules,
            0,
            &|| Ok::<(), AppError>(()),
        )
        .unwrap()
    };
    let prefix = fingerprint(&s);
    let (mut low, mut high) = (0, s.rules.maximum_frozen_bytes);
    while low + 1 < high {
        let mid = low + (high - low) / 2;
        if s.finish_with(mid, Some(decode()), &|| Ok(())).is_ok() {
            low = mid;
        } else {
            high = mid;
        }
    }
    assert_eq!(
        serde_json::to_value(s.finish_with(low, Some(decode()), &|| Ok(())).unwrap()).unwrap(),
        body
    );
    for n in [high, usize::MAX] {
        assert_eq!(
            s.finish_with(n, Some(decode()), &|| Ok(()))
                .unwrap_err()
                .code(),
            "capacity_exceeded"
        );
    }
    let calls = AtomicUsize::new(0);
    s.finish_with(0, Some(decode()), &|| {
        calls.fetch_add(1, Ordering::SeqCst);
        Ok(())
    })
    .unwrap();
    let last = calls.load(Ordering::SeqCst) - 1;
    calls.store(0, Ordering::SeqCst);
    assert_eq!(
        s.finish_with(0, Some(decode()), &|| {
            if calls.fetch_add(1, Ordering::SeqCst) == last {
                Err(cancelled())
            } else {
                Ok(())
            }
        })
        .unwrap_err()
        .code(),
        "cancelled"
    );
    assert_eq!(fingerprint(&s), prefix);
    verify_frozen_fitting(
        &s.finish_with(0, Some(decode()), &|| Ok(())).unwrap(),
        &body,
        &|| Ok(()),
    )
    .unwrap();
}
