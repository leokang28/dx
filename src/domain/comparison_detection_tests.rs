//! Synthetic declarations and numeric controls. Original experiment/page proof is task 2.12b.
use super::*;
use crate::domain::{
    comparison_b0::{ComparisonB0Model, tests::build},
    comparison_cohorts::tests::{Case, case},
    comparison_linear::ComparisonLinearCandidates,
    comparison_rules::ComparisonThreshold,
    comparison_scaling::tests::{identify, row, value},
    comparison_statistics::tests::{dependencies, label, stage},
    comparison_trigger::{ComparisonTriggerUnknown, evaluate_trigger},
    comparison_tuning::{
        ComparisonTuningSelection,
        tests::{Fixture, dataset},
    },
    research_capabilities::ResearchFeatureFamily,
    research_partitions::ResearchStage,
    research_request::ResearchComparison,
};
use chrono::Duration;

pub(crate) struct Data {
    cases: Vec<Case>,
    template: Case,
    track: ResearchTrack,
    policy: ComparisonTriggerPolicy,
    b0: ComparisonB0Model,
    linear: Vec<(ComparisonLinearCandidates, ComparisonTuningSelection)>,
    expected: Vec<ComparisonDetectionSample>,
    dates: Vec<NaiveDate>,
    rules: ComparisonRules,
}
impl Data {
    pub(crate) fn new(cases: Vec<Case>, track: ResearchTrack) -> Self {
        let template = cases.first().cloned().unwrap_or_else(|| case(&[]));
        let rules = ComparisonRules::baseline();
        let policy = ComparisonTriggerPolicy::new(
            &template.label.as_ref().unwrap().target,
            &ComparisonThreshold {
                comparison: ResearchComparison::Ge,
                threshold: "2.5".into(),
            },
            Some(&ComparisonThreshold {
                comparison: ResearchComparison::Ge,
                threshold: "2".into(),
            }),
            &rules,
        )
        .unwrap();
        Self::with_policy(cases, track, policy)
    }
    pub(crate) fn with_policy(
        cases: Vec<Case>,
        track: ResearchTrack,
        policy: ComparisonTriggerPolicy,
    ) -> Self {
        let template = cases.first().cloned().unwrap_or_else(|| case(&[]));
        let rules = ComparisonRules::baseline();
        let b0 = build(&cases, track, 128).unwrap();
        let mut linear = vec![];
        for baseline in ResearchBaseline::ALL.into_iter().skip(1) {
            let f = Fixture::with(cases.clone(), dependencies(&cases), baseline, track);
            linear.push((f.model.clone(), f.select()));
        }
        let expected = cases
            .iter()
            .map(|c| ComparisonDetectionSample {
                sample_id: c.isolation.interval.sample_id.clone(),
                trigger_at: c.context.trigger_at,
            })
            .collect();
        let first_date = date(template.context.trigger_at);
        let dates = vec![
            first_date,
            first_date + Duration::days(3),
            first_date + Duration::days(4),
        ];
        Self {
            cases,
            template,
            track,
            policy,
            b0,
            linear,
            expected,
            dates,
            rules,
        }
    }
    pub(crate) fn models(&self) -> Vec<ComparisonTriggerModel<'_>> {
        std::iter::once(ComparisonTriggerModel::B0(&self.b0))
            .chain(
                self.linear
                    .iter()
                    .map(|(model, selection)| ComparisonTriggerModel::Linear { model, selection }),
            )
            .collect()
    }
    pub(crate) fn context(&self) -> ComparisonDetectionContext<'_> {
        ComparisonDetectionContext {
            policy: &self.policy,
            schema: &self.template.schema,
            track: self.track,
            samples: &self.expected,
            source_dates: &self.dates,
            rules: &self.rules,
        }
    }
    pub(crate) fn render(&self) -> Vec<Vec<ComparisonTriggerRow>> {
        self.render_cases(&self.cases, &self.policy)
    }
    pub(crate) fn render_cases(
        &self,
        cases: &[Case],
        policy: &ComparisonTriggerPolicy,
    ) -> Vec<Vec<ComparisonTriggerRow>> {
        cases
            .iter()
            .map(|c| {
                self.models()
                    .into_iter()
                    .map(|model| {
                        evaluate_trigger(
                            policy,
                            model,
                            &self.template.schema,
                            row(c),
                            &c.sources,
                            &self.rules,
                        )
                        .unwrap()
                    })
                    .collect()
            })
            .collect()
    }
    pub(crate) fn finish(&self, rows: &[Vec<ComparisonTriggerRow>]) -> ComparisonDetectionSummary {
        let mut builder = ComparisonDetectionBuilder::new(self.context(), &self.models()).unwrap();
        for batch in rows.chunks(128) {
            builder.accept(batch).unwrap();
        }
        builder.finish().unwrap()
    }
}

pub(crate) fn mixed() -> Vec<Case> {
    let mut cases = dataset(14);
    value(&mut cases[40], 0, "1");
    label(&mut cases[40], "3");
    cases[40].missing("price_momentum_5");
    value(&mut cases[41], 0, "0");
    label(&mut cases[41], "3");
    value(&mut cases[42], 0, "1");
    label(&mut cases[42], "1");
    value(&mut cases[43], 0, "1");
    cases[43].unknown();
    identify(&mut cases[43], 43);
    value(&mut cases[44], 0, "1");
    label(&mut cases[44], "3");
    let c = &mut cases[44];
    c.policy.embargo_sessions = 1;
    c.parts.train.start = c.context.trigger_at - Duration::days(1);
    c.parts.train.end = c.context.trigger_at;
    c.parts.train.label_read_as_of = c.context.trigger_at;
    c.parts.tune.start = c.context.trigger_at;
    c.isolate(true);
    identify(c, 44);
    value(&mut cases[45], 0, "1");
    label(&mut cases[45], "3");
    cases[45].isolate(false);
    identify(&mut cases[45], 45);
    cases
}
fn b1(summary: &ComparisonDetectionSummary) -> &ComparisonDetectorSummary {
    &summary.detectors()[2]
}
fn invariant(c: &ComparisonDetectionCounts) {
    assert_eq!(c.registered, c.population + c.outside_population);
    assert_eq!(c.registered, c.known_labels + c.unknown_labels);
    assert_eq!(c.registered, c.predicted + c.unknown_prediction);
    assert_eq!(
        c.registered,
        c.positive + c.negative + c.unknown_event + c.not_applicable_event
    );
    assert_eq!(c.predicted, c.triggered + c.not_triggered);
    assert_eq!(
        c.triggered,
        c.triggered_positive
            + c.triggered_negative
            + c.triggered_unknown
            + c.triggered_not_applicable
    );
    assert_eq!(
        c.eligible_positive,
        c.eligible_triggered_positive
            + c.eligible_not_triggered_positive
            + c.eligible_positive_without_prediction
    );
    assert_eq!(
        c.predictable_eligible_positive,
        c.eligible_triggered_positive + c.eligible_not_triggered_positive
    );
}

#[test]
fn comparison_detection_hand_counts_preserve_missing_positives_unknown_results_and_embargo() {
    let data = Data::new(mixed(), ResearchTrack::Detector);
    let rows = data.render();
    let summary = data.finish(&rows);
    let model = b1(&summary);
    let metrics = &model.total.stages[&ResearchStage::Tune];
    let c = &metrics.counts;
    assert_eq!(
        (c.registered, c.population, c.outside_population),
        (14, 13, 1)
    );
    assert_eq!(
        (
            c.known_labels,
            c.unknown_labels,
            c.predicted,
            c.unknown_prediction
        ),
        (13, 1, 12, 2)
    );
    assert_eq!(
        (
            c.triggered,
            c.not_triggered,
            c.positive,
            c.negative,
            c.unknown_event
        ),
        (7, 5, 8, 5, 1)
    );
    assert_eq!(
        (
            c.eligible_positive,
            c.predictable_eligible_positive,
            c.eligible_positive_without_prediction,
            c.eligible_not_triggered_positive
        ),
        (6, 5, 1, 1)
    );
    assert_eq!(
        (
            c.eligible_triggered_positive,
            c.eligible_triggered_negative,
            c.triggered_unknown,
            c.evaluation_excluded_triggers
        ),
        (4, 1, 1, 2)
    );
    assert_eq!(
        metrics.conditional_coverage,
        ComparisonCoverage {
            status: ComparisonCoverageStatus::IncompletePredictions,
            numerator: 4,
            denominator: 6,
            value: Some("0.666666666667".into())
        }
    );
    assert_eq!(
        metrics.predictable_coverage,
        ComparisonCoverage {
            status: ComparisonCoverageStatus::Available,
            numerator: 4,
            denominator: 5,
            value: Some("0.8".into())
        }
    );
    assert_eq!(metrics.known_false_positive_triggers, Some(1));
    assert_eq!(
        c.prediction_unknown_reasons[&ComparisonTriggerUnknown::InputExcluded],
        2
    );
    assert_eq!(
        model.days[&data.dates[0]].stages[&ResearchStage::Tune],
        *metrics
    );
    assert_eq!(summary.declared_sample_count(), 46);
    assert_eq!(summary.detectors().len(), 8);
    for model in summary.detectors() {
        invariant(&model.total.all);
        for stage in model.total.stages.values() {
            invariant(&stage.counts);
        }
        invariant(&model.total.outside_partitions);
        assert_eq!(model.total.all.registered, 46);
    }
    assert_eq!(summary, data.finish(&rows));
    assert!(!summary.research_eligible());
    assert!(
        summary
            .limitations()
            .iter()
            .any(|l| l == "registered_candidate_union_not_whole_market")
    );
}

#[test]
fn comparison_detection_empty_source_days_and_four_stages_are_never_omitted() {
    let data = Data::new(dataset(8), ResearchTrack::Detector);
    let summary = data.finish(&data.render());
    for model in summary.detectors() {
        assert_eq!(model.days.keys().copied().collect::<Vec<_>>(), data.dates);
        assert_eq!(model.total.stages.len(), 4);
        assert_eq!(
            model.total.stages[&ResearchStage::Train].counts.registered,
            32
        );
        assert_eq!(
            model.total.stages[&ResearchStage::Train].counts.in_sample,
            32
        );
        for date in &data.dates[1..] {
            let day = &model.days[date];
            assert_eq!(day.all.registered, 0);
            for stage in day.stages.values() {
                assert_eq!(stage.counts.registered, 0);
                assert_eq!(
                    stage.conditional_coverage.status,
                    ComparisonCoverageStatus::NoPositiveDenominator
                );
                assert_eq!(stage.conditional_coverage.value, None);
                assert_eq!(stage.known_false_positive_triggers, Some(0));
            }
        }
    }
}

#[test]
fn comparison_detection_zero_samples_keep_eight_unavailable_components_and_all_days() {
    let data = Data::new(vec![], ResearchTrack::Detector);
    let builder = ComparisonDetectionBuilder::new(data.context(), &data.models()).unwrap();
    let summary = builder.finish().unwrap();
    assert_eq!(summary.declared_sample_count(), 0);
    assert_eq!(summary.detectors().len(), 8);
    for model in summary.detectors() {
        assert!(!model.identity.predictor_available);
        assert_eq!(model.days.len(), 3);
        assert_eq!(model.total.all.registered, 0);
        for stage in model.total.stages.values() {
            assert_eq!(
                stage.conditional_coverage.status,
                ComparisonCoverageStatus::ModelUnavailable
            );
            assert_eq!(stage.conditional_coverage.value, None);
        }
    }
    let mut builder = ComparisonDetectionBuilder::new(data.context(), &data.models()).unwrap();
    assert!(builder.accept(&[]).is_err());
    assert_eq!(builder.finish().unwrap(), summary);
}

#[test]
fn comparison_detection_undefined_events_keep_triggers_but_no_ratios_or_false_positives() {
    let mut data = Data::new(mixed(), ResearchTrack::Detector);
    data.policy = ComparisonTriggerPolicy::new(
        data.policy.target(),
        data.policy.score_threshold(),
        None,
        &data.rules,
    )
    .unwrap();
    let summary = data.finish(&data.render());
    for model in summary.detectors() {
        for m in model.total.stages.values() {
            assert_eq!(
                m.conditional_coverage.status,
                ComparisonCoverageStatus::NotApplicable
            );
            assert_eq!(m.conditional_coverage.value, None);
            assert_eq!(m.predictable_coverage.value, None);
            assert_eq!(m.known_false_positive_triggers, None);
            assert_eq!(m.counts.not_applicable_event, m.counts.registered);
        }
    }
    assert_eq!(
        b1(&summary).total.stages[&ResearchStage::Tune]
            .counts
            .triggered,
        7
    );
    assert_eq!(
        b1(&summary).total.stages[&ResearchStage::Tune]
            .counts
            .triggered_not_applicable,
        7
    );
}

#[test]
fn comparison_detection_zero_hits_with_positive_denominator_differ_from_empty_denominator() {
    let mut data = Data::new(dataset(8), ResearchTrack::Detector);
    data.policy = ComparisonTriggerPolicy::new(
        data.policy.target(),
        &ComparisonThreshold {
            comparison: ResearchComparison::Gt,
            threshold: "100".into(),
        },
        data.policy.outcome_event(),
        &data.rules,
    )
    .unwrap();
    let summary = data.finish(&data.render());
    let tune = &b1(&summary).total.stages[&ResearchStage::Tune];
    assert_eq!(
        tune.conditional_coverage.status,
        ComparisonCoverageStatus::Available
    );
    assert_eq!(
        (
            tune.conditional_coverage.numerator,
            tune.conditional_coverage.denominator
        ),
        (0, 4)
    );
    assert_eq!(tune.conditional_coverage.value.as_deref(), Some("0"));
    assert_eq!(tune.counts.eligible_not_triggered_positive, 4);
    let empty = &b1(&summary).total.stages[&ResearchStage::Test];
    assert_eq!(
        empty.conditional_coverage.status,
        ComparisonCoverageStatus::NoPositiveDenominator
    );
    assert_eq!(empty.conditional_coverage.value, None);
}

#[test]
fn comparison_detection_no_selected_model_is_not_zero_coverage_b0_still_has_two_controls() {
    let data = Data::new(dataset(0), ResearchTrack::Detector);
    let summary = data.finish(&data.render());
    for model in &summary.detectors()[2..] {
        let train = &model.total.stages[&ResearchStage::Train];
        assert_eq!(train.counts.eligible_positive, 16);
        assert_eq!(train.counts.unknown_prediction, 32);
        assert_eq!(train.conditional_coverage.denominator, 16);
        assert_eq!(
            train.conditional_coverage.status,
            ComparisonCoverageStatus::ModelUnavailable
        );
        assert_eq!(train.conditional_coverage.value, None);
        assert_eq!(train.known_false_positive_triggers, None);
    }
    assert!(summary.detectors()[0].identity.predictor_available);
    assert!(summary.detectors()[1].identity.predictor_available);
    assert_eq!(summary.detectors()[0].total.all.predicted, 32);
    assert_eq!(summary.detectors()[0].total.all.triggered, 0);
    assert!(summary.detectors()[1].total.all.triggered > 0);
    assert_ne!(
        summary.detectors()[0].identity.component,
        summary.detectors()[1].identity.component
    );
}

#[test]
fn comparison_detection_unsupported_keeps_denominators_without_claiming_a_measured_rate() {
    let mut cases = dataset(8);
    let unsupported = case(&[ResearchFeatureFamily::HistoricalConcept]);
    for c in &mut cases {
        c.capabilities = unsupported.capabilities.clone();
        c.schema = unsupported.schema.clone();
    }
    let data = Data::new(cases, ResearchTrack::Detector);
    let summary = data.finish(&data.render());
    let model = &summary.detectors()[4];
    assert_eq!(model.identity.baseline, ResearchBaseline::B3);
    assert_eq!(
        model.identity.original_capability.status,
        ResearchCapabilityStatus::Unsupported
    );
    let tune = &model.total.stages[&ResearchStage::Tune];
    assert_eq!(tune.conditional_coverage.denominator, 4);
    assert_eq!(
        tune.conditional_coverage.status,
        ComparisonCoverageStatus::Unsupported
    );
    assert_eq!(tune.conditional_coverage.value, None);
    assert_eq!(model.total.all.registered, 40);
    assert_eq!(
        b1(&summary).total.stages[&ResearchStage::Tune]
            .conditional_coverage
            .value
            .as_deref(),
        Some("1")
    );
}

#[test]
fn comparison_detection_common_and_detector_have_distinct_prediction_subsets_same_events() {
    let mut cases = dataset(10);
    cases[40].missing("news_event_count");
    label(&mut cases[40], "3");
    value(&mut cases[40], 0, "1");
    let common = Data::new(cases.clone(), ResearchTrack::Common);
    let detector = Data::new(cases, ResearchTrack::Detector);
    let c = common.finish(&common.render());
    let d = detector.finish(&detector.render());
    let c = &b1(&c).total.stages[&ResearchStage::Tune];
    let d = &b1(&d).total.stages[&ResearchStage::Tune];
    assert_eq!(c.counts.eligible_positive, d.counts.eligible_positive);
    assert_eq!(c.counts.eligible_positive_without_prediction, 1);
    assert_eq!(d.counts.eligible_positive_without_prediction, 0);
    assert_eq!(
        c.conditional_coverage.status,
        ComparisonCoverageStatus::IncompletePredictions
    );
    assert_eq!(
        d.conditional_coverage.status,
        ComparisonCoverageStatus::Available
    );
}

#[test]
fn comparison_detection_rejected_rows_model_order_and_mixed_labels_do_not_advance_prefix() {
    let data = Data::new(dataset(8), ResearchTrack::Detector);
    let rows = data.render();
    let mut builder = ComparisonDetectionBuilder::new(data.context(), &data.models()).unwrap();
    assert!(builder.accept(&rows[..39]).is_err());
    let mut changed = rows.clone();
    changed[39].pop();
    assert!(builder.accept(&changed).is_err());
    let mut changed = rows.clone();
    changed[39].swap(0, 1);
    assert!(builder.accept(&changed).is_err());
    let mut changed = rows.clone();
    changed.swap(0, 1);
    assert!(builder.accept(&changed).is_err());
    let mut cases = data.cases.clone();
    label(&mut cases[39], "7");
    let alternate = data.render_cases(&cases, &data.policy);
    let mut changed = rows.clone();
    changed[39][6] = alternate[39][6].clone();
    assert!(builder.accept(&changed).is_err());
    // Same baseline/schema/target and original row, but a different immutable fitted model.
    let mut different_training = data.cases.clone();
    label(&mut different_training[0], "9");
    let other_b0 = build(&different_training, data.track, 128).unwrap();
    let mut changed = rows.clone();
    changed[39][0] = evaluate_trigger(
        &data.policy,
        ComparisonTriggerModel::B0(&other_b0),
        &data.template.schema,
        row(&data.cases[39]),
        &data.cases[39].sources,
        &data.rules,
    )
    .unwrap();
    assert!(builder.accept(&changed).is_err());
    let other_policy = ComparisonTriggerPolicy::new(
        data.policy.target(),
        &ComparisonThreshold {
            comparison: ResearchComparison::Ge,
            threshold: "1".into(),
        },
        data.policy.outcome_event(),
        &data.rules,
    )
    .unwrap();
    assert!(
        builder
            .accept(&data.render_cases(&data.cases, &other_policy))
            .is_err()
    );
    builder.accept(&rows).unwrap();
    assert!(builder.accept(&rows).is_err());
    assert_eq!(builder.finish().unwrap(), data.finish(&rows));
}

#[test]
fn comparison_detection_fixed_model_set_target_track_count_and_selection_are_binding() {
    let data = Data::new(dataset(8), ResearchTrack::Detector);
    let models = data.models();
    assert!(ComparisonDetectionBuilder::new(data.context(), &models[..6]).is_err());
    let mut swapped = models.clone();
    swapped.swap(1, 2);
    assert!(ComparisonDetectionBuilder::new(data.context(), &swapped).is_err());
    let mut context = data.context();
    context.track = ResearchTrack::Common;
    assert!(ComparisonDetectionBuilder::new(context, &models).is_err());
    let mut context = data.context();
    context.samples = &data.expected[..39];
    assert!(ComparisonDetectionBuilder::new(context, &models).is_err());
    let mut target = data.policy.target().clone();
    target.horizon = 3;
    let wrong =
        ComparisonTriggerPolicy::new(&target, data.policy.score_threshold(), None, &data.rules)
            .unwrap();
    let mut context = data.context();
    context.policy = &wrong;
    assert!(ComparisonDetectionBuilder::new(context, &models).is_err());
    let mut models = models.clone();
    models[1] = ComparisonTriggerModel::Linear {
        model: &data.linear[0].0,
        selection: &data.linear[1].1,
    };
    assert!(ComparisonDetectionBuilder::new(data.context(), &models).is_err());
}

#[test]
fn comparison_detection_declared_source_dates_ids_and_sample_budgets_are_exact() {
    let data = Data::new(dataset(8), ResearchTrack::Detector);
    let models = data.models();
    for dates in [
        vec![],
        vec![data.dates[0], data.dates[0]],
        vec![data.dates[1], data.dates[0]],
        vec![data.dates[1]],
    ] {
        let mut context = data.context();
        context.source_dates = &dates;
        assert!(ComparisonDetectionBuilder::new(context, &models).is_err());
    }
    let mut duplicated = data.expected.clone();
    duplicated[1] = duplicated[0].clone();
    let mut context = data.context();
    context.samples = &duplicated;
    assert!(ComparisonDetectionBuilder::new(context, &models).is_err());
    let dates = (0..253)
        .map(|i| data.dates[0] + Duration::days(i))
        .collect::<Vec<_>>();
    let mut context = data.context();
    context.source_dates = &dates;
    assert_eq!(
        ComparisonDetectionBuilder::new(context, &models)
            .err()
            .unwrap()
            .code,
        "capacity_exceeded"
    );
    let samples = vec![data.expected[0].clone(); 65537];
    let mut context = data.context();
    context.samples = &samples;
    assert_eq!(
        ComparisonDetectionBuilder::new(context, &models)
            .err()
            .unwrap()
            .code,
        "capacity_exceeded"
    );
    // Date classification is Shanghai, including an exact UTC date crossing.
    let at: DateTime<Utc> = "2026-11-12T16:00:00Z".parse().unwrap();
    assert_eq!(date(at), NaiveDate::from_ymd_opt(2026, 11, 13).unwrap());
    assert_eq!(
        date(at - Duration::microseconds(1)),
        NaiveDate::from_ymd_opt(2026, 11, 12).unwrap()
    );
}

#[test]
fn comparison_detection_crosses_128_rows_and_requires_last_unknown_sample() {
    let mut cases = dataset(97); //129 complete original slots.
    for (i, c) in cases.iter_mut().enumerate() {
        c.unknown();
        identify(c, i);
    }
    let data = Data::new(cases, ResearchTrack::Detector);
    let rows = data.render();
    let mut incomplete = ComparisonDetectionBuilder::new(data.context(), &data.models()).unwrap();
    incomplete.accept(&rows[..128]).unwrap();
    assert!(incomplete.finish().is_err());
    let mut builder = ComparisonDetectionBuilder::new(data.context(), &data.models()).unwrap();
    assert_eq!(
        builder.accept(&rows).err().unwrap().code,
        "capacity_exceeded"
    );
    assert!(builder.accept(&rows[128..]).is_err());
    builder.accept(&rows[..128]).unwrap();
    assert!(builder.accept(&rows[..128]).is_err());
    builder.accept(&rows[128..]).unwrap();
    let summary = builder.finish().unwrap();
    for model in summary.detectors() {
        assert_eq!(
            (
                model.total.all.registered,
                model.total.all.unknown_labels,
                model.total.all.unknown_prediction
            ),
            (129, 129, 129)
        );
        assert_eq!(model.total.all.negative, 0);
        assert_eq!(model.total.all.eligible_triggered_negative, 0);
    }
    assert_eq!(summary, data.finish(&rows));
}

#[test]
fn comparison_detection_partitions_and_outside_rows_never_merge_into_test_performance() {
    let data = Data::new(dataset(8), ResearchTrack::Detector);
    let mut cases = data.cases.clone();
    stage(&mut cases[32], ResearchStage::Calibration);
    stage(&mut cases[33], ResearchStage::Test);
    let c = &mut cases[34];
    *c = case(&[]);
    c.parts.train.start = c.context.trigger_at + Duration::days(1);
    c.label = None;
    c.isolate(true);
    identify(c, 34);
    let summary = data.finish(&data.render_cases(&cases, &data.policy));
    for model in summary.detectors() {
        assert_eq!(
            model.total.stages[&ResearchStage::Train].counts.registered,
            32
        );
        assert_eq!(
            model.total.stages[&ResearchStage::Tune].counts.registered,
            5
        );
        assert_eq!(
            model.total.stages[&ResearchStage::Calibration]
                .counts
                .registered,
            1
        );
        assert_eq!(
            model.total.stages[&ResearchStage::Test].counts.registered,
            1
        );
        assert_eq!(model.total.outside_partitions.registered, 1);
        assert_eq!(model.total.outside_partitions.unknown_prediction, 1);
        assert_eq!(model.total.all.registered, 40);
    }
}

#[test]
fn comparison_detection_whole_seven_model_sample_budget_rejects_atomically_without_truncation() {
    let data = Data::new(dataset(8), ResearchTrack::Detector);
    let rows = data.render();
    let mut cases = data.cases.clone();
    cases[39].unknown();
    cases[39]
        .label
        .as_mut()
        .unwrap()
        .reasons
        .push("x".repeat(200_000));
    let label = cases[39].label.as_mut().unwrap();
    label.content_hash = label.fingerprint().unwrap();
    cases[39].isolate(true);
    identify(&mut cases[39], 39);
    let large = data.render_cases(&cases, &data.policy);
    for row in &large[39] {
        assert!(serde_json::to_vec(row).unwrap().len() < data.rules.maximum_sample_bytes);
    }
    assert!(serde_json::to_vec(&large[39]).unwrap().len() > data.rules.maximum_sample_bytes);
    let mut builder = ComparisonDetectionBuilder::new(data.context(), &data.models()).unwrap();
    assert_eq!(
        builder.accept(&large).err().unwrap().code,
        "capacity_exceeded"
    );
    builder.accept(&rows).unwrap();
    assert_eq!(builder.finish().unwrap(), data.finish(&rows));
}

#[test]
fn comparison_detection_preparation_failure_preserves_full_denominators_and_other_controls() {
    use crate::domain::{
        comparison_linear::{ComparisonCandidateFailure, ComparisonCandidateFailureStage},
        comparison_trigger::ComparisonTriggerFailure,
    };
    let data = Data::new(mixed(), ResearchTrack::Detector);
    let reference = data.render();
    let expected = data.finish(&reference);
    let failure = ComparisonCandidateFailure {
        stage: ComparisonCandidateFailureStage::Statistics,
        batch: Some(0),
        error: DomainError::new("numerical_failure", "synthetic_statistics", "overflow"),
    };
    let mut models = data.models();
    models[1] = ComparisonTriggerModel::PreparationFailure(ComparisonTriggerFailure {
        target: data.policy.target(),
        baseline: ResearchBaseline::B1,
        track: data.track,
        registered_samples: data.cases.len(),
        schema_hash: data.template.schema.content_hash(),
        model_hash: data.linear[0].0.content_hash(),
        tuning_hash: data.linear[0].1.content_hash(),
        failure: &failure,
    });
    let mut rows = reference.clone();
    for (c, r) in data.cases.iter().zip(&mut rows) {
        r[1] = evaluate_trigger(
            &data.policy,
            models[1],
            &data.template.schema,
            row(c),
            &c.sources,
            &data.rules,
        )
        .unwrap();
        assert_eq!(r[1].original_label(), c.label.as_ref());
    }
    let mut builder = ComparisonDetectionBuilder::new(data.context(), &models).unwrap();
    builder.accept(&rows).unwrap();
    let actual = builder.finish().unwrap();
    assert_eq!(actual.detectors().len(), 8);
    for (i, (actual, expected)) in actual
        .detectors()
        .iter()
        .zip(expected.detectors())
        .enumerate()
    {
        if i != 2 {
            assert_eq!(actual, expected);
            continue;
        }
        assert!(!actual.identity.predictor_available);
        assert_eq!(actual.total.all.registered, expected.total.all.registered);
        assert_eq!(
            actual.total.all.eligible_positive,
            expected.total.all.eligible_positive
        );
        assert_eq!(
            actual.total.all.unknown_prediction,
            actual.total.all.registered
        );
        assert_eq!(actual.total.all.predicted, 0);
        invariant(&actual.total.all);
    }
}

#[test]
fn comparison_detection_caller_reservation_is_checked_before_metadata_clone() {
    let data = Data::new(mixed(), ResearchTrack::Detector);
    for reserved in [data.rules.maximum_frozen_bytes, usize::MAX] {
        let result =
            ComparisonDetectionBuilder::new_reserved(data.context(), &data.models(), reserved);
        assert!(matches!(result, Err(e) if e.code == "capacity_exceeded"));
    }
    let rows = data.render();
    let expected = data.finish(&rows);
    let mut actual =
        ComparisonDetectionBuilder::new_reserved(data.context(), &data.models(), 1024).unwrap();
    assert!(
        actual
            .retained_bytes(data.rules.maximum_frozen_bytes)
            .unwrap()
            > 0
    );
    actual.accept(&rows).unwrap();
    assert_eq!(actual.finish().unwrap(), expected);
}

#[test]
fn comparison_detection_original_serialization_identity_fixture() {
    use crate::domain::comparison_delay::{ComparisonDelayBuilder, ComparisonDelayInput};
    let data = Data::new(mixed(), ResearchTrack::Detector);
    let rows = data.render();
    let detection = data.finish(&rows);
    let inputs: Vec<_> = rows
        .iter()
        .map(|r| ComparisonDelayInput {
            episode_id: r[0].sample_id(),
            snapshot_id: r[0].sample_id(),
            rows: r,
        })
        .collect();
    let mut delay = ComparisonDelayBuilder::new(&detection);
    delay.accept(&inputs).unwrap();
    let delay = delay.finish().unwrap();
    let hashes = [
        crate::domain::policy::raw_hash(&serde_json::to_vec(&rows).unwrap()),
        crate::domain::policy::raw_hash(&serde_json::to_vec(&detection).unwrap()),
        crate::domain::policy::raw_hash(&serde_json::to_vec(&delay).unwrap()),
    ];
    // Captured from the accepted original algorithms before adding threshold detection.
    assert_eq!(
        hashes,
        [
            "e2328d904c74e7dbcbb3c49ec733a84f451429851011a6e0bf5039731b9d3844",
            "11cda357753e058c3ec79406629104d65134618a6b2349fa7478202ba8bb4e02",
            "336ba8470ccc6cbf05c618f860017afaa44df413499fd94fb7db5fcf82991d82",
        ]
    );
    assert_eq!(detection.declared_sample_count(), 46);
}
