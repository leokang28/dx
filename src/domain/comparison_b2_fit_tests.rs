//! Complete synthetic shared daily rosters; separate numeric design points prove learner wiring.
use super::tests::{
    binary, context, examples, predict, prepared_for, priced_examples, successful, trained,
};
use super::*;
use crate::domain::{
    comparison_cohorts::tests::{Case, case},
    comparison_features::ComparisonFeatureValue,
    comparison_market_features::{
        ComparisonMarketDay, ComparisonMarketFeatures, ComparisonMarketInput,
        ComparisonMarketObservation, market_features,
    },
    comparison_scaling::tests::{identify, value},
    comparison_statistics::tests::{dependencies, label, stage},
    market_rules::{CalendarSnapshot, ReturnPolicy},
    research_capabilities::{ResearchFeatureFamily, derive_capabilities},
    research_partitions::ResearchStage,
    research_request::ResearchTrack,
    research_rules::ResearchRules,
    time::TimeEvidence,
};
use chrono::{Datelike, Duration, TimeZone, Utc, Weekday};

pub(super) fn b2(cases: &[Case], track: ResearchTrack) -> Result<ComparisonLinearCandidates> {
    let fallback = case(&[]);
    let c = cases.first().unwrap_or(&fallback);
    let (scaler, stats) = prepared_for(cases, ResearchBaseline::B2, track, &dependencies(cases))?;
    fit_b2_candidates(
        &c.capabilities,
        context(c, &scaler, cases.len(), &ComparisonRules::baseline()),
        &stats,
    )
}

pub(super) fn shared_market(
    cases: &mut [Case],
    qualified_last_day: usize,
) -> ComparisonMarketFeatures {
    let context = cases[0].context.clone();
    let end = context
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
    let calendar_days: BTreeMap<_, _> = (0..=(end - from).num_days())
        .map(|i| {
            let date = from + Duration::days(i);
            (date, selected.contains(&date))
        })
        .collect();
    let mut sources = cases[0].sources.clone();
    let days = selected
        .windows(2)
        .enumerate()
        .map(|(i, pair)| {
            let observations: Vec<_> = (0..100)
                .map(|security| ComparisonMarketObservation {
                    security_id: format!("TEST.{:06}.SZ", security + 1),
                    return_status: if i == 19 && security >= qualified_last_day {
                        "missing_adjustment_factor"
                    } else {
                        "qualified"
                    }
                    .into(),
                    adjusted_change: (i != 19 || security < qualified_last_day).then(|| {
                        if security >= 50 {
                            "0"
                        } else {
                            match i {
                                18 => "0.1",
                                19 => "-0.1",
                                _ => "0",
                            }
                        }
                        .into()
                    }),
                })
                .collect();
            let at = Utc.from_utc_datetime(&pair[1].and_hms_opt(7, 0, 0).unwrap());
            let reference = ComparisonSourceReference {
                family: ResearchFeatureFamily::MarketProxy,
                source_key: format!("synthetic-b2-shared-day:{}", pair[1]),
                root_hash: content_hash(&("synthetic-complete-market", pair[1])).unwrap(),
                content_hash: content_hash(&observations).unwrap(),
                source_as_of: at,
                known_at: TimeEvidence::Trusted {
                    at,
                    evidence: "synthetic".into(),
                },
                received_at: at,
                provenance: context.provenance,
            };
            let id = reference.fingerprint().unwrap();
            sources.insert(id.clone(), reference);
            ComparisonMarketDay {
                session_date: pair[1],
                previous_session: pair[0],
                complete_market_scope: true,
                observed_rows: 100,
                valid_returns: observations
                    .iter()
                    .filter(|r| r.adjusted_change.is_some())
                    .count(),
                observations,
                source: id,
            }
        })
        .collect();
    let input = ComparisonMarketInput {
        context: context.clone(),
        calendar: CalendarSnapshot {
            version: "synthetic-b2-fit-calendar".into(),
            source: "synthetic".into(),
            observed_at: context.trigger_at,
            from,
            to: end + Duration::days(1),
            source_content_hash: content_hash(&calendar_days).unwrap(),
            days: calendar_days,
        },
        selected_sessions: selected,
        days,
        return_policy: ReturnPolicy::source_verified().unwrap(),
    };
    let original = serde_json::to_vec(&input).unwrap();
    let result = market_features(&input, &sources, &ComparisonRules::baseline()).unwrap();
    assert_eq!(original, serde_json::to_vec(&input).unwrap());
    for c in cases {
        assert_eq!(c.context, context);
        c.cells[4..7].clone_from_slice(&result.cells);
        c.sources = sources.clone();
    }
    result
}

#[test]
fn comparison_b2_fit_complete_price_and_shared_roster_preserve_seven_columns_and_degraded_identity()
{
    let mut cases = priced_examples(36);
    let market = shared_market(&mut cases, 100);
    assert_eq!(market.days.len(), 20);
    assert!(market.days.iter().all(|d| d.complete_market_scope
        && d.observed_rows == 100
        && d.coverage.covered == 100
        && d.coverage.expected == Some(100)));
    assert_eq!(
        market
            .cells
            .iter()
            .map(|c| match &c.value {
                ComparisonFeatureValue::Observed { value } => value.as_str(),
                _ => panic!("complete market"),
            })
            .collect::<Vec<_>>(),
        ["-0.0025", "-0.0025", "0.00025"]
    );
    for (c, s) in cases[32..35].iter_mut().zip([
        ResearchStage::Tune,
        ResearchStage::Calibration,
        ResearchStage::Test,
    ]) {
        stage(c, s);
    }
    cases[35].unknown();
    identify(&mut cases[35], 35);
    let b1 = trained(&cases, ResearchTrack::Detector).unwrap();
    let model = b2(&cases, ResearchTrack::Detector).unwrap();
    successful(&model);
    assert_eq!(model.training().used_samples, 32);
    assert_eq!(
        model.original_capability(),
        &cases[0].capabilities.baselines[&ResearchBaseline::B2]
    );
    assert_eq!(model.original_capability().actual_name, "B1+market_proxy");
    assert_eq!(
        model.original_capability().status,
        ResearchCapabilityStatus::Degraded
    );
    assert!(
        model
            .original_capability()
            .missing_families
            .contains(&ResearchFeatureFamily::HistoricalIndustry)
    );
    assert!(
        model
            .original_capability()
            .missing_families
            .contains(&ResearchFeatureFamily::HistoricalStyle)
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
            "amount_ratio_20",
            "market_proxy_momentum_5",
            "market_proxy_momentum_20",
            "market_proxy_return_variance_20"
        ]
    );
    // A genuinely shared market observation is constant across same-day candidates.
    // Appending constant columns must preserve the B1 numeric solution, not refit a different learner.
    for (a, b) in b1.candidates().iter().zip(model.candidates()) {
        let a = a.solution.as_ref().unwrap();
        let b = b.solution.as_ref().unwrap();
        assert_eq!(a.coefficients(), &b.coefficients()[..4]);
        assert_eq!(&b.coefficients()[4..], ["0", "0", "0"]);
        assert_eq!(a.intercept(), b.intercept());
    }
    for (i, c) in cases.iter().enumerate() {
        let prediction = predict(&model, c).unwrap();
        assert_eq!(prediction.scores, predict(&b1, c).unwrap().scores);
        assert_eq!(prediction.in_sample, i < 32 || i == 35);
        assert_eq!(prediction.label_use_eligible, i != 35);
    }
    assert_eq!(model, b2(&cases, ResearchTrack::Detector).unwrap());
}

#[test]
fn comparison_b2_fit_each_of_seven_numeric_columns_reaches_the_same_registered_learner() {
    // Numeric design points only: this is not a claim of different market proxies on one source day.
    for varying in 0..7 {
        let mut cases = examples(32);
        for (i, c) in cases.iter_mut().enumerate() {
            for column in 0..7 {
                value(
                    c,
                    column,
                    if column == varying && i % 2 == 1 {
                        "1"
                    } else {
                        "0"
                    },
                );
            }
        }
        let model = b2(&cases, ResearchTrack::Detector).unwrap();
        successful(&model);
        let s = model.candidates()[0].solution.as_ref().unwrap();
        assert_eq!(s.coefficients().len(), 7);
        assert_eq!(s.intercept(), "2");
        for (i, coefficient) in s.coefficients().iter().enumerate() {
            assert_eq!(
                coefficient,
                if i == varying { "1.99203187251" } else { "0" }
            );
        }
        assert_eq!(
            predict(&model, &cases[1]).unwrap().scores[0]
                .value
                .as_deref(),
            Some("2.996015936255")
        );
    }
}

#[test]
fn comparison_b2_fit_market_numeric_changes_affect_b2_but_not_b1_parameters() {
    let mut cases = examples(32);
    let old_b1 = trained(&cases, ResearchTrack::Detector).unwrap();
    let old_b2 = b2(&cases, ResearchTrack::Detector).unwrap();
    for (i, c) in cases.iter_mut().enumerate() {
        value(c, 4, if i % 2 == 1 { "1" } else { "0" });
    }
    let new_b1 = trained(&cases, ResearchTrack::Detector).unwrap();
    let new_b2 = b2(&cases, ResearchTrack::Detector).unwrap();
    assert_eq!(old_b1.parameter_hash(), new_b1.parameter_hash());
    assert_ne!(old_b2.parameter_hash(), new_b2.parameter_hash());
    assert_ne!(
        old_b2.candidates()[0]
            .solution
            .as_ref()
            .unwrap()
            .coefficients(),
        new_b2.candidates()[0]
            .solution
            .as_ref()
            .unwrap()
            .coefficients()
    );
    assert_eq!(
        predict(&old_b1, &cases[1]).unwrap().scores,
        predict(&new_b1, &cases[1]).unwrap().scores
    );
}

#[test]
fn comparison_b2_fit_unrelated_fields_do_not_enter_parameters_but_common_missing_still_blocks() {
    for track in [ResearchTrack::Common, ResearchTrack::Detector] {
        let mut cases = examples(32);
        let before = b2(&cases, track).unwrap();
        for c in &mut cases {
            for column in 7..c.cells.len() {
                value(c, column, "1");
            }
        }
        let after = b2(&cases, track).unwrap();
        assert_eq!(before.parameter_hash(), after.parameter_hash());
        assert_eq!(before.candidates(), after.candidates());
        assert_ne!(before.content_hash(), after.content_hash());
    }
    let mut cases = examples(32);
    cases[0].missing("news_event_count");
    let common = b2(&cases, ResearchTrack::Common).unwrap();
    assert_eq!(common.training().used_samples, 31);
    assert!(
        common
            .training()
            .exclusions
            .contains(&ComparisonTrainingExclusion::InsufficientSamples)
    );
    successful(&b2(&cases, ResearchTrack::Detector).unwrap());
}

#[test]
fn comparison_b2_fit_actual_market_return_gate_keeps_missing_distinct_from_unsupported() {
    let mut cases = priced_examples(32);
    let market = shared_market(&mut cases, 99);
    let last = market.days.last().unwrap();
    assert_eq!(last.observed_rows, 100);
    assert_eq!(
        (last.coverage.covered, last.coverage.expected),
        (99, Some(100))
    );
    assert!(
        market
            .cells
            .iter()
            .all(|c| matches!(c.value, ComparisonFeatureValue::Missing { .. }))
    );
    let model = b2(&cases, ResearchTrack::Detector).unwrap();
    assert_eq!(
        model.original_capability().status,
        ResearchCapabilityStatus::Degraded
    );
    assert_eq!(model.registered_samples, 32);
    assert_eq!(model.training().used_samples, 0);
    assert!(
        model
            .training()
            .exclusions
            .contains(&ComparisonTrainingExclusion::NoTrainingData)
    );
    assert!(
        !model
            .training()
            .exclusions
            .contains(&ComparisonTrainingExclusion::Unsupported)
    );
    assert!(
        model
            .candidates()
            .iter()
            .all(|c| c.status == ComparisonCandidateFitStatus::TrainingUnavailable)
    );
    successful(&trained(&cases, ResearchTrack::Detector).unwrap());
}

#[test]
fn comparison_b2_fit_missing_any_required_column_never_shrinks_model_or_training_denominator() {
    let good = examples(32);
    let fitted = b2(&good, ResearchTrack::Detector).unwrap();
    for column in 0..7 {
        let mut cases = good.clone();
        let key = cases[0].cells[column].key.clone();
        cases[0].missing(&key);
        let model = b2(&cases, ResearchTrack::Detector).unwrap();
        assert_eq!(model.scaler().columns().len(), 7);
        assert_eq!(model.training().used_samples, 31);
        assert_eq!(model.candidates().len(), 3);
        assert!(
            model
                .candidates()
                .iter()
                .all(|c| c.status == ComparisonCandidateFitStatus::TrainingUnavailable)
        );
        let prediction = predict(&fitted, &cases[0]).unwrap();
        assert!(
            prediction
                .input_exclusions
                .contains(&ComparisonCohortExclusion::MissingFeatures)
        );
        assert!(prediction.scores.iter().all(|s| s.status
            == ComparisonCandidateScoreStatus::InputExcluded
            && s.value.is_none()));
    }
}

#[test]
fn comparison_b2_fit_missing_required_source_preserves_unsupported_without_b1_fallback() {
    for family in [
        ResearchFeatureFamily::PriceHistory,
        ResearchFeatureFamily::TurnoverHistory,
        ResearchFeatureFamily::MarketProxy,
    ] {
        let mut cases = examples(32);
        let unavailable = case(&[family]);
        for c in &mut cases {
            c.capabilities = unavailable.capabilities.clone();
            c.schema = unavailable.schema.clone();
        }
        let model = b2(&cases, ResearchTrack::Detector).unwrap();
        assert_eq!(
            model.original_capability(),
            &unavailable.capabilities.baselines[&ResearchBaseline::B2]
        );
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
        assert_eq!(model.scaler().columns().len(), 7);
        assert_eq!(model.candidates().len(), 3);
        assert!(model.candidates().iter().all(|c| c.solution.is_none()));
        if family == ResearchFeatureFamily::MarketProxy {
            successful(&trained(&cases, ResearchTrack::Detector).unwrap());
        }
    }
}

#[test]
fn comparison_b2_fit_rejects_unregistered_industry_or_style_even_with_rederived_capabilities() {
    let cases = examples(32);
    let c = &cases[0];
    let (scaler, stats) = prepared_for(
        &cases,
        ResearchBaseline::B2,
        ResearchTrack::Detector,
        &dependencies(&cases),
    )
    .unwrap();
    for family in [
        ResearchFeatureFamily::HistoricalIndustry,
        ResearchFeatureFamily::HistoricalStyle,
    ] {
        let mut days = c.capabilities.sources.clone();
        let claimed = days[0].families[&ResearchFeatureFamily::MarketProxy].clone();
        days[0].families.insert(family, claimed);
        let original = derive_capabilities(
            days,
            &c.capabilities.response,
            &c.capabilities.random_seed,
            &ResearchRules::baseline(),
        )
        .unwrap();
        let error = fit_b2_candidates(
            &original,
            context(c, &scaler, cases.len(), &ComparisonRules::baseline()),
            &stats,
        )
        .unwrap_err();
        assert_eq!(
            (error.code.as_str(), error.field.as_str()),
            ("capability_missing", "comparison_model_factor_definitions")
        );
    }
}

#[test]
fn comparison_b2_fit_context_cannot_substitute_b1_or_override_fixed_sample_count() {
    let cases = examples(32);
    let c = &cases[0];
    let rules = ComparisonRules::baseline();
    for baseline in [ResearchBaseline::B1, ResearchBaseline::B2] {
        let (scaler, stats) = prepared_for(
            &cases,
            baseline,
            ResearchTrack::Detector,
            &dependencies(&cases),
        )
        .unwrap();
        let ctx = context(c, &scaler, 32, &rules);
        if baseline == ResearchBaseline::B1 {
            assert!(fit_b2_candidates(&c.capabilities, ctx, &stats).is_err());
        } else {
            assert!(fit_b1_candidates(&c.capabilities, ctx, &stats).is_err());
            assert!(
                fit_b2_candidates(
                    &c.capabilities,
                    ComparisonStatisticsContext {
                        expected_samples: 33,
                        ..ctx
                    },
                    &stats
                )
                .is_err()
            );
        }
    }
}

#[test]
fn comparison_b2_fit_future_market_values_and_unknown_labels_do_not_change_training() {
    let mut cases = examples(35);
    for (c, s) in cases[32..].iter_mut().zip([
        ResearchStage::Tune,
        ResearchStage::Calibration,
        ResearchStage::Test,
    ]) {
        stage(c, s);
    }
    let before = b2(&cases, ResearchTrack::Detector).unwrap();
    for (i, c) in cases[32..].iter_mut().enumerate() {
        value(c, 4, &(100 + i).to_string());
        label(c, &(1000 + i).to_string());
    }
    let after = b2(&cases, ResearchTrack::Detector).unwrap();
    assert_eq!(before.parameter_hash(), after.parameter_hash());
    assert_eq!(before.candidates(), after.candidates());
    assert_ne!(before.content_hash(), after.content_hash());
    let known = predict(&after, &cases[34]).unwrap();
    cases[34].unknown();
    identify(&mut cases[34], 34);
    let unknown = predict(&after, &cases[34]).unwrap();
    assert_eq!(known.scores, unknown.scores);
    assert!(!unknown.label_use_eligible);
    assert!(!unknown.in_sample);
    assert_eq!(
        unknown.transformed.unwrap().out_of_range,
        ["market_proxy_momentum_5"]
    );
}

#[test]
fn comparison_b2_fit_binary_single_class_and_numerical_failure_keep_original_reasons() {
    let mut cases = examples(32);
    binary(&mut cases, Some(true), "0.5");
    let model = b2(&cases, ResearchTrack::Detector).unwrap();
    assert_eq!(
        model.training().exclusions,
        [ComparisonTrainingExclusion::SingleClass]
    );
    binary(&mut cases, None, "0.5");
    successful(&b2(&cases, ResearchTrack::Detector).unwrap());
    let mut cases = examples(32);
    for (i, c) in cases.iter_mut().enumerate() {
        value(c, 0, "0");
        value(c, 4, &(i % 3).to_string());
        label(c, &((i % 3) as u64 * 1_000_000_000_000).to_string());
    }
    let model = b2(&cases, ResearchTrack::Detector).unwrap();
    assert!(model.training().exclusions.is_empty());
    assert!(model.candidates().iter().any(|c| c.status
        == ComparisonCandidateFitStatus::NumericalFailure
        && c.solution.is_none()
        && c.error.is_some()));
}
