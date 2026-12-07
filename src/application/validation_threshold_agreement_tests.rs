use super::*;
use crate::{
    application::{
        error::AppError,
        validation_cohorts::{
            summarize_validation_pair_batch,
            tests::{common, detector, no_event},
        },
        validation_row::ValidationEvaluationRow,
        validation_threshold::tests::project_for_test,
    },
    domain::{
        comparison_rules::ComparisonRules,
        comparison_trigger::ComparisonTriggerState as State,
        research_request::{ResearchComparison, ResearchTrack},
        validation_threshold::ValidationThresholdRule,
    },
};
use rust_decimal::Decimal;
use std::sync::atomic::{AtomicUsize, Ordering};

fn pairs() -> Vec<ValidationThresholdContrast> {
    [
        (Component::B1, Component::B0Historical),
        (Component::B0Historical, Component::B1),
        (Component::B6, Component::B1),
        (Component::B6, Component::B2),
        (Component::B6, Component::B4),
        (Component::B6, Component::B5),
    ]
    .into_iter()
    .enumerate()
    .map(|(i, (candidate, baseline))| ValidationThresholdContrast {
        candidate,
        baseline,
        product_index: i,
    })
    .collect()
}
fn rule(rows: &[ValidationEvaluationRow]) -> ValidationThresholdRule {
    let policy = rows[0].policy();
    let mut cutoff = policy.score_threshold().clone();
    cutoff.threshold = if cutoff.value().unwrap().is_zero() {
        "1"
    } else {
        "0"
    }
    .into();
    ValidationThresholdRule::new(policy, &cutoff, &ComparisonRules::baseline()).unwrap()
}
fn run(
    rows: &[ValidationThresholdRow<'_>],
    pairs: &[ValidationThresholdContrast],
) -> Vec<Purposes> {
    stage(&empty(pairs.len()), pairs, rows, 0, 0, &|| Ok(()))
        .unwrap()
        .0
}
fn expected_state(
    row: &ValidationEvaluationRow,
    component: Component,
    rule: &ValidationThresholdRule,
) -> State {
    assert_eq!(
        rule.policy().score_threshold().comparison,
        ResearchComparison::Ge
    );
    match row.component(component).score().score.as_deref() {
        None => State::Unknown,
        Some(value)
            if value.parse::<Decimal>().unwrap()
                >= rule.policy().score_threshold().value().unwrap() =>
        {
            State::Triggered
        }
        Some(_) => State::NotTriggered,
    }
}
fn joint(a: State, b: State) -> ValidationAgreement {
    match (a, b) {
        (State::Unknown, _) | (_, State::Unknown) => ValidationAgreement::NotComparable,
        (State::Triggered, State::Triggered) => ValidationAgreement::BothTriggered,
        (State::NotTriggered, State::NotTriggered) => ValidationAgreement::BothNotTriggered,
        (State::Triggered, State::NotTriggered) => ValidationAgreement::CandidateOnly,
        (State::NotTriggered, State::Triggered) => ValidationAgreement::BaselineOnly,
    }
}

#[test]
fn all_contrasts_keep_every_original_denominator_and_only_change_decision_counts() {
    let mut witnessed = 0;
    for (fixture, track) in [
        (common(), ResearchTrack::Common),
        (detector(), ResearchTrack::Detector),
    ] {
        let rows = fixture.bound_rows();
        let before = serde_json::to_vec(&rows).unwrap();
        let rule = rule(&rows);
        let derived = project_for_test(&rows, &rule);
        let pairs = pairs();
        let actual = run(&derived, &pairs);
        for (pair, purposes) in pairs.iter().zip(&actual) {
            let old = summarize_validation_pair_batch(
                &rows,
                track,
                pair.pair(),
                &ValidationRules::baseline(),
                0,
                &|| Ok(()),
            )
            .unwrap();
            assert_eq!(purposes.len(), 5);
            for purpose in Purpose::ALL {
                let new = &purposes[&purpose];
                assert_eq!(new.decisions.len(), 5);
                let mut before = serde_json::to_value(&old.purposes()[&purpose]).unwrap();
                let mut after = serde_json::to_value(&new.cohorts).unwrap();
                // These five fields depend on the threshold; all other original fields must match.
                for side in ["candidate", "baseline"] {
                    for field in [
                        "triggered",
                        "not_triggered",
                        "unknown_trigger",
                        "eligible_triggered_responses",
                        "eligible_nontriggered_responses",
                    ] {
                        witnessed += usize::from(before[side][field] != after[side][field]);
                        before[side].as_object_mut().unwrap().remove(field);
                        after[side].as_object_mut().unwrap().remove(field);
                    }
                }
                assert_eq!(after, before);
                let selected: Vec<_> = rows
                    .iter()
                    .filter(|r| Purpose::from_stage(r.original().isolation.stage) == purpose)
                    .collect();
                assert_eq!(new.cohorts.registered, selected.len());
                let mut expected: BTreeMap<_, usize> = ValidationAgreement::ALL
                    .into_iter()
                    .map(|a| (a, 0))
                    .collect();
                for row in &selected {
                    *expected
                        .get_mut(&joint(
                            expected_state(row, pair.candidate, &rule),
                            expected_state(row, pair.baseline, &rule),
                        ))
                        .unwrap() += 1;
                }
                assert_eq!(new.decisions, expected);
                for (c, side) in [
                    (pair.candidate, &new.cohorts.candidate),
                    (pair.baseline, &new.cohorts.baseline),
                ] {
                    assert_eq!(
                        side.triggered,
                        selected
                            .iter()
                            .filter(|r| expected_state(r, c, &rule) == State::Triggered)
                            .count()
                    );
                    assert_eq!(
                        side.not_triggered,
                        selected
                            .iter()
                            .filter(|r| expected_state(r, c, &rule) == State::NotTriggered)
                            .count()
                    );
                    assert_eq!(
                        side.unknown_trigger,
                        selected
                            .iter()
                            .filter(|r| expected_state(r, c, &rule) == State::Unknown)
                            .count()
                    );
                    let eligible = |row: &&&ValidationEvaluationRow| {
                        let c = row.component(c);
                        c.model().cohort().label_use_eligible && c.score().score.is_some()
                    };
                    assert_eq!(
                        side.eligible_triggered_responses,
                        selected
                            .iter()
                            .filter(
                                |r| eligible(r) && expected_state(r, c, &rule) == State::Triggered
                            )
                            .count()
                    );
                    assert_eq!(
                        side.eligible_nontriggered_responses,
                        selected
                            .iter()
                            .filter(|r| eligible(r)
                                && expected_state(r, c, &rule) == State::NotTriggered)
                            .count()
                    );
                }
                if track == ResearchTrack::Detector {
                    assert_eq!(new.cohorts.common_paired_responses, 0);
                    assert_eq!(new.cohorts.common_paired_events, 0);
                }
            }
        }
        assert_eq!(serde_json::to_vec(&rows).unwrap(), before);
    }
    assert!(
        witnessed > 0,
        "the fixture must exercise a changed threshold decision"
    );
}

#[test]
fn reversing_a_contrast_swaps_direction_and_missing_sides_without_creating_agreement() {
    let rows = common().bound_rows();
    let derived = project_for_test(&rows, &rule(&rows));
    let result = run(&derived, &pairs()[..2]);
    let mut unknown = 0;
    for p in Purpose::ALL {
        let a = &result[0][&p];
        let b = &result[1][&p];
        assert_eq!(a.cohorts.candidate, b.cohorts.baseline);
        assert_eq!(a.cohorts.baseline, b.cohorts.candidate);
        assert_eq!(a.cohorts.candidate_missing, b.cohorts.baseline_missing);
        assert_eq!(a.cohorts.both_missing, b.cohorts.both_missing);
        assert_eq!(
            a.decisions[&ValidationAgreement::CandidateOnly],
            b.decisions[&ValidationAgreement::BaselineOnly]
        );
        assert_eq!(
            a.decisions[&ValidationAgreement::BothTriggered],
            b.decisions[&ValidationAgreement::BothTriggered]
        );
        assert_eq!(
            a.decisions[&ValidationAgreement::NotComparable],
            a.cohorts.candidate_missing + a.cohorts.baseline_missing + a.cohorts.both_missing
        );
        unknown += a.cohorts.both_missing;
    }
    assert!(unknown > 0);
}

#[test]
fn unknown_labels_exclusion_and_no_event_do_not_filter_prediction_diagnostics() {
    let base_rows = common().bound_rows();
    let event_rows = no_event().bound_rows();
    let pairs = pairs();
    let base = run(&project_for_test(&base_rows, &rule(&base_rows)), &pairs);
    let no_event = run(&project_for_test(&event_rows, &rule(&event_rows)), &pairs);
    for (a, b) in base.iter().zip(no_event) {
        for purpose in Purpose::ALL {
            assert_eq!(a[&purpose].decisions, b[&purpose].decisions);
            assert_eq!(
                a[&purpose].cohorts.registered,
                b[&purpose].cohorts.registered
            );
            assert_eq!(b[&purpose].cohorts.candidate.eligible_events, 0);
        }
    }
    for index in [43, 50, 51] {
        let row = common().bound_row(index);
        let rows = [row];
        let one = run(&project_for_test(&rows, &rule(&rows)), &pairs[..1]);
        let counts = one[0].values().find(|v| v.cohorts.registered == 1).unwrap();
        assert_eq!(counts.decisions[&ValidationAgreement::NotComparable], 0);
        if index != 51 {
            assert_eq!(counts.cohorts.common_paired_responses, 0);
        }
    }
}

#[test]
fn bounded_chunks_and_full_pass_produce_identical_complete_purpose_counts() {
    let rows = common().bound_rows();
    let r = rule(&rows);
    let pairs = pairs();
    let expected = run(&project_for_test(&rows, &r), &pairs);
    let mut counts = empty(pairs.len());
    let mut visits = 9;
    for chunk in rows.chunks(17) {
        let projected = project_for_test(chunk, &r);
        (counts, visits) = stage(&counts, &pairs, &projected, visits, 0, &|| Ok(())).unwrap();
    }
    assert_eq!(counts, expected);
    assert_eq!(visits, 9 + rows.len() * (pairs.len() + 1));
    assert!(
        counts
            .iter()
            .all(|ps| ps.values().map(|p| p.cohorts.registered).sum::<usize>() == rows.len())
    );
}

#[test]
fn shared_budget_and_first_middle_last_errors_preserve_the_retryable_prefix() {
    let rows: Vec<_> = common().bound_rows().into_iter().take(4).collect();
    let projected = project_for_test(&rows, &rule(&rows));
    let pairs = pairs();
    let old = empty(pairs.len());
    let original = serde_json::to_vec(&old).unwrap();
    let calls = AtomicUsize::new(0);
    let (expected, work) = stage(&old, &pairs, &projected, 0, 0, &|| {
        calls.fetch_add(1, Ordering::SeqCst);
        Ok(())
    })
    .unwrap();
    let count = calls.load(Ordering::SeqCst);
    for stop in [0, count / 2, count - 1] {
        calls.store(0, Ordering::SeqCst);
        assert_eq!(
            stage(&old, &pairs, &projected, 0, 0, &|| {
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
        assert_eq!(serde_json::to_vec(&old).unwrap(), original);
    }
    let maximum = ValidationRules::baseline().maximum_visits;
    let (again, used) = stage(&old, &pairs, &projected, maximum - work, 0, &|| Ok(())).unwrap();
    assert_eq!(used, maximum);
    assert_eq!(again, expected);
    assert_eq!(
        stage(&old, &pairs, &projected, maximum - work + 1, 0, &|| Ok(()))
            .unwrap_err()
            .code(),
        "capacity_exceeded"
    );
    assert_eq!(
        stage(&old, &pairs, &projected, 0, usize::MAX, &|| Ok(()))
            .unwrap_err()
            .code(),
        "capacity_exceeded"
    );
    assert!(stage(&old, &pairs, &[], 0, 0, &|| Ok(())).is_err());
    assert_eq!(run(&projected, &pairs), expected);
}
