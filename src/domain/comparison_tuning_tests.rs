//! Synthetic numeric design and artificial dependency groups; no OOS performance claim.
#[path = "comparison_tuning_stream_tests.rs"]
mod stream_tests;
use super::*;
use crate::domain::{
    comparison_cohorts::tests::{Case, case},
    comparison_linear::{
        ComparisonCandidateSelection, fit_b1_candidates, fit_b2_candidates, fit_b3_candidates,
        fit_b4_candidates, fit_b5_candidates, fit_b6_candidates,
        tests::{binary, context, examples},
    },
    comparison_rules::ComparisonRules,
    comparison_scaling::{
        ComparisonScaler,
        tests::{fit, identify, row, value},
    },
    comparison_statistics::{
        ComparisonStatisticsBuilder, calculate_statistics_batch,
        tests::{dependencies, label, rows, stage},
    },
    research_capabilities::{ResearchBaseline, ResearchFeatureFamily},
    research_dependencies::ResearchDependencySample,
    research_request::ResearchTrack,
};

pub(crate) struct Fixture {
    pub(crate) cases: Vec<Case>,
    pub(crate) template: Case,
    deps: Vec<ResearchDependencySample>,
    scaler: ComparisonScaler,
    statistics: ComparisonStatistics,
    batches: Vec<ComparisonStatisticsBatch>,
    pub(crate) model: ComparisonLinearCandidates,
    rules: ComparisonRules,
}
impl Fixture {
    pub(crate) fn new(cases: Vec<Case>) -> Self {
        let deps = dependencies(&cases);
        Self::with(cases, deps, ResearchBaseline::B1, ResearchTrack::Detector)
    }
    pub(crate) fn with(
        cases: Vec<Case>,
        deps: Vec<ResearchDependencySample>,
        baseline: ResearchBaseline,
        track: ResearchTrack,
    ) -> Self {
        let template = cases.first().cloned().unwrap_or_else(|| case(&[]));
        let rules = ComparisonRules::baseline();
        let scaler = fit(&cases, baseline, track, 17).unwrap();
        let ctx = context(&template, &scaler, cases.len(), &rules);
        let mut builder = ComparisonStatisticsBuilder::new(ctx).unwrap();
        let mut batches = vec![];
        for (index, chunk) in cases.chunks(256).enumerate() {
            let offset = index * 256;
            let batch = calculate_statistics_batch(
                ctx,
                index,
                &rows(chunk, &deps[offset..offset + chunk.len()], offset),
                &template.sources,
            )
            .unwrap();
            builder.accept(&batch).unwrap();
            batches.push(batch);
        }
        let statistics = builder.finish().unwrap();
        let f = match baseline {
            ResearchBaseline::B1 => fit_b1_candidates,
            ResearchBaseline::B2 => fit_b2_candidates,
            ResearchBaseline::B3 => fit_b3_candidates,
            ResearchBaseline::B4 => fit_b4_candidates,
            ResearchBaseline::B5 => fit_b5_candidates,
            ResearchBaseline::B6 => fit_b6_candidates,
            ResearchBaseline::B0 => panic!("B0 controls are never chosen by Tune"),
        };
        let model = f(&template.capabilities, ctx, &statistics).unwrap();
        Self {
            cases,
            template,
            deps,
            scaler,
            statistics,
            batches,
            model,
            rules,
        }
    }
    fn context(&self) -> ComparisonStatisticsContext<'_> {
        context(&self.template, &self.scaler, self.cases.len(), &self.rules)
    }
    fn builder(&self) -> ComparisonTuningBuilder<'_> {
        ComparisonTuningBuilder::new(&self.model, self.context(), &self.statistics).unwrap()
    }
    pub(crate) fn select(&self) -> ComparisonTuningSelection {
        let mut builder = self.builder();
        for (index, chunk) in self.cases.chunks(256).enumerate() {
            let offset = index * 256;
            builder
                .accept(
                    &self.batches[index],
                    &rows(chunk, &self.deps[offset..offset + chunk.len()], offset),
                    &self.template.sources,
                )
                .unwrap();
        }
        builder.finish().unwrap()
    }
}
pub(crate) fn dataset(tune: usize) -> Vec<Case> {
    let mut cases = examples(32 + tune);
    for c in &mut cases[32..] {
        stage(c, ResearchStage::Tune);
    }
    cases
}

#[test]
fn comparison_tuning_hand_loss_uses_actual_scores_and_preserves_original_fit() {
    let f = Fixture::new(dataset(8));
    let original = f.model.clone();
    let selected = f.select();
    assert_eq!(selected.status(), ComparisonTuningStatus::Selected);
    assert_eq!(selected.selected_penalty(), Some("0.001"));
    assert_eq!(
        (
            selected.registered_samples(),
            selected.used_samples(),
            selected.combined_groups()
        ),
        (40, 8, 3)
    );
    // Independent 90-digit decimal reference: Q12((2 + Q12(beta/2) - 3)^2) * 8.
    for (loss, (total, mean)) in selected.losses().iter().zip([
        ("0.000126982112", "0.000015872764"),
        ("0.011834319528", "0.001479289941"),
        ("0.653061224488", "0.081632653061"),
    ]) {
        assert_eq!(loss.status, ComparisonTuningLossStatus::Scored);
        assert_eq!(
            (
                loss.sum_squared_error.as_deref(),
                loss.mean_squared_error.as_deref()
            ),
            (Some(total), Some(mean))
        );
        assert_eq!((loss.scored_samples, loss.failed_samples), (8, 0));
    }
    assert_eq!(
        selected.selected_candidate(&f.model).unwrap(),
        Some(&f.model.candidates()[0])
    );
    assert_eq!(f.model, original);
    assert_eq!(
        f.model.selection(),
        ComparisonCandidateSelection::NotSelected
    );
    assert_eq!(selected, f.select());
}

#[test]
fn comparison_tuning_product_rounding_uses_actual_prediction_not_moment_quadratic() {
    let mut cases = dataset(8);
    for c in &mut cases[32..] {
        value(c, 0, "0.333333333333");
        label(c, "1");
    }
    let f = Fixture::new(cases);
    let prediction = f
        .model
        .predict(
            &f.template.schema,
            row(&f.cases[32]),
            &f.template.sources,
            &f.rules,
        )
        .unwrap();
    assert_eq!(
        prediction
            .scores
            .iter()
            .map(|s| s.value.as_deref().unwrap())
            .collect::<Vec<_>>(),
        ["1.667994687914", "1.679487179487", "1.761904761904"]
    );
    let selected = f.select();
    assert_eq!(
        selected
            .losses()
            .iter()
            .map(|l| l.mean_squared_error.as_deref().unwrap())
            .collect::<Vec<_>>(),
        ["0.446216903081", "0.461702827087", "0.580498866212"]
    );
}

#[test]
fn comparison_tuning_exact_tie_prefers_stronger_penalty_but_display_tie_does_not() {
    let mut cases = dataset(8);
    for c in &mut cases[32..] {
        value(c, 0, "0.5");
        label(c, "2");
    }
    let tie = Fixture::new(cases.clone()).select();
    assert_eq!(tie.selected_penalty(), Some("0.1"));
    assert!(
        tie.losses()
            .iter()
            .all(|l| l.sum_squared_error.as_deref() == Some("0"))
    );
    value(&mut cases[32], 0, "1");
    label(&mut cases[32], "2.9787771989065");
    let exact = Fixture::new(cases).select();
    assert_eq!(
        exact.losses()[0].sum_squared_error.as_deref(),
        Some("0.000297174065")
    );
    assert_eq!(
        exact.losses()[1].sum_squared_error.as_deref(),
        Some("0.000297174066")
    );
    assert_eq!(
        exact.losses()[0].mean_squared_error.as_deref(),
        Some("0.000037146758")
    );
    assert_eq!(
        exact.losses()[0].mean_squared_error,
        exact.losses()[1].mean_squared_error
    );
    assert_eq!(exact.selected_penalty(), Some("0.001"));
}

#[test]
fn comparison_tuning_future_extremes_change_only_audit_not_decision() {
    let mut cases = dataset(10);
    stage(&mut cases[40], ResearchStage::Calibration);
    stage(&mut cases[41], ResearchStage::Test);
    let before = Fixture::new(cases.clone());
    let selected = before.select();
    for c in &mut cases[40..] {
        value(c, 0, &Decimal::MAX.to_string());
        label(c, &Decimal::MAX.to_string());
    }
    let after = Fixture::new(cases);
    let repeated = after.select();
    assert_eq!(selected.decision_hash(), repeated.decision_hash());
    assert_eq!(selected.losses(), repeated.losses());
    assert_eq!(before.model.parameter_hash(), after.model.parameter_hash());
    assert_ne!(selected.content_hash(), repeated.content_hash());
    assert!(selected.selected_candidate(&after.model).is_err());
}

#[test]
fn comparison_tuning_changes_choice_without_merging_tune_into_training() {
    let cases = dataset(8);
    let before = Fixture::new(cases.clone());
    let mut changed = cases;
    for c in &mut changed[32..] {
        label(c, "2");
    }
    let after = Fixture::new(changed);
    assert_eq!(before.select().selected_penalty(), Some("0.001"));
    assert_eq!(after.select().selected_penalty(), Some("0.1"));
    assert_eq!(before.model.candidates(), after.model.candidates());
    assert_eq!(before.model.parameter_hash(), after.model.parameter_hash());
    assert_eq!(after.model.training().used_samples, 32);
}

#[test]
fn comparison_tuning_empty_short_and_one_group_never_choose_default() {
    for n in [0, 7] {
        let result = Fixture::new(dataset(n)).select();
        assert_eq!(result.status(), ComparisonTuningStatus::NotSelected);
        assert_eq!(result.selected_penalty(), None);
        assert!(
            result
                .exclusions()
                .contains(&ComparisonTuningExclusion::InsufficientSamples)
        );
        if n == 0 {
            assert!(
                result
                    .exclusions()
                    .contains(&ComparisonTuningExclusion::NoTuningData)
            );
            assert!(
                result
                    .losses()
                    .iter()
                    .all(|l| l.status == ComparisonTuningLossStatus::NoTuningData
                        && l.sum_squared_error.is_none())
            );
        }
    }
    let cases = dataset(8);
    let mut deps = dependencies(&cases);
    for d in &mut deps[32..] {
        d.combined_group_id = content_hash(&"synthetic-one-group").unwrap();
    }
    let result = Fixture::with(cases, deps, ResearchBaseline::B1, ResearchTrack::Detector).select();
    assert_eq!(
        result.exclusions(),
        [ComparisonTuningExclusion::InsufficientGroups]
    );
    assert_eq!(result.selected_penalty(), None);
}

#[test]
fn comparison_tuning_unknown_missing_and_original_isolation_keep_full_population() {
    let mut cases = dataset(12);
    cases[32].unknown();
    identify(&mut cases[32], 32);
    cases[33].missing("price_momentum_5");
    cases[34].policy.embargo_sessions = 1;
    cases[34].parts.train.start = cases[34].context.trigger_at - chrono::Duration::days(1);
    cases[34].parts.train.end = cases[34].context.trigger_at;
    cases[34].parts.train.label_read_as_of = cases[34].context.trigger_at;
    cases[34].parts.tune.start = cases[34].context.trigger_at;
    cases[34].isolate(true);
    identify(&mut cases[34], 34);
    assert!(!cases[34].isolation.partition_eligible);
    cases[35].isolate(false);
    identify(&mut cases[35], 35);
    let result = Fixture::new(cases).select();
    assert_eq!(
        (
            result.registered_samples(),
            result.eligible_samples(),
            result.used_samples()
        ),
        (44, 8, 8)
    );
    assert_eq!(result.selected_penalty(), Some("0.001"));
}

#[test]
fn comparison_tuning_common_intersection_and_detector_remain_distinct() {
    let mut cases = dataset(8);
    cases[32].missing("news_event_count");
    let deps = dependencies(&cases);
    let common = Fixture::with(
        cases.clone(),
        deps.clone(),
        ResearchBaseline::B1,
        ResearchTrack::Common,
    )
    .select();
    let detector =
        Fixture::with(cases, deps, ResearchBaseline::B1, ResearchTrack::Detector).select();
    assert_eq!((common.used_samples(), detector.used_samples()), (7, 8));
    assert_eq!(common.status(), ComparisonTuningStatus::NotSelected);
    assert_eq!(detector.status(), ComparisonTuningStatus::Selected);
}

#[test]
fn comparison_tuning_binary_uses_raw_unbounded_scores_and_single_class_tune_is_allowed() {
    let mut cases = dataset(8);
    binary(&mut cases, None, "0.5");
    for (i, c) in cases[32..].iter_mut().enumerate() {
        value(c, 0, "2");
        let l = c.label.as_mut().unwrap();
        l.value = Some(crate::domain::research_labels::ResearchLabelValue::Binary {
            measurement: "1".into(),
            positive: true,
        });
        l.content_hash = l.fingerprint().unwrap();
        c.isolate(true);
        identify(c, i + 32);
    }
    let f = Fixture::new(cases);
    let scores = f
        .model
        .predict(
            &f.template.schema,
            row(&f.cases[32]),
            &f.template.sources,
            &f.rules,
        )
        .unwrap();
    assert!(
        scores
            .scores
            .iter()
            .all(|s| number(s.value.as_ref().unwrap()).unwrap() > Decimal::ONE)
    );
    let selected = f.select();
    assert_eq!(selected.selected_penalty(), Some("0.1"));
    assert!(
        selected
            .losses()
            .iter()
            .all(|l| number(l.sum_squared_error.as_ref().unwrap()).unwrap() > Decimal::ZERO)
    );
    assert_eq!(f.statistics.tuning().positive_samples, Some(8));
}

#[test]
fn comparison_tuning_unavailable_training_zero_population_and_unsupported_stay_unselected() {
    let zero = Fixture::new(vec![]).select();
    assert_eq!(zero.registered_samples(), 0);
    assert!(
        zero.exclusions()
            .contains(&ComparisonTuningExclusion::NoFittedCandidate)
    );
    let mut cases = dataset(8);
    for c in &mut cases[..32] {
        stage(c, ResearchStage::Calibration);
    }
    let no_training = Fixture::new(cases).select();
    assert_eq!(
        (no_training.eligible_samples(), no_training.used_samples()),
        (8, 0)
    );
    assert!(
        no_training
            .losses()
            .iter()
            .all(|l| l.status == ComparisonTuningLossStatus::TrainingUnavailable)
    );
    let mut cases = dataset(8);
    let unsupported = case(&[ResearchFeatureFamily::PriceHistory]);
    for c in &mut cases {
        c.capabilities = unsupported.capabilities.clone();
        c.schema = unsupported.schema.clone();
    }
    let result = Fixture::new(cases).select();
    assert_eq!(result.status(), ComparisonTuningStatus::NotSelected);
    assert_eq!(result.registered_samples(), 40);
}

#[test]
fn comparison_tuning_each_b1_through_b6_uses_the_same_registered_selection() {
    for baseline in [
        ResearchBaseline::B1,
        ResearchBaseline::B2,
        ResearchBaseline::B3,
        ResearchBaseline::B4,
        ResearchBaseline::B5,
        ResearchBaseline::B6,
    ] {
        let cases = dataset(8);
        let deps = dependencies(&cases);
        let f = Fixture::with(cases, deps, baseline, ResearchTrack::Detector);
        let selected = f.select();
        assert_eq!(selected.selected_penalty(), Some("0.001"), "{baseline:?}");
        assert_eq!(selected.used_samples(), 8);
        assert_eq!(selected.losses().len(), 3);
        assert_eq!(
            selected
                .selected_candidate(&f.model)
                .unwrap()
                .unwrap()
                .penalty,
            "0.001"
        );
    }
}

#[test]
fn comparison_tuning_one_failed_row_disqualifies_candidate_without_deleting_denominator() {
    let mut cases = dataset(8);
    value(&mut cases[32], 0, "1");
    label(&mut cases[32], "0.00000000000001");
    // Original y² and moments fit; squared prediction error exceeds exact coefficient precision
    // for the first two candidates only. Quantizing first would conceal the failure.
    let f = Fixture::new(cases.clone());
    let result = f.select();
    assert_eq!(result.selected_penalty(), Some("0.1"));
    for l in &result.losses()[..2] {
        assert_eq!(l.status, ComparisonTuningLossStatus::NumericalFailure);
        assert_eq!((l.scored_samples, l.failed_samples), (7, 1));
        assert_eq!(l.sum_squared_error, None);
        assert_eq!(l.first_failure.as_ref().unwrap().ordinal, 32);
        assert_eq!(
            l.first_failure.as_ref().unwrap().sample_id,
            cases[32].isolation.interval.sample_id
        );
    }
    assert_eq!(result.losses()[2].scored_samples, 8);
    value(&mut cases[32], 0, "2");
    let all_failed = Fixture::new(cases).select();
    assert_eq!(all_failed.status(), ComparisonTuningStatus::NotSelected);
    assert_eq!(
        all_failed.exclusions(),
        [ComparisonTuningExclusion::NoScoredCandidate]
    );
    assert_eq!(all_failed.used_samples(), 8);
}

#[test]
fn comparison_tuning_full_cross_batch_prefix_rejects_partial_duplicate_and_swapped_inputs() {
    let mut cases = dataset(225); // 257 total: second batch is required even if only one row.
    for c in &mut cases[40..256] {
        stage(c, ResearchStage::Test);
    }
    let f = Fixture::new(cases);
    let first = rows(&f.cases[..256], &f.deps[..256], 0);
    let last = rows(&f.cases[256..], &f.deps[256..], 256);
    let mut b = f.builder();
    assert!(b.accept(&f.batches[1], &last, &f.template.sources).is_err());
    assert!(
        b.accept(&f.batches[0], &first[..255], &f.template.sources)
            .is_err()
    );
    let mut swapped = rows(&f.cases[..256], &f.deps[..256], 0);
    swapped.swap(32, 33);
    assert!(
        b.accept(&f.batches[0], &swapped, &f.template.sources)
            .is_err()
    );
    b.accept(&f.batches[0], &first, &f.template.sources)
        .unwrap();
    assert!(
        b.accept(&f.batches[0], &first, &f.template.sources)
            .is_err()
    );
    let mut incomplete = f.builder();
    incomplete
        .accept(&f.batches[0], &first, &f.template.sources)
        .unwrap();
    assert!(incomplete.finish().is_err());
    b.accept(&f.batches[1], &last, &f.template.sources).unwrap();
    let result = b.finish().unwrap();
    assert_eq!(
        (result.registered_samples(), result.used_samples()),
        (257, 9)
    );
    assert_eq!(result, f.select());
}

#[test]
fn comparison_tuning_rehashed_replacement_sources_and_foreign_models_do_not_authorize_selection() {
    let f = Fixture::new(dataset(8));
    let mut changed = f.cases.clone();
    label(&mut changed[32], "999");
    let tampered_rows = rows(&changed, &f.deps, 0);
    let rehashed =
        calculate_statistics_batch(f.context(), 0, &tampered_rows, &f.template.sources).unwrap();
    let original_rows = rows(&f.cases, &f.deps, 0);
    let mut b = f.builder();
    assert!(
        b.accept(&f.batches[0], &tampered_rows, &f.template.sources)
            .is_err()
    );
    assert!(
        b.accept(&rehashed, &tampered_rows, &f.template.sources)
            .is_err()
    );
    assert!(
        b.accept(&f.batches[0], &original_rows, &BTreeMap::new())
            .is_err()
    );
    b.accept(&f.batches[0], &original_rows, &f.template.sources)
        .unwrap();
    assert_eq!(b.finish().unwrap(), f.select());
    let another = Fixture::new(changed);
    assert!(ComparisonTuningBuilder::new(&another.model, f.context(), &f.statistics).is_err());
    let mut wrong = f.context();
    wrong.expected_samples -= 1;
    assert!(ComparisonTuningBuilder::new(&f.model, wrong, &f.statistics).is_err());
}

#[test]
fn comparison_tuning_exact_square_and_accumulation_failure_are_not_zero_losses() {
    assert_eq!(
        squared_error("0.0000005", Decimal::ZERO).unwrap(),
        Decimal::ZERO
    );
    assert_eq!(
        squared_error("0.0000015", Decimal::ZERO).unwrap(),
        number("0.000000000002").unwrap()
    );
    assert_eq!(
        squared_error("0.0000000000000000000000000001", Decimal::ZERO)
            .unwrap_err()
            .code,
        "numerical_failure"
    );
    let mut acc = LossAccumulator {
        scored: 0,
        failed: 0,
        sum: Decimal::ZERO,
        first_failure: None,
    };
    for i in 0..9 {
        acc.observe(
            Ok(number("10000000000000000000000000000").unwrap()),
            i,
            "synthetic-row",
        )
        .unwrap();
    }
    assert_eq!((acc.scored, acc.failed), (9, 0)); // Individual losses succeeded; cumulative sum failed.
    assert_eq!(acc.first_failure.as_ref().unwrap().ordinal, 7);
    assert_eq!(
        acc.first_failure.as_ref().unwrap().error.code,
        "numerical_failure"
    );
}

#[test]
fn comparison_tuning_unrepresentable_summary_mean_is_recorded_without_losing_totals() {
    let mut cases = dataset(9);
    for c in &mut cases[..32] {
        label(c, "10000000000000");
    }
    for c in &mut cases[32..] {
        label(c, "0");
    }
    label(&mut cases[32], "1");
    let result = Fixture::new(cases).select();
    assert_eq!(result.status(), ComparisonTuningStatus::NotSelected);
    for loss in result.losses() {
        assert_eq!((loss.scored_samples, loss.failed_samples), (9, 0));
        assert_eq!(loss.status, ComparisonTuningLossStatus::NumericalFailure);
        assert_eq!(
            loss.sum_squared_error.as_deref(),
            Some("899999999999980000000000001")
        );
        assert_eq!(loss.mean_squared_error, None);
        assert_eq!(
            loss.summary_error.as_ref().unwrap().code,
            "numerical_failure"
        );
    }
}

#[test]
fn comparison_tuning_fit_failure_keeps_original_solver_error_and_all_candidates() {
    let mut cases = dataset(8);
    for (i, c) in cases[..32].iter_mut().enumerate() {
        value(c, 0, &(i % 3).to_string());
        label(c, &((i % 3) as u64 * 1_000_000_000_000).to_string());
    }
    let f = Fixture::new(cases);
    let result = f.select();
    assert_eq!(result.losses().len(), 3);
    assert!(
        f.model
            .candidates()
            .iter()
            .any(|c| c.status == ComparisonCandidateFitStatus::NumericalFailure)
    );
    for (fit, loss) in f.model.candidates().iter().zip(result.losses()) {
        if fit.status == ComparisonCandidateFitStatus::NumericalFailure {
            assert_eq!(loss.status, ComparisonTuningLossStatus::FitNumericalFailure);
            assert_eq!(loss.fit_error, fit.error);
            assert_eq!((loss.scored_samples, loss.failed_samples), (0, 0));
            assert_eq!(loss.sum_squared_error, None);
            assert_ne!(result.selected_penalty(), Some(fit.penalty.as_str()));
        }
    }
}

#[test]
fn comparison_tuning_exact_two_group_boundary_and_empty_tune_with_plentiful_future_rows() {
    let cases = dataset(8);
    let mut deps = dependencies(&cases);
    for (i, d) in deps[32..].iter_mut().enumerate() {
        d.combined_group_id = content_hash(&("synthetic-two-groups", i % 2)).unwrap();
    }
    let selected = Fixture::with(
        cases.clone(),
        deps,
        ResearchBaseline::B1,
        ResearchTrack::Detector,
    )
    .select();
    assert_eq!(
        (selected.used_samples(), selected.combined_groups()),
        (8, 2)
    );
    assert_eq!(selected.status(), ComparisonTuningStatus::Selected);
    let mut future = cases;
    for (i, c) in future[32..].iter_mut().enumerate() {
        stage(
            c,
            if i % 2 == 0 {
                ResearchStage::Calibration
            } else {
                ResearchStage::Test
            },
        );
    }
    let empty = Fixture::new(future).select();
    assert_eq!(empty.registered_samples(), 40);
    assert_eq!(empty.used_samples(), 0);
    assert_eq!(empty.status(), ComparisonTuningStatus::NotSelected);
    assert!(
        empty
            .exclusions()
            .contains(&ComparisonTuningExclusion::NoTuningData)
    );
}
