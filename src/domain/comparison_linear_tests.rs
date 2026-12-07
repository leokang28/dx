//! Synthetic complete price windows and explicitly synthetic dependency groups, not real OOS evidence.
use super::*;
use crate::domain::{
    comparison_cohorts::tests::{Case, case},
    comparison_features::ComparisonFeatureValue,
    comparison_price_features::{
        ComparisonPriceInput, ComparisonPriceObservation, ComparisonSecurityPrices, price_features,
    },
    comparison_scaling::tests::{fit, identify, inputs, row, value},
    comparison_statistics::{
        ComparisonStatisticsBuilder, calculate_statistics_batch,
        tests::{dependencies, label, rows, stage},
    },
    market_rules::{CalendarSnapshot, ReturnPolicy},
    research_capabilities::{ResearchFeatureFamily, derive_capabilities},
    research_dependencies::ResearchDependencySample,
    research_labels::ResearchLabelValue,
    research_partitions::ResearchStage,
    research_request::{ResearchComparison, ResearchResponse, ResearchTrack},
    research_rules::ResearchRules,
    time::TimeEvidence,
};
use chrono::{Datelike, Duration, TimeZone, Utc, Weekday};
use rust_decimal::Decimal;

pub(crate) fn examples(n: usize) -> Vec<Case> {
    let mut cases = inputs(&vec!["0"; n]);
    for (i, c) in cases.iter_mut().enumerate() {
        value(c, 0, if i % 2 == 0 { "0" } else { "1" });
        label(c, if i % 2 == 0 { "1" } else { "3" });
    }
    cases
}
pub(crate) fn context<'a>(
    c: &'a Case,
    scaler: &'a ComparisonScaler,
    n: usize,
    rules: &'a ComparisonRules,
) -> ComparisonStatisticsContext<'a> {
    ComparisonStatisticsContext {
        schema: &c.schema,
        scaler,
        target: &c.label.as_ref().unwrap().target,
        expected_samples: n,
        rules,
    }
}
fn prepared(
    cases: &[Case],
    track: ResearchTrack,
    deps: &[ResearchDependencySample],
) -> Result<(ComparisonScaler, ComparisonStatistics)> {
    prepared_for(cases, ResearchBaseline::B1, track, deps)
}
pub(super) fn prepared_for(
    cases: &[Case],
    baseline: ResearchBaseline,
    track: ResearchTrack,
    deps: &[ResearchDependencySample],
) -> Result<(ComparisonScaler, ComparisonStatistics)> {
    let fallback = case(&[]);
    let c = cases.first().unwrap_or(&fallback);
    let rules = ComparisonRules::baseline();
    let scaler = fit(cases, baseline, track, 17)?;
    let ctx = context(c, &scaler, cases.len(), &rules);
    let mut builder = ComparisonStatisticsBuilder::new(ctx)?;
    for (index, chunk) in cases.chunks(rules.statistics_batch_size).enumerate() {
        let start = index * rules.statistics_batch_size;
        let batch = calculate_statistics_batch(
            ctx,
            index,
            &rows(chunk, &deps[start..start + chunk.len()], start),
            &c.sources,
        )?;
        builder.accept(&batch)?;
    }
    let statistics = builder.finish()?;
    Ok((scaler, statistics))
}
pub(super) fn trained(cases: &[Case], track: ResearchTrack) -> Result<ComparisonLinearCandidates> {
    let fallback = case(&[]);
    let c = cases.first().unwrap_or(&fallback);
    let (scaler, stats) = prepared(cases, track, &dependencies(cases))?;
    fit_b1_candidates(
        &c.capabilities,
        context(c, &scaler, cases.len(), &ComparisonRules::baseline()),
        &stats,
    )
}
pub(super) fn predict(
    model: &ComparisonLinearCandidates,
    c: &Case,
) -> Result<ComparisonLinearPrediction> {
    model.predict(&c.schema, row(c), &c.sources, &ComparisonRules::baseline())
}
pub(super) fn successful(model: &ComparisonLinearCandidates) {
    assert!(model.training().exclusions.is_empty());
    assert_eq!(model.selection(), ComparisonCandidateSelection::NotSelected);
    assert_eq!(
        model
            .candidates()
            .iter()
            .map(|c| c.penalty.as_str())
            .collect::<Vec<_>>(),
        ["0.001", "0.01", "0.1"]
    );
    assert!(
        model
            .candidates()
            .iter()
            .all(|c| c.status == ComparisonCandidateFitStatus::Fitted
                && c.solution.is_some()
                && c.error.is_none())
    );
}

/// Construct all four columns from a complete 21-session single-member input, not numeric placeholders.
pub(super) fn priced_examples(n: usize) -> Vec<Case> {
    priced_examples_with_members(n, 1)
}
pub(super) fn priced_examples_with_members(n: usize, count: usize) -> Vec<Case> {
    assert!((1..=4).contains(&count));
    let members: Vec<_> = (1..=count).map(|i| format!("TEST.{i:06}.SZ")).collect();
    let mut cases = examples(n);
    let end = cases[0]
        .context
        .trigger_at
        .with_timezone(&chrono_tz::Asia::Shanghai)
        .date_naive();
    let mut selected = vec![];
    let mut date = end;
    while selected.len() < 21 {
        if !matches!(date.weekday(), Weekday::Sat | Weekday::Sun) {
            selected.push(date);
        }
        date -= Duration::days(1);
    }
    selected.reverse();
    let from = selected[0];
    let days: BTreeMap<_, _> = (0..=(end - from).num_days())
        .map(|i| {
            let d = from + Duration::days(i);
            (d, selected.contains(&d))
        })
        .collect();
    let mut all_sources = cases[0].sources.clone();
    for (i, c) in cases.iter_mut().enumerate() {
        let mut observations = vec![];
        for (j, date) in selected.iter().enumerate() {
            let close = if j == 20 {
                (100 + 10 * (i % 4)).to_string()
            } else {
                "100".into()
            };
            let amount = if j == 20 {
                (100 + 100 * (i % 3)).to_string()
            } else {
                "100".into()
            };
            let mut ids = vec![];
            for family in [
                ResearchFeatureFamily::PriceHistory,
                ResearchFeatureFamily::TurnoverHistory,
            ] {
                let at = Utc.from_utc_datetime(&date.and_hms_opt(7, 0, 0).unwrap());
                let reference = ComparisonSourceReference {
                    family,
                    source_key: format!("synthetic-b1-path:{i}:{date}:{family:?}"),
                    root_hash: content_hash(&("synthetic-b1-window", i, date, family)).unwrap(),
                    content_hash: content_hash(&("synthetic-b1-body", &close, &amount)).unwrap(),
                    source_as_of: at,
                    known_at: TimeEvidence::Trusted {
                        at,
                        evidence: "synthetic".into(),
                    },
                    received_at: at,
                    provenance: c.context.provenance,
                };
                let id = reference.fingerprint().unwrap();
                all_sources.insert(id.clone(), reference);
                ids.push(id);
            }
            observations.push(ComparisonPriceObservation {
                session_date: *date,
                raw_close: Some(close),
                adj_factor: Some("1".into()),
                amount_cny: Some(amount),
                price_source: Some(ids[0].clone()),
                amount_source: Some(ids[1].clone()),
            });
        }
        let input = ComparisonPriceInput {
            context: c.context.clone(),
            members: members.clone(),
            calendar: CalendarSnapshot {
                version: "synthetic-b1-fit-calendar".into(),
                source: "synthetic".into(),
                observed_at: c.context.trigger_at,
                from,
                to: end + Duration::days(1),
                source_content_hash: content_hash(&days).unwrap(),
                days: days.clone(),
            },
            selected_sessions: selected.clone(),
            securities: members
                .iter()
                .map(|id| ComparisonSecurityPrices {
                    security_id: id.clone(),
                    observations: observations.clone(),
                })
                .collect(),
            return_policy: ReturnPolicy::source_verified().unwrap(),
        };
        let cells = price_features(&input, &all_sources, &ComparisonRules::baseline()).unwrap();
        c.cells[..4].clone_from_slice(&cells);
    }
    for c in &mut cases {
        c.sources = all_sources.clone();
    }
    cases
}

#[test]
fn comparison_linear_complete_b1_price_window_to_three_candidates_and_unknown_prediction() {
    let mut cases = priced_examples(36);
    for (c, s) in cases[32..35].iter_mut().zip([
        ResearchStage::Tune,
        ResearchStage::Calibration,
        ResearchStage::Test,
    ]) {
        stage(c, s);
    }
    cases[35].unknown();
    identify(&mut cases[35], 35);
    let original = serde_json::to_vec(&cases[1].cells[..4]).unwrap();
    assert_eq!(
        cases[1].cells[..4]
            .iter()
            .map(|c| match &c.value {
                ComparisonFeatureValue::Observed { value } => value.as_str(),
                _ => panic!("complete source"),
            })
            .collect::<Vec<_>>(),
        ["0.1", "0.1", "0.000475", "2"]
    );
    let model = trained(&cases, ResearchTrack::Detector).unwrap();
    successful(&model);
    assert_eq!(
        (
            model.training().used_samples,
            model.training().combined_groups
        ),
        (32, 3)
    );
    assert_eq!(
        model
            .scaler()
            .columns()
            .iter()
            .map(|c| c.key.as_str())
            .collect::<Vec<_>>(),
        [
            "price_momentum_5",
            "price_momentum_20",
            "return_variance_20",
            "amount_ratio_20"
        ]
    );
    for (i, c) in cases.iter().enumerate() {
        let output = predict(&model, c).unwrap();
        assert!(
            output
                .scores
                .iter()
                .all(|s| s.status == ComparisonCandidateScoreStatus::Available)
        );
        assert_eq!(output.in_sample, i < 32 || i == 35);
        assert_eq!(output.label_use_eligible, i != 35);
    }
    assert_eq!(original, serde_json::to_vec(&cases[1].cells[..4]).unwrap());
    assert_eq!(model, trained(&cases, ResearchTrack::Detector).unwrap());
    assert_eq!(
        model.original_capability(),
        &cases[0].capabilities.baselines[&ResearchBaseline::B1]
    );
}

#[test]
fn comparison_linear_hand_computed_scores_keep_three_penalties_and_no_selection() {
    let cases = examples(32);
    let model = trained(&cases, ResearchTrack::Detector).unwrap();
    successful(&model);
    assert_eq!(
        model
            .candidates()
            .iter()
            .map(|c| c.solution.as_ref().unwrap().coefficients()[0].as_str())
            .collect::<Vec<_>>(),
        ["1.99203187251", "1.923076923077", "1.428571428571"]
    );
    for c in model.candidates() {
        let s = c.solution.as_ref().unwrap();
        assert_eq!(s.intercept(), "2");
        assert_eq!(&s.coefficients()[1..], ["0", "0", "0"]);
    }
    let result = predict(&model, &cases[1]).unwrap();
    assert_eq!(
        result
            .scores
            .iter()
            .map(|s| s.value.as_deref().unwrap())
            .collect::<Vec<_>>(),
        ["2.996015936255", "2.961538461538", "2.714285714286"]
    );
    assert_eq!(result.selection, ComparisonCandidateSelection::NotSelected);
}

#[test]
fn comparison_linear_exact_training_count_and_group_gates_are_independent() {
    for count in [0, 1, 31, 32] {
        let cases = examples(count);
        let model = trained(&cases, ResearchTrack::Detector).unwrap();
        assert_eq!(model.training().used_samples, count);
        assert_eq!(
            model
                .training()
                .exclusions
                .contains(&ComparisonTrainingExclusion::InsufficientSamples),
            count < 32
        );
        assert_eq!(
            model
                .training()
                .exclusions
                .contains(&ComparisonTrainingExclusion::NoTrainingData),
            count == 0
        );
        if count == 32 {
            successful(&model);
        } else {
            assert!(model.candidates().iter().all(|c| c.solution.is_none()));
        }
    }
    let cases = examples(32);
    let mut deps = dependencies(&cases);
    for (i, dep) in deps.iter_mut().enumerate() {
        dep.combined_group_id = content_hash(&("synthetic-two-groups", i % 2)).unwrap();
    }
    let (scaler, stats) = prepared(&cases, ResearchTrack::Detector, &deps).unwrap();
    let model = fit_b1_candidates(
        &cases[0].capabilities,
        context(&cases[0], &scaler, 32, &ComparisonRules::baseline()),
        &stats,
    )
    .unwrap();
    assert_eq!(
        model.training().exclusions,
        [ComparisonTrainingExclusion::InsufficientGroups]
    );
    assert!(
        model
            .candidates()
            .iter()
            .all(|c| c.status == ComparisonCandidateFitStatus::TrainingUnavailable)
    );
}

pub(crate) fn binary(cases: &mut [Case], single: Option<bool>, threshold: &str) {
    for (i, c) in cases.iter_mut().enumerate() {
        let positive = single.unwrap_or(i % 2 == 1);
        let l = c.label.as_mut().unwrap();
        l.target.response = ResearchResponse::Binary {
            comparison: ResearchComparison::Gt,
            threshold: threshold.into(),
        };
        l.value = Some(ResearchLabelValue::Binary {
            measurement: if positive { "1" } else { "0" }.into(),
            positive,
        });
        l.content_hash = l.fingerprint().unwrap();
        c.isolate(true);
        identify(c, i);
        c.capabilities = derive_capabilities(
            c.capabilities.sources.clone(),
            &c.label.as_ref().unwrap().target.response,
            &c.capabilities.random_seed,
            &ResearchRules::baseline(),
        )
        .unwrap();
        c.schema = comparison_model_schema(&c.capabilities, &ComparisonRules::baseline()).unwrap();
    }
}

#[test]
fn comparison_linear_binary_single_class_is_not_a_fit_and_two_classes_are_raw_scores() {
    for positive in [false, true] {
        let mut cases = examples(32);
        binary(&mut cases, Some(positive), "0.5");
        let model = trained(&cases, ResearchTrack::Detector).unwrap();
        assert_eq!(
            model.training().exclusions,
            [ComparisonTrainingExclusion::SingleClass]
        );
        assert_eq!(
            model.training().positive_samples,
            Some(if positive { 32 } else { 0 })
        );
        let prediction = predict(&model, &cases[0]).unwrap();
        assert!(prediction.scores.iter().all(|s| s.value.is_none()
            && s.status == ComparisonCandidateScoreStatus::TrainingUnavailable));
    }
    let mut cases = examples(32);
    binary(&mut cases, None, "0.5");
    let model = trained(&cases, ResearchTrack::Detector).unwrap();
    successful(&model);
    let mut query = cases[0].clone();
    value(&mut query, 0, "10");
    let prediction = predict(&model, &query).unwrap();
    assert!(
        prediction
            .scores
            .iter()
            .all(|s| number(s.value.as_ref().unwrap()).unwrap() > Decimal::ONE)
    );
    assert_eq!(
        prediction.transformed.unwrap().out_of_range,
        ["price_momentum_5"]
    );
    value(&mut query, 0, "-10");
    assert!(
        predict(&model, &query)
            .unwrap()
            .scores
            .iter()
            .all(|s| number(s.value.as_ref().unwrap()).unwrap() < Decimal::ZERO)
    );
}

#[test]
fn comparison_linear_future_segments_change_audit_but_not_training_parameters_or_old_scores() {
    let mut cases = examples(35);
    for (c, s) in cases[32..].iter_mut().zip([
        ResearchStage::Tune,
        ResearchStage::Calibration,
        ResearchStage::Test,
    ]) {
        stage(c, s);
    }
    let before = trained(&cases, ResearchTrack::Common).unwrap();
    for (i, c) in cases[32..].iter_mut().enumerate() {
        value(c, 0, &(100 + i).to_string());
        label(c, &(1000 + i).to_string());
    }
    let after = trained(&cases, ResearchTrack::Common).unwrap();
    assert_eq!(before.parameter_hash(), after.parameter_hash());
    assert_eq!(before.candidates(), after.candidates());
    assert_ne!(before.content_hash(), after.content_hash());
    assert_eq!(
        predict(&before, &cases[0]).unwrap().scores,
        predict(&after, &cases[0]).unwrap().scores
    );
    assert_eq!(
        before.selection(),
        ComparisonCandidateSelection::NotSelected
    );
}

#[test]
fn comparison_linear_common_population_is_fixed_and_detector_keeps_own_features() {
    let mut cases = examples(32);
    cases[0].missing("news_event_count");
    let common = trained(&cases, ResearchTrack::Common).unwrap();
    let detector = trained(&cases, ResearchTrack::Detector).unwrap();
    assert_eq!(common.training().used_samples, 31);
    assert!(
        common
            .training()
            .exclusions
            .contains(&ComparisonTrainingExclusion::InsufficientSamples)
    );
    successful(&detector);
    let all_good = examples(32);
    let common = trained(&all_good, ResearchTrack::Common).unwrap();
    let prediction = predict(&common, &cases[0]).unwrap();
    assert!(
        prediction
            .scores
            .iter()
            .all(|s| s.status == ComparisonCandidateScoreStatus::InputExcluded)
    );
    assert!(
        prediction
            .input_exclusions
            .contains(&ComparisonCohortExclusion::CommonIntersectionMissing)
    );
}

#[test]
fn comparison_linear_original_unsupported_keeps_all_three_unavailable_candidates() {
    let mut cases = examples(32);
    let unsupported = case(&[ResearchFeatureFamily::PriceHistory]);
    for c in &mut cases {
        c.capabilities = unsupported.capabilities.clone();
        c.schema = unsupported.schema.clone();
    }
    let model = trained(&cases, ResearchTrack::Detector).unwrap();
    assert_eq!(
        model.original_capability().status,
        ResearchCapabilityStatus::Unsupported
    );
    assert!(
        model
            .training()
            .exclusions
            .contains(&ComparisonTrainingExclusion::Unsupported)
    );
    assert!(model.candidates().iter().all(|c| c.solution.is_none()));
    assert_eq!(model.candidates().len(), 3);
}

#[test]
fn comparison_linear_unknown_and_embargo_keep_scores_and_train_marker() {
    let cases = examples(32);
    let model = trained(&cases, ResearchTrack::Detector).unwrap();
    let original = predict(&model, &cases[0]).unwrap();
    let mut unknown = cases[0].clone();
    unknown.unknown();
    identify(&mut unknown, 0);
    let result = predict(&model, &unknown).unwrap();
    assert!(result.in_sample);
    assert!(!result.label_use_eligible);
    assert_eq!(result.scores, original.scores);
    assert_ne!(result.selection_hash, original.selection_hash);
    let mut embargo = cases[0].clone();
    embargo.isolation.partition_eligible = false;
    embargo
        .isolation
        .reasons
        .push(crate::domain::research_isolation::ResearchIsolationReason::EmbargoSession);
    let result = predict(&model, &embargo).unwrap();
    assert!(result.in_sample);
    assert!(!result.label_use_eligible);
    assert_eq!(result.scores, original.scores);
    stage(&mut unknown, ResearchStage::Test);
    let result = predict(&model, &unknown).unwrap();
    assert!(!result.in_sample);
    assert!(!result.label_use_eligible);
    assert_eq!(result.scores, original.scores);
}

#[test]
fn comparison_linear_missing_and_outside_population_never_emit_scores() {
    let cases = examples(32);
    let model = trained(&cases, ResearchTrack::Detector).unwrap();
    for missing in [true, false] {
        let mut query = cases[0].clone();
        if missing {
            query.missing("price_momentum_20");
        } else {
            query.isolate(false);
            identify(&mut query, 0);
        }
        let result = predict(&model, &query).unwrap();
        assert!(result.scores.iter().all(
            |s| s.value.is_none() && s.status == ComparisonCandidateScoreStatus::InputExcluded
        ));
        assert!(!result.input_exclusions.is_empty());
        assert!(result.transformed.is_none());
    }
}

#[test]
fn comparison_linear_scaling_and_dot_product_failures_remain_explicit() {
    let mut cases = examples(32);
    let model = trained(&cases, ResearchTrack::Detector).unwrap();
    let mut query = cases[0].clone();
    value(&mut query, 0, &Decimal::MAX.to_string());
    let result = predict(&model, &query).unwrap();
    assert!(result.transform_error.is_some());
    assert!(result.scores.iter().all(|s| s.status
        == ComparisonCandidateScoreStatus::NumericalFailure
        && s.value.is_none()));
    for (i, c) in cases.iter_mut().enumerate() {
        value(c, 0, if i % 2 == 0 { "0" } else { "2" });
        label(c, if i % 2 == 0 { "0" } else { "4" });
    }
    let model = trained(&cases, ResearchTrack::Detector).unwrap();
    successful(&model);
    let result = predict(&model, &query).unwrap();
    assert!(result.transformed.is_some());
    assert!(result.transform_error.is_none());
    assert!(result.scores.iter().all(|s| s.status
        == ComparisonCandidateScoreStatus::NumericalFailure
        && s.error.as_ref().unwrap().field == "comparison_linear_score"));
}

#[test]
fn comparison_linear_solver_failure_is_preserved_per_candidate() {
    let mut cases = examples(32);
    for (i, c) in cases.iter_mut().enumerate() {
        value(c, 0, &(i % 3).to_string());
        label(c, &((i % 3) as u64 * 1_000_000_000_000).to_string());
    }
    let model = trained(&cases, ResearchTrack::Detector).unwrap();
    assert!(model.training().exclusions.is_empty());
    assert!(
        model
            .candidates()
            .iter()
            .any(|c| c.status == ComparisonCandidateFitStatus::NumericalFailure)
    );
    let result = predict(&model, &cases[0]).unwrap();
    for (candidate, score) in model.candidates().iter().zip(&result.scores) {
        if candidate.status == ComparisonCandidateFitStatus::NumericalFailure {
            assert_eq!(
                score.status,
                ComparisonCandidateScoreStatus::FitNumericalFailure
            );
            assert!(candidate.solution.is_none());
            assert_eq!(candidate.error, score.error);
        }
    }
}

#[test]
fn comparison_linear_stats_context_capability_target_and_baseline_cannot_be_swapped() {
    let cases = examples(32);
    let c = &cases[0];
    let rules = ComparisonRules::baseline();
    let (scaler, stats) = prepared(&cases, ResearchTrack::Detector, &dependencies(&cases)).unwrap();
    let ctx = context(c, &scaler, 32, &rules);
    stats.validate_context(ctx).unwrap();
    assert!(
        fit_b1_candidates(
            &c.capabilities,
            ComparisonStatisticsContext {
                expected_samples: 31,
                ..ctx
            },
            &stats
        )
        .is_err()
    );
    let common = fit(&cases, ResearchBaseline::B1, ResearchTrack::Common, 32).unwrap();
    assert!(
        fit_b1_candidates(
            &c.capabilities,
            ComparisonStatisticsContext {
                scaler: &common,
                ..ctx
            },
            &stats
        )
        .is_err()
    );
    let b0 = fit(&cases, ResearchBaseline::B0, ResearchTrack::Detector, 32).unwrap();
    assert!(
        fit_b1_candidates(
            &c.capabilities,
            ComparisonStatisticsContext { scaler: &b0, ..ctx },
            &stats
        )
        .is_err()
    );
    let mut target = ctx.target.clone();
    target.horizon = 2;
    assert!(
        fit_b1_candidates(
            &c.capabilities,
            ComparisonStatisticsContext {
                target: &target,
                ..ctx
            },
            &stats
        )
        .is_err()
    );
    let mut original = c.capabilities.clone();
    original.random_seed = "fedcba9876543210".into();
    assert!(fit_b1_candidates(&original, ctx, &stats).is_err());
    let original = derive_capabilities(
        original.sources.clone(),
        &original.response,
        &original.random_seed,
        &ResearchRules::baseline(),
    )
    .unwrap();
    assert!(fit_b1_candidates(&original, ctx, &stats).is_err());
    let mut changed = cases.clone();
    value(&mut changed[0], 0, "3");
    let changed_scaler = fit(&changed, ResearchBaseline::B1, ResearchTrack::Detector, 32).unwrap();
    assert!(
        fit_b1_candidates(
            &c.capabilities,
            ComparisonStatisticsContext {
                scaler: &changed_scaler,
                ..ctx
            },
            &stats
        )
        .is_err()
    );
}

#[test]
fn comparison_linear_immutable_statistics_keep_original_serialized_identity() {
    let cases = examples(32);
    let (_, stats) = prepared(&cases, ResearchTrack::Detector, &dependencies(&cases)).unwrap();
    #[derive(Serialize)]
    struct Original<'a> {
        context_hash: &'a str,
        registered_samples: usize,
        batch_hashes: &'a [String],
        training: &'a crate::domain::comparison_statistics::ComparisonMoments,
        tuning: &'a crate::domain::comparison_statistics::ComparisonMoments,
        content_hash: &'a str,
    }
    let mut old = Original {
        context_hash: stats.context_hash(),
        registered_samples: stats.registered_samples(),
        batch_hashes: stats.batch_hashes(),
        training: stats.training(),
        tuning: stats.tuning(),
        content_hash: "",
    };
    assert_eq!(
        content_hash(&(
            crate::domain::comparison_statistics::COMPARISON_STATISTICS_VERSION,
            &old
        ))
        .unwrap(),
        stats.content_hash()
    );
    old.content_hash = stats.content_hash();
    assert_eq!(
        serde_json::to_vec(&old).unwrap(),
        serde_json::to_vec(&stats).unwrap()
    );
}

#[test]
fn comparison_linear_normalized_target_preserves_raw_audit_but_not_parameter_differences() {
    let mut cases = examples(32);
    binary(&mut cases, None, "0.5");
    let before = trained(&cases, ResearchTrack::Detector).unwrap();
    binary(&mut cases, None, "0.5000");
    let after = trained(&cases, ResearchTrack::Detector).unwrap();
    assert_eq!(before.parameter_hash(), after.parameter_hash());
    assert_ne!(before.content_hash(), after.content_hash());
    assert!(predict(&before, &cases[0]).is_err());
    assert!(predict(&after, &cases[0]).is_ok());
}

#[test]
fn comparison_linear_prediction_rejects_wrong_target_schema_and_future_source_even_rehashed() {
    let cases = examples(32);
    let model = trained(&cases, ResearchTrack::Detector).unwrap();
    let mut query = cases[0].clone();
    query.label.as_mut().unwrap().target.horizon = 2;
    label(&mut query, "1");
    assert!(predict(&model, &query).is_err());
    let mut query = cases[0].clone();
    query.schema = case(&[ResearchFeatureFamily::HistoricalConcept]).schema;
    assert!(predict(&model, &query).is_err());
    let mut query = cases[0].clone();
    let old = query.cells[0].sources[0].clone();
    let mut source = query.sources[&old].clone();
    source.source_as_of += Duration::days(1);
    source.known_at = TimeEvidence::Trusted {
        at: source.source_as_of,
        evidence: "synthetic future".into(),
    };
    source.received_at = source.source_as_of;
    let new = source.fingerprint().unwrap();
    query.sources.insert(new.clone(), source);
    for cell in &mut query.cells {
        for id in &mut cell.sources {
            if *id == old {
                *id = new.clone();
            }
        }
    }
    assert!(predict(&model, &query).is_err());
}

#[test]
fn comparison_linear_no_training_does_not_run_unrelated_extreme_transform() {
    let cases = examples(1);
    let model = trained(&[], ResearchTrack::Detector).unwrap();
    let mut query = cases[0].clone();
    value(&mut query, 0, &Decimal::MAX.to_string());
    let prediction = predict(&model, &query).unwrap();
    assert!(prediction.transformed.is_none());
    assert!(prediction.transform_error.is_none());
    assert!(
        prediction
            .scores
            .iter()
            .all(|s| s.status == ComparisonCandidateScoreStatus::TrainingUnavailable)
    );
}

#[test]
fn comparison_linear_cross_statistics_batch_preserves_full_population_and_repeats() {
    let cases = examples(257);
    let (scaler, stats) = prepared(&cases, ResearchTrack::Detector, &dependencies(&cases)).unwrap();
    assert_eq!(stats.registered_samples(), 257);
    assert_eq!(stats.batch_hashes().len(), 2);
    let model = fit_b1_candidates(
        &cases[0].capabilities,
        context(&cases[0], &scaler, 257, &ComparisonRules::baseline()),
        &stats,
    )
    .unwrap();
    successful(&model);
    assert_eq!(model.training().used_samples, 257);
    assert_eq!(model, trained(&cases, ResearchTrack::Detector).unwrap());
}
