use super::*;
use crate::domain::{
    comparison_cohorts::tests::{Case, case},
    comparison_detection::{
        ComparisonCoverageStatus, ComparisonDetectionCounts,
        tests::{Data, mixed},
    },
    comparison_linear::{
        ComparisonCandidateFailure, ComparisonCandidateFailureStage, tests::binary,
    },
    comparison_rules::ComparisonThreshold,
    comparison_scaling::tests::{identify, row},
    comparison_statistics::tests::stage,
    comparison_trigger::{
        ComparisonOutcomeEventState, ComparisonTriggerFailure, ComparisonTriggerPolicy,
        ComparisonTriggerUnknown, evaluate_trigger,
    },
    comparison_tuning::tests::dataset,
    research_partitions::ResearchStage,
    research_request::{ResearchComparison, ResearchTrack},
};
use chrono::Duration;
use rust_decimal::Decimal;
use std::sync::{
    OnceLock,
    atomic::{AtomicUsize, Ordering},
};

pub(crate) struct Fixture {
    pub(crate) data: Data,
    pub(crate) cases: Vec<Case>,
    pub(crate) rows: Vec<Vec<ComparisonTriggerRow>>,
}
pub(crate) fn fixture(track: ResearchTrack) -> &'static Fixture {
    static COMMON: OnceLock<Fixture> = OnceLock::new();
    static DETECTOR: OnceLock<Fixture> = OnceLock::new();
    let slot = if track == ResearchTrack::Common {
        &COMMON
    } else {
        &DETECTOR
    };
    slot.get_or_init(|| {
        let mut cases = mixed();
        stage(&mut cases[32], ResearchStage::Calibration);
        stage(&mut cases[33], ResearchStage::Test);
        cases[34] = case(&[]);
        cases[34].parts.train.start = cases[34].context.trigger_at + Duration::days(1);
        cases[34].label = None;
        cases[34].isolate(true);
        identify(&mut cases[34], 34);
        let data = Data::new(cases.clone(), track);
        let rows = data.render();
        Fixture { data, cases, rows }
    })
}
fn threshold(value: &str) -> ComparisonThreshold {
    ComparisonThreshold {
        comparison: ResearchComparison::Ge,
        threshold: value.into(),
    }
}
pub(crate) fn rule(data: &Data, value: &str) -> ValidationThresholdRule {
    ValidationThresholdRule::new(
        data.context().policy,
        &threshold(value),
        data.context().rules,
    )
    .unwrap()
}
fn builder(data: &Data, rule: &ValidationThresholdRule) -> ValidationThresholdDetectionBuilder {
    ValidationThresholdDetectionBuilder::new(data.context(), &data.models(), rule, 0, 0, &|| {
        Ok::<(), DomainError>(())
    })
    .unwrap()
}
fn accept(
    b: &mut ValidationThresholdDetectionBuilder,
    rows: &[Vec<ComparisonTriggerRow>],
) -> Result<()> {
    b.accept_rows(
        &rows.iter().map(Vec::as_slice).collect::<Vec<_>>(),
        b.reference_visits(),
        0,
        &|| Ok::<(), DomainError>(()),
    )
}
fn finish(b: &ValidationThresholdDetectionBuilder) -> ValidationThresholdDetection {
    b.finish(b.reference_visits(), 0, &|| Ok::<(), DomainError>(()))
        .unwrap()
}

#[test]
fn carrying_between_page_work_keeps_all_numerical_state_and_rejects_budget_reset() {
    let f = fixture(ResearchTrack::Common);
    let r = rule(&f.data, "1.25");
    let mut b = builder(&f.data, &r);
    accept(&mut b, &f.rows).unwrap();
    let expected = finish(&b);
    let before = serde_json::to_value(&b).unwrap();
    let canonical = serde_json::to_value(b.prepared_prefix()).unwrap();
    assert_eq!(
        canonical,
        serde_json::json!([before["rule"], before["detection"], before["batch_roots"]]),
        "complete logical numerical state is preserved independently from operational costs"
    );
    let prefix = b.reference_visits();
    for invalid in [prefix - 1, ValidationRules::baseline().maximum_visits + 1] {
        assert!(b.carry_reference_visits(invalid).is_err());
        assert_eq!(serde_json::to_value(&b).unwrap(), before);
    }
    b.carry_reference_visits(prefix + 37).unwrap();
    assert_eq!(b.reference_visits(), prefix + 37);
    assert_eq!(
        serde_json::to_value(b.prepared_prefix()).unwrap(),
        canonical,
        "additional physical reads do not change the original prepared result identity"
    );
    let mut after = serde_json::to_value(&b).unwrap();
    after["visits"] = before["visits"].clone();
    assert_eq!(
        after, before,
        "all owned numerical state and batch roots remain original"
    );
    assert_eq!(finish(&b).content_hash(), expected.content_hash());
    b.carry_reference_visits(ValidationRules::baseline().maximum_visits)
        .unwrap();
    assert!(
        b.finish(b.reference_visits(), 0, &|| Ok::<(), DomainError>(()))
            .is_err(),
        "completion cannot reset the cumulative cost carried from other work"
    );
}
pub(crate) fn reference(
    data: &Data,
    cases: &[Case],
    rule: &ValidationThresholdRule,
) -> ComparisonDetectionSummary {
    // Same frozen models, existing original evaluator and complete summary; no refit on changed rows.
    let rows = data.render_cases(cases, rule.policy());
    let mut b = ComparisonDetectionBuilder::new(
        ComparisonDetectionContext {
            policy: rule.policy(),
            ..data.context()
        },
        &data.models(),
    )
    .unwrap();
    for chunk in rows.chunks(128) {
        b.accept(chunk).unwrap();
    }
    b.finish().unwrap()
}
fn scopes(
    c: &crate::domain::comparison_detection::ComparisonDetectionScopes,
) -> Vec<&ComparisonDetectionCounts> {
    std::iter::once(&c.all)
        .chain(c.stages.values().map(|v| &v.counts))
        .chain(std::iter::once(&c.outside_partitions))
        .collect()
}

#[test]
fn complete_counts_match_frozen_models_across_both_tracks_and_preserve_original_bodies() {
    for track in [ResearchTrack::Common, ResearchTrack::Detector] {
        let f = fixture(track);
        let rule = rule(&f.data, "1.25");
        let before = serde_json::to_vec(&f.rows).unwrap();
        let original = f.data.finish(&f.rows);
        let mut b = builder(&f.data, &rule);
        assert!(
            b.finish(b.reference_visits(), 0, &|| Ok::<(), DomainError>(()))
                .is_err()
        );
        accept(&mut b, &f.rows).unwrap();
        let result = finish(&b);
        let expected = reference(&f.data, &f.cases, &rule);
        assert_eq!(result.detection().detectors(), expected.detectors());
        assert_ne!(result.detection().plan_hash(), expected.plan_hash());
        assert_ne!(result.detection().input_hash(), expected.input_hash());
        assert_ne!(result.detection().content_hash(), original.content_hash());
        assert!(!result.detection().research_eligible());
        assert_eq!(result.detection().source_dates(), original.source_dates());
        assert_eq!(result.detection().detectors().len(), 8);
        assert!(
            result
                .detection()
                .detectors()
                .iter()
                .zip(original.detectors())
                .any(|(a, b)| a.total.all.triggered != b.total.all.triggered)
        );
        for (a, old) in result
            .detection()
            .detectors()
            .iter()
            .zip(original.detectors())
        {
            assert_eq!(a.identity, old.identity);
            assert_eq!(a.days.len(), 3);
            for (new, old) in scopes(&a.total).into_iter().zip(scopes(&old.total)) {
                assert_eq!(
                    (
                        new.registered,
                        new.population,
                        new.outside_population,
                        new.known_labels,
                        new.unknown_labels,
                        new.predicted,
                        new.unknown_prediction,
                        new.positive,
                        new.negative,
                        new.unknown_event,
                        new.not_applicable_event
                    ),
                    (
                        old.registered,
                        old.population,
                        old.outside_population,
                        old.known_labels,
                        old.unknown_labels,
                        old.predicted,
                        old.unknown_prediction,
                        old.positive,
                        old.negative,
                        old.unknown_event,
                        old.not_applicable_event
                    )
                );
                assert_eq!(
                    new.prediction_unknown_reasons,
                    old.prediction_unknown_reasons
                );
                assert_eq!(new.input_exclusions, old.input_exclusions);
                assert_eq!(new.label_exclusions, old.label_exclusions);
                assert_eq!(new.event_exclusions, old.event_exclusions);
            }
        }
        assert_eq!(serde_json::to_vec(&f.rows).unwrap(), before);
    }
}

#[test]
fn five_purposes_keep_hand_counted_unknown_and_negative_denominators_under_extreme_thresholds() {
    let f = fixture(ResearchTrack::Detector);
    for (cut, all_trigger) in [("-1000000", true), ("1000000", false)] {
        let rule = rule(&f.data, cut);
        let mut b = builder(&f.data, &rule);
        accept(&mut b, &f.rows).unwrap();
        let result = finish(&b);
        for (i, summary) in result.detection().detectors().iter().enumerate() {
            // Direct filtering over original rows and exact numeric scores, independent of the counters.
            let mut component_rows = Vec::new();
            for rows in &f.rows {
                component_rows.push(
                    rows.iter()
                        .flat_map(|r| r.components().iter().map(move |c| (r, c)))
                        .nth(i)
                        .unwrap(),
                );
            }
            for (purpose, expected_count) in [
                (Some(ResearchStage::Train), 32),
                (Some(ResearchStage::Tune), 11),
                (Some(ResearchStage::Calibration), 1),
                (Some(ResearchStage::Test), 1),
                (None, 1),
            ] {
                let selected: Vec<_> = component_rows
                    .iter()
                    .copied()
                    .filter(|(r, _)| r.original_isolation().stage == purpose)
                    .collect();
                let c = match purpose {
                    Some(s) => &summary.total.stages[&s].counts,
                    None => &summary.total.outside_partitions,
                };
                assert_eq!(c.registered, expected_count);
                assert_eq!(selected.len(), expected_count);
                let predicted = selected.iter().filter(|(_, c)| c.score.is_some()).count();
                for (_, c) in &selected {
                    if let Some(score) = &c.score {
                        assert_eq!(
                            score.parse::<Decimal>().unwrap() >= cut.parse::<Decimal>().unwrap(),
                            all_trigger
                        );
                    }
                }
                assert_eq!(c.unknown_prediction, expected_count - predicted);
                assert_eq!(
                    (c.triggered, c.not_triggered),
                    if all_trigger {
                        (predicted, 0)
                    } else {
                        (0, predicted)
                    }
                );
                let positives = selected
                    .iter()
                    .filter(|(r, _)| r.outcome().state == ComparisonOutcomeEventState::Positive)
                    .count();
                let negatives = selected
                    .iter()
                    .filter(|(r, _)| r.outcome().state == ComparisonOutcomeEventState::Negative)
                    .count();
                let eligible_positive = selected
                    .iter()
                    .filter(|(r, _)| {
                        r.outcome().evaluation_eligible
                            && r.outcome().state == ComparisonOutcomeEventState::Positive
                    })
                    .count();
                let eligible_predicted = selected
                    .iter()
                    .filter(|(r, c)| {
                        c.score.is_some()
                            && r.outcome().evaluation_eligible
                            && r.outcome().state == ComparisonOutcomeEventState::Positive
                    })
                    .count();
                assert_eq!(
                    (
                        c.positive,
                        c.negative,
                        c.eligible_positive,
                        c.predictable_eligible_positive
                    ),
                    (positives, negatives, eligible_positive, eligible_predicted)
                );
                assert_eq!(
                    c.eligible_triggered_positive,
                    if all_trigger { eligible_predicted } else { 0 }
                );
                assert_eq!(
                    c.eligible_positive_without_prediction,
                    eligible_positive - eligible_predicted
                );
                if let Some(s) = purpose {
                    let metric = &summary.total.stages[&s];
                    assert_eq!(metric.conditional_coverage.denominator, eligible_positive);
                    assert_eq!(metric.predictable_coverage.denominator, eligible_predicted);
                    if eligible_predicted > 0 {
                        assert_eq!(
                            metric.predictable_coverage.value.as_deref(),
                            Some(if all_trigger { "1" } else { "0" })
                        );
                    }
                }
            }
            assert_eq!(summary.total.all.registered, 46);
            assert_eq!(
                summary
                    .days
                    .values()
                    .map(|d| d.all.registered)
                    .sum::<usize>(),
                46
            );
        }
    }
}

#[test]
fn complete_128_plus_one_keeps_last_unknown_and_rejects_skips_duplicates_or_extra_rows() {
    let mut cases = dataset(97);
    for (i, c) in cases.iter_mut().enumerate() {
        c.unknown();
        identify(c, i);
    }
    let data = Data::new(cases, ResearchTrack::Detector);
    let rows = data.render();
    let rule = rule(&data, "-1000");
    let mut b = builder(&data, &rule);
    let initial = b.reference_visits();
    assert!(accept(&mut b, &rows).is_err());
    assert!(accept(&mut b, &rows[128..]).is_err());
    assert_eq!(b.reference_visits(), initial);
    accept(&mut b, &rows[..128]).unwrap();
    let prefix = b.reference_visits();
    assert!(b.finish(prefix, 0, &|| Ok::<(), DomainError>(())).is_err());
    assert!(accept(&mut b, &rows[..128]).is_err());
    assert_eq!(b.reference_visits(), prefix);
    accept(&mut b, &rows[128..]).unwrap();
    let expected = finish(&b);
    assert_eq!(expected.batch_roots().len(), 2);
    assert_eq!(
        expected.batch_roots().last().unwrap(),
        expected.detection().input_hash()
    );
    let json = serde_json::to_value(&expected).unwrap();
    assert_eq!(
        json.as_object()
            .unwrap()
            .keys()
            .map(String::as_str)
            .collect::<Vec<_>>(),
        vec!["content_hash", "detection", "rule", "version"]
    );
    assert!(accept(&mut b, &rows[128..]).is_err());
    for c in expected.detection().detectors() {
        assert_eq!(
            (
                c.total.all.registered,
                c.total.all.unknown_prediction,
                c.total.all.unknown_labels
            ),
            (129, 129, 129)
        );
        assert_eq!((c.total.all.triggered, c.total.all.negative), (0, 0));
    }
    assert_eq!(
        serde_json::to_vec(&finish(&b)).unwrap(),
        serde_json::to_vec(&expected).unwrap()
    );
}

#[test]
fn empty_and_unselected_models_keep_all_dates_and_bind_original_policy_even_without_changed_decisions()
 {
    for cases in [vec![], dataset(0)] {
        let data = Data::new(cases, ResearchTrack::Detector);
        let rows = data.render();
        let a = rule(&data, "100");
        let b_rule = rule(&data, "101");
        let mut a_builder = builder(&data, &a);
        let mut b_builder = builder(&data, &b_rule);
        if !rows.is_empty() {
            accept(&mut a_builder, &rows).unwrap();
            accept(&mut b_builder, &rows).unwrap();
        }
        let a_result = finish(&a_builder);
        let b_result = finish(&b_builder);
        assert_eq!(
            a_result.detection().detectors(),
            b_result.detection().detectors()
        );
        assert_ne!(
            a_result.detection().plan_hash(),
            b_result.detection().plan_hash()
        );
        assert_ne!(a_result.content_hash(), b_result.content_hash());
        assert_eq!(a_result.detection().declared_sample_count(), rows.len());
        assert_eq!(a_result.detection().detectors().len(), 8);
        for m in &a_result.detection().detectors()[2..] {
            assert!(!m.identity.predictor_available);
            assert_eq!(m.total.all.unknown_prediction, rows.len());
            assert_eq!(
                m.total.stages[&ResearchStage::Test]
                    .conditional_coverage
                    .status,
                ComparisonCoverageStatus::ModelUnavailable
            );
            assert_eq!(m.days.len(), 3);
        }
        if rows.is_empty() {
            let original = ComparisonTriggerPolicy::new(
                data.context().policy.target(),
                &threshold("3"),
                data.context().policy.outcome_event(),
                data.context().rules,
            )
            .unwrap();
            let other =
                ValidationThresholdRule::new(&original, &threshold("100"), data.context().rules)
                    .unwrap();
            let other_builder = ValidationThresholdDetectionBuilder::new(
                ComparisonDetectionContext {
                    policy: &original,
                    ..data.context()
                },
                &data.models(),
                &other,
                0,
                0,
                &|| Ok::<(), DomainError>(()),
            )
            .unwrap();
            let other = finish(&other_builder);
            assert_eq!(
                other.detection().detectors(),
                a_result.detection().detectors()
            );
            assert_ne!(
                other.detection().plan_hash(),
                a_result.detection().plan_hash()
            );
        }
    }
}

#[test]
fn binary_and_undefined_continuous_events_keep_their_original_interpretation() {
    for is_binary in [false, true] {
        let mut cases = dataset(3);
        if is_binary {
            binary(&mut cases, None, "0.5");
        }
        let policy = ComparisonTriggerPolicy::new(
            &cases[0].label.as_ref().unwrap().target,
            &threshold("2.5"),
            None,
            &ComparisonRules::baseline(),
        )
        .unwrap();
        let data = Data::with_policy(cases.clone(), ResearchTrack::Detector, policy);
        let rows = data.render();
        let rule = rule(&data, "0.5");
        let mut b = builder(&data, &rule);
        accept(&mut b, &rows).unwrap();
        let result = finish(&b);
        assert_eq!(
            result.detection().detectors(),
            reference(&data, &cases, &rule).detectors()
        );
        for detector in result.detection().detectors() {
            if !is_binary {
                assert_eq!(detector.total.all.not_applicable_event, rows.len());
                for s in detector.total.stages.values() {
                    assert_eq!(
                        s.conditional_coverage.status,
                        ComparisonCoverageStatus::NotApplicable
                    );
                    assert_eq!(s.known_false_positive_triggers, None);
                }
            } else {
                assert_eq!(detector.total.all.not_applicable_event, 0);
            }
        }
    }
}

#[test]
fn wrong_policy_model_order_or_last_sample_never_advances_and_inputs_remain_original() {
    let f = fixture(ResearchTrack::Detector);
    let rule = rule(&f.data, "1.25");
    let mut good = builder(&f.data, &rule);
    accept(&mut good, &f.rows).unwrap();
    let expected = finish(&good);
    let mut b = builder(&f.data, &rule);
    let visits = b.reference_visits();
    let mut swapped = f.rows.clone();
    swapped.last_mut().unwrap().swap(1, 2);
    let mut duplicate = f.rows.clone();
    *duplicate.last_mut().unwrap() = f.rows[0].clone();
    let different = f.data.render_cases(&f.cases, rule.policy());
    for bad in [swapped, duplicate, different] {
        assert!(accept(&mut b, &bad).is_err());
        assert_eq!(b.reference_visits(), visits);
        assert!(b.finish(visits, 0, &|| Ok::<(), DomainError>(())).is_err());
    }
    let mut models = f.data.models();
    models.swap(1, 2);
    assert!(
        ValidationThresholdDetectionBuilder::new(f.data.context(), &models, &rule, 0, 0, &|| Ok::<
            (),
            DomainError,
        >(
            ()
        ))
        .is_err()
    );
    assert!(
        ValidationThresholdDetectionBuilder::new(
            ComparisonDetectionContext {
                policy: rule.policy(),
                ..f.data.context()
            },
            &f.data.models(),
            &rule,
            0,
            0,
            &|| Ok::<(), DomainError>(())
        )
        .is_err()
    );
    accept(&mut b, &f.rows).unwrap();
    assert_eq!(
        serde_json::to_vec(&finish(&b)).unwrap(),
        serde_json::to_vec(&expected).unwrap()
    );
}

#[test]
fn preparation_failure_retains_complete_reason_and_denominators_under_new_threshold() {
    let f = fixture(ResearchTrack::Detector);
    let context = f.data.context();
    let rule = rule(&f.data, "-1000");
    let failure = ComparisonCandidateFailure {
        stage: ComparisonCandidateFailureStage::Statistics,
        batch: Some(0),
        error: DomainError::new(
            "numerical_failure",
            "synthetic_statistics",
            &"x".repeat(16 * 1024),
        ),
    };
    let mut models = f.data.models();
    let ComparisonTriggerModel::Linear { model, selection } = models[1] else {
        panic!("linear fixture")
    };
    models[1] = ComparisonTriggerModel::PreparationFailure(ComparisonTriggerFailure {
        target: context.policy.target(),
        baseline: ResearchBaseline::B1,
        track: context.track,
        registered_samples: context.samples.len(),
        schema_hash: context.schema.content_hash(),
        model_hash: model.content_hash(),
        tuning_hash: selection.content_hash(),
        failure: &failure,
    });
    let mut rows = f.rows.clone();
    for (c, r) in f.cases.iter().zip(&mut rows) {
        r[1] = evaluate_trigger(
            context.policy,
            models[1],
            context.schema,
            row(c),
            &c.sources,
            context.rules,
        )
        .unwrap();
    }
    let before = serde_json::to_vec(&rows).unwrap();
    let mut b = ValidationThresholdDetectionBuilder::new(context, &models, &rule, 0, 0, &|| {
        Ok::<(), DomainError>(())
    })
    .unwrap();
    accept(&mut b, &rows).unwrap();
    let actual = finish(&b);
    let failed = &actual.detection().detectors()[2];
    assert!(!failed.identity.predictor_available);
    assert_eq!(
        (
            failed.total.all.registered,
            failed.total.all.unknown_prediction,
            failed.total.all.triggered
        ),
        (46, 46, 0)
    );
    assert_eq!(
        failed.total.all.prediction_unknown_reasons
            [&ComparisonTriggerUnknown::PreparationNumericalFailure],
        46
    );
    let mut normal = builder(&f.data, &rule);
    accept(&mut normal, &f.rows).unwrap();
    let normal = finish(&normal);
    for (i, (a, b)) in actual
        .detection()
        .detectors()
        .iter()
        .zip(normal.detection().detectors())
        .enumerate()
    {
        if i != 2 {
            assert_eq!(a, b);
        } else {
            assert_eq!(a.total.all.eligible_positive, b.total.all.eligible_positive);
        }
    }
    assert_eq!(serde_json::to_vec(&rows).unwrap(), before);
}

#[test]
fn shared_byte_and_visit_limits_and_last_cancellation_leave_the_original_prefix_usable() {
    let f = fixture(ResearchTrack::Detector);
    let rule = rule(&f.data, "1.25");
    let maximum = ValidationRules::baseline().maximum_frozen_bytes;
    let max_visits = ValidationRules::baseline().maximum_visits;
    let rows: Vec<_> = f.rows.iter().map(Vec::as_slice).collect();
    let mut b = builder(&f.data, &rule);
    let initial = b.reference_visits();
    let calls = AtomicUsize::new(0);
    b.accept_rows(&rows, initial, 0, &|| {
        calls.fetch_add(1, Ordering::Relaxed);
        Ok::<(), DomainError>(())
    })
    .unwrap();
    let total_calls = calls.load(Ordering::Relaxed);
    let cost = b.reference_visits() - initial;
    let expected = finish(&b);
    for cancel in [1, total_calls / 2, total_calls] {
        let mut b = builder(&f.data, &rule);
        let initial = b.reference_visits();
        let calls = AtomicUsize::new(0);
        let error = b
            .accept_rows(&rows, initial, 0, &|| {
                if calls.fetch_add(1, Ordering::Relaxed) + 1 == cancel {
                    Err(conflict("synthetic_cancel"))
                } else {
                    Ok::<(), DomainError>(())
                }
            })
            .unwrap_err();
        assert_eq!(error.field, "synthetic_cancel");
        assert_eq!(b.reference_visits(), initial);
        accept(&mut b, &f.rows).unwrap();
        assert_eq!(finish(&b).content_hash(), expected.content_hash());
    }
    let mut b = builder(&f.data, &rule);
    for (prefix, reserved) in [
        (initial - 1, 0),
        (initial, maximum),
        (max_visits - cost + 1, 0),
    ] {
        assert!(
            b.accept_rows(&rows, prefix, reserved, &|| Ok::<(), DomainError>(()))
                .is_err()
        );
        assert_eq!(b.reference_visits(), initial);
    }
    b.accept_rows(&rows, max_visits - cost, 0, &|| Ok::<(), DomainError>(()))
        .unwrap();
    assert_eq!(b.reference_visits(), max_visits);
    assert!(
        b.finish(max_visits, 0, &|| Ok::<(), DomainError>(()))
            .is_err()
    );
    // Determine the public batch admission boundary, then prove exact boundary and one extra byte.
    let mut low = 0;
    let mut high = maximum;
    while low + 1 < high {
        let mid = low + (high - low) / 2;
        let mut probe = builder(&f.data, &rule);
        if probe
            .accept_rows(&rows, probe.reference_visits(), mid, &|| {
                Ok::<(), DomainError>(())
            })
            .is_ok()
        {
            low = mid;
        } else {
            high = mid;
        }
    }
    let mut b = builder(&f.data, &rule);
    let initial = b.reference_visits();
    assert!(
        b.accept_rows(&rows, initial, high, &|| Ok::<(), DomainError>(()))
            .is_err()
    );
    assert_eq!(b.reference_visits(), initial);
    b.accept_rows(&rows, initial, low, &|| Ok::<(), DomainError>(()))
        .unwrap();
    assert_eq!(finish(&b).content_hash(), expected.content_hash());
    assert!(
        b.finish(b.reference_visits(), maximum, &|| Ok::<(), DomainError>(()))
            .is_err()
    );
    let calls = AtomicUsize::new(0);
    b.finish(b.reference_visits(), 0, &|| {
        calls.fetch_add(1, Ordering::Relaxed);
        Ok::<(), DomainError>(())
    })
    .unwrap();
    let end = calls.load(Ordering::Relaxed);
    let calls = AtomicUsize::new(0);
    assert!(
        b.finish(
            b.reference_visits(),
            0,
            &|| if calls.fetch_add(1, Ordering::Relaxed) + 1 == end {
                Err(conflict("synthetic_cancel"))
            } else {
                Ok::<(), DomainError>(())
            }
        )
        .is_err()
    );
    assert_eq!(finish(&b).content_hash(), expected.content_hash());
    for (reserved, visits) in [(maximum, 0), (0, max_visits)] {
        assert!(
            ValidationThresholdDetectionBuilder::new(
                f.data.context(),
                &f.data.models(),
                &rule,
                visits,
                reserved,
                &|| Ok::<(), DomainError>(())
            )
            .is_err()
        );
    }
}
