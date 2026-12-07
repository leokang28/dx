//! Synthetic saved M1 group/member bodies and real M2 projection; numeric design points are separate.
use super::b2_tests::{b2, shared_market};
use super::b3_tests::b3;
use super::b4_tests::b4;
use super::tests::{
    context, examples, predict, prepared_for, priced_examples_with_members, successful, trained,
};
use super::*;
use crate::domain::{
    comparison_cohorts::tests::{Case, case},
    comparison_features::ComparisonFeatureValue,
    comparison_group_features::{
        ComparisonGroupFeatures, ComparisonGroupInput, group_feature_definitions, group_features,
        tests::{fixture_at, group_origin, make_untested, refresh},
    },
    comparison_scaling::tests::{identify, value},
    comparison_statistics::tests::{dependencies, label, stage},
    research_capabilities::{
        ResearchCapabilityEvidence, ResearchFeatureFamily, derive_capabilities,
    },
    research_partitions::ResearchStage,
    research_request::ResearchTrack,
    research_rules::ResearchRules,
    time::TimeEvidence,
};
use chrono::Duration;

type Inventory = BTreeMap<String, ComparisonSourceReference>;

pub(super) fn b5(cases: &[Case], track: ResearchTrack) -> Result<ComparisonLinearCandidates> {
    let c = &cases[0];
    let (scaler, stats) = prepared_for(cases, ResearchBaseline::B5, track, &dependencies(cases))?;
    fit_b5_candidates(
        &c.capabilities,
        context(c, &scaler, cases.len(), &ComparisonRules::baseline()),
        &stats,
    )
}
fn column(c: &Case, key: &str) -> usize {
    c.schema
        .definitions()
        .iter()
        .position(|d| d.key == key)
        .unwrap()
}
fn attach(
    cases: &mut [Case],
    input: &ComparisonGroupInput,
    sources: &Inventory,
) -> ComparisonGroupFeatures {
    assert_eq!(cases[0].context, input.context);
    let original = serde_json::to_vec(input).unwrap();
    let out = group_features(input, sources, &ComparisonRules::baseline()).unwrap();
    assert_eq!(original, serde_json::to_vec(input).unwrap());
    for c in cases {
        for cell in &out.cells {
            let index = column(c, &cell.key);
            c.cells[index] = cell.clone();
        }
        c.sources.extend(sources.clone());
    }
    out
}
fn original_limits(cases: &mut [Case], out: &ComparisonGroupFeatures) {
    // Synthetic original capability evidence: fitting must not erase source restrictions.
    let c = &cases[0];
    let mut days = c.capabilities.sources.clone();
    let ResearchCapabilityEvidence::Available { limitations, .. } = days[0]
        .families
        .get_mut(&ResearchFeatureFamily::AbnormalGroups)
        .unwrap()
    else {
        panic!("synthetic original group source available")
    };
    limitations.extend(out.limitations.iter().cloned());
    limitations.extend(
        out.groups
            .iter()
            .flat_map(|g| g.limitations.iter().cloned()),
    );
    limitations.sort();
    limitations.dedup();
    let capabilities = derive_capabilities(
        days,
        &c.capabilities.response,
        &c.capabilities.random_seed,
        &ResearchRules::baseline(),
    )
    .unwrap();
    let schema = comparison_model_schema(&capabilities, &ComparisonRules::baseline()).unwrap();
    for c in cases {
        c.capabilities = capabilities.clone();
        c.schema = schema.clone();
    }
}

#[test]
fn comparison_b5_fit_complete_group_path_preserves_original_four_member_denominator_and_limits() {
    let mut cases = priced_examples_with_members(36, 4);
    shared_market(&mut cases, 100);
    let (mut input, sources) = fixture_at(cases[0].context.trigger_at);
    group_origin(&mut input);
    assert_eq!(
        input.observation.members,
        [
            "TEST.000001.SZ",
            "TEST.000002.SZ",
            "TEST.000003.SZ",
            "TEST.000004.SZ"
        ]
    );
    assert!(
        cases[0].cells[..4]
            .iter()
            .all(|c| c.coverage.covered == 4 && c.coverage.expected == Some(4))
    );
    let out = attach(&mut cases, &input, &sources);
    assert_eq!(
        out.cells
            .iter()
            .map(|c| match &c.value {
                ComparisonFeatureValue::Observed { value } => value.as_str(),
                _ => panic!("complete group source"),
            })
            .collect::<Vec<_>>(),
        ["2", "1", "0.833333333334", "0.775", "3", "0.5", "0", "1"]
    );
    assert_eq!(
        (out.counts.original_members, out.counts.matched_members),
        (4, 4)
    );
    assert_eq!(out.counts.matched_group_member_references, 7);
    assert_eq!(
        (
            out.counts.passed_labels,
            out.counts.complete_null_unvalidated,
            out.counts.untested
        ),
        (1, 1, 0)
    );
    assert_eq!(
        (
            out.cells[4].coverage.covered,
            out.cells[4].coverage.expected
        ),
        (4, Some(4))
    );
    original_limits(&mut cases, &out);
    for (c, s) in cases[32..35].iter_mut().zip([
        ResearchStage::Tune,
        ResearchStage::Calibration,
        ResearchStage::Test,
    ]) {
        stage(c, s);
    }
    cases[35].unknown();
    identify(&mut cases[35], 35);
    let base = b2(&cases, ResearchTrack::Detector).unwrap();
    let model = b5(&cases, ResearchTrack::Detector).unwrap();
    successful(&model);
    assert_eq!(
        model.original_capability(),
        &cases[0].capabilities.baselines[&ResearchBaseline::B5]
    );
    assert_eq!(
        model.original_capability().actual_name,
        "B1+market_proxy+abnormal_groups"
    );
    assert_eq!(
        model.original_capability().status,
        ResearchCapabilityStatus::Degraded
    );
    for family in [
        ResearchFeatureFamily::HistoricalIndustry,
        ResearchFeatureFamily::HistoricalStyle,
    ] {
        assert!(
            model
                .original_capability()
                .missing_families
                .contains(&family)
        );
    }
    assert!(
        out.limitations
            .iter()
            .all(|l| model.original_capability().limitations.contains(l))
    );
    assert_eq!(model.training().used_samples, 32);
    assert_eq!(model.training().combined_groups, 3);
    assert_eq!(model.scaler().columns().len(), 15);
    assert_eq!(&model.scaler().columns()[..7], base.scaler().columns());
    assert_eq!(
        model.scaler().columns()[7..]
            .iter()
            .map(|c| &c.key)
            .collect::<Vec<_>>(),
        group_feature_definitions()
            .iter()
            .map(|d| &d.key)
            .collect::<Vec<_>>()
    );
    for (a, b) in base.candidates().iter().zip(model.candidates()) {
        let a = a.solution.as_ref().unwrap();
        let b = b.solution.as_ref().unwrap();
        assert_eq!(a.coefficients(), &b.coefficients()[..7]);
        assert!(b.coefficients()[7..].iter().all(|c| c == "0"));
        assert_eq!(a.intercept(), b.intercept());
    }
    for (i, c) in cases.iter().enumerate() {
        let p = predict(&model, c).unwrap();
        assert_eq!(p.scores, predict(&base, c).unwrap().scores);
        assert_eq!(p.in_sample, i < 32 || i == 35);
        assert_eq!(p.label_use_eligible, i != 35);
    }
    assert_eq!(model, b5(&cases, ResearchTrack::Detector).unwrap());
}

#[test]
fn comparison_b5_fit_unexecuted_and_complete_unvalidated_groups_do_not_become_validated() {
    for untested in [false, true] {
        let mut cases = examples(32);
        let (mut input, sources) = fixture_at(cases[0].context.trigger_at);
        if untested {
            make_untested(&mut input, &sources);
        } else {
            for g in &mut input.window.as_mut().unwrap().groups {
                g.status = "unvalidated_candidate".into();
            }
            refresh(&mut input, &sources);
        }
        let out = attach(&mut cases, &input, &sources);
        assert_eq!(out.groups.len(), 2);
        assert_eq!(out.counts.passed_labels, 0);
        assert_eq!(out.counts.untested, if untested { 2 } else { 0 });
        assert_eq!(
            out.counts.complete_null_unvalidated,
            if untested { 0 } else { 2 }
        );
        assert_eq!(
            out.cells[5].value,
            ComparisonFeatureValue::Observed { value: "0".into() }
        );
        assert_eq!(
            out.cells[6].value,
            ComparisonFeatureValue::Observed {
                value: if untested { "1" } else { "0" }.into()
            }
        );
        assert!(
            out.groups
                .iter()
                .all(|g| g.statistical_status == "unvalidated_candidate" && g.untested == untested)
        );
        if untested {
            assert_eq!(
                out.window.as_ref().unwrap().null_reason.as_deref(),
                Some("time_or_cancellation_budget")
            );
            assert!(out.groups.iter().all(|g| {
                g.limitations
                    .contains(&"statistical_control_unavailable".into())
            }));
        }
        original_limits(&mut cases, &out);
        let model = b5(&cases, ResearchTrack::Detector).unwrap();
        successful(&model);
        assert_eq!(
            model.original_capability(),
            &cases[0].capabilities.baselines[&ResearchBaseline::B5]
        );
        assert!(
            model
                .original_capability()
                .limitations
                .contains(&"passed_label_is_not_a_probability_and_untested_is_not_failed".into())
        );
        assert_eq!(model.training().used_samples, 32);
        assert_eq!(model.training().combined_groups, 3);
        assert!(!cases[0].capabilities.research_eligible);
    }
}

#[test]
fn comparison_b5_fit_complete_empty_and_unmatched_groups_keep_explicit_zero_and_na() {
    for empty in [false, true] {
        let mut cases = examples(32);
        let (mut input, sources) = fixture_at(cases[0].context.trigger_at);
        input.observation.members = vec!["TEST.000005.SZ".into()];
        if empty {
            let w = input.window.as_mut().unwrap();
            w.groups.clear();
            w.expected_groups = 0;
            w.member_features = None;
            refresh(&mut input, &sources);
        }
        let out = attach(&mut cases, &input, &sources);
        assert_eq!(out.counts.matched_groups, 0);
        assert_eq!(
            out.window.as_ref().unwrap().original_groups,
            if empty { 0 } else { 2 }
        );
        for (i, c) in out.cells.iter().enumerate() {
            if [0, 1, 7].contains(&i) {
                assert!(matches!(
                    c.value,
                    ComparisonFeatureValue::KnownAbsence { .. }
                ));
            } else {
                assert!(matches!(
                    c.value,
                    ComparisonFeatureValue::NotApplicable { .. }
                ));
            }
        }
        let model = b5(&cases, ResearchTrack::Detector).unwrap();
        successful(&model);
        assert!(
            model.scaler().columns()[7..]
                .iter()
                .all(|c| c.bounds.as_ref().unwrap().constant
                    && c.bounds.as_ref().unwrap().minimum == "0")
        );
        assert_eq!(
            predict(&model, &cases[1]).unwrap().scores,
            predict(&b2(&cases, ResearchTrack::Detector).unwrap(), &cases[1])
                .unwrap()
                .scores
        );
    }
}

#[test]
fn comparison_b5_fit_missing_inventory_and_member_strength_keep_complete_registered_population() {
    for variant in 0..6 {
        let mut cases = examples(32);
        let (mut input, mut sources) = fixture_at(cases[0].context.trigger_at);
        match variant {
            0 => input.window = None,
            1 => input.window.as_mut().unwrap().complete_inventory = false,
            2 => {
                let w = input.window.as_mut().unwrap();
                let mut source = sources.remove(&w.source).unwrap();
                source.known_at = TimeEvidence::Missing {
                    reason: "synthetic unknown clock".into(),
                };
                w.source = source.fingerprint().unwrap();
                sources.insert(w.source.clone(), source);
            }
            3 => input.window.as_mut().unwrap().member_features = None,
            4 => {
                let f = &mut input
                    .window
                    .as_mut()
                    .unwrap()
                    .member_features
                    .as_mut()
                    .unwrap()[3];
                f.graph_qualified = false;
                let p = &mut f.residuals[0];
                p.z = None;
                p.residual = None;
                p.fit = None;
                p.status = "insufficient_history".into();
            }
            _ => {
                let f = &mut input
                    .window
                    .as_mut()
                    .unwrap()
                    .member_features
                    .as_mut()
                    .unwrap()[3];
                f.residuals[0].date -= Duration::days(1);
                f.residuals[0].fit.as_mut().unwrap().training_to -= Duration::days(1);
            }
        }
        let out = attach(&mut cases, &input, &sources);
        if variant < 3 {
            assert!(
                out.cells
                    .iter()
                    .all(|c| matches!(c.value, ComparisonFeatureValue::Missing { .. }))
            );
        } else {
            assert!(matches!(
                out.cells[4].value,
                ComparisonFeatureValue::Missing { .. }
            ));
            assert!(
                out.cells
                    .iter()
                    .enumerate()
                    .filter(|(i, _)| *i != 4)
                    .all(|(_, c)| matches!(c.value, ComparisonFeatureValue::Observed { .. }))
            );
            assert_eq!(out.groups.len(), 2);
            assert_eq!(out.counts.matched_group_member_references, 7);
            assert_eq!(
                (
                    out.cells[4].coverage.covered,
                    out.cells[4].coverage.expected
                ),
                (if variant == 3 { 0 } else { 3 }, Some(4))
            );
        }
        let model = b5(&cases, ResearchTrack::Detector).unwrap();
        assert_eq!(model.registered_samples, 32);
        assert_eq!(model.scaler().columns().len(), 15);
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
        successful(&b2(&cases, ResearchTrack::Detector).unwrap());
    }
}

#[test]
fn comparison_b5_fit_all_eight_columns_follow_registered_noncontiguous_mapping() {
    // Numeric design points test each coefficient, not semantically complete group observations.
    for (offset, definition) in group_feature_definitions().iter().enumerate() {
        let mut cases = examples(32);
        let selected = column(&cases[0], &definition.key);
        let columns = cases[0]
            .schema
            .model(ResearchBaseline::B5)
            .columns()
            .to_vec();
        for (i, c) in cases.iter_mut().enumerate() {
            for &col in &columns {
                value(
                    c,
                    col,
                    if col == selected && i % 2 == 1 {
                        "1"
                    } else {
                        "0"
                    },
                );
            }
        }
        let model = b5(&cases, ResearchTrack::Detector).unwrap();
        successful(&model);
        let solution = model.candidates()[0].solution.as_ref().unwrap();
        assert_eq!(solution.coefficients().len(), 15);
        for (i, coefficient) in solution.coefficients().iter().enumerate() {
            assert_eq!(
                coefficient,
                if i == 7 + offset {
                    "1.99203187251"
                } else {
                    "0"
                }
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
fn comparison_b5_fit_group_changes_affect_b5_and_preserve_b1_through_b4() {
    let mut cases = examples(32);
    let original = [
        trained(&cases, ResearchTrack::Detector).unwrap(),
        b2(&cases, ResearchTrack::Detector).unwrap(),
        b3(&cases, ResearchTrack::Detector).unwrap(),
        b4(&cases, ResearchTrack::Detector).unwrap(),
    ];
    let before = b5(&cases, ResearchTrack::Detector).unwrap();
    let index = column(&cases[0], "group_count");
    for (i, c) in cases.iter_mut().enumerate() {
        value(c, index, if i % 2 == 1 { "1" } else { "0" });
    }
    let after = b5(&cases, ResearchTrack::Detector).unwrap();
    assert_ne!(before.parameter_hash(), after.parameter_hash());
    assert_ne!(
        predict(&before, &cases[1]).unwrap().scores,
        predict(&after, &cases[1]).unwrap().scores
    );
    let changed = [
        trained(&cases, ResearchTrack::Detector).unwrap(),
        b2(&cases, ResearchTrack::Detector).unwrap(),
        b3(&cases, ResearchTrack::Detector).unwrap(),
        b4(&cases, ResearchTrack::Detector).unwrap(),
    ];
    for (a, b) in original.iter().zip(&changed) {
        assert_eq!(a.parameter_hash(), b.parameter_hash());
        assert_eq!(
            predict(a, &cases[1]).unwrap().scores,
            predict(b, &cases[1]).unwrap().scores
        );
    }
    let news = column(&cases[0], "news_event_count");
    for (i, c) in cases.iter_mut().enumerate() {
        value(c, news, if i % 2 == 1 { "1" } else { "0" });
    }
    assert_eq!(
        after.parameter_hash(),
        b5(&cases, ResearchTrack::Detector)
            .unwrap()
            .parameter_hash()
    );
    assert_ne!(
        changed[3].parameter_hash(),
        b4(&cases, ResearchTrack::Detector)
            .unwrap()
            .parameter_hash()
    );
}

#[test]
fn comparison_b5_fit_other_fields_future_stages_and_common_missing_news_remain_separate() {
    let mut cases = examples(35);
    for (c, s) in cases[32..].iter_mut().zip([
        ResearchStage::Tune,
        ResearchStage::Calibration,
        ResearchStage::Test,
    ]) {
        stage(c, s);
    }
    let before = b5(&cases, ResearchTrack::Detector).unwrap();
    let columns = cases[0]
        .schema
        .model(ResearchBaseline::B5)
        .columns()
        .to_vec();
    for c in &mut cases {
        for col in 0..c.cells.len() {
            if !columns.contains(&col) {
                value(c, col, "1");
            }
        }
    }
    let group = column(&cases[0], "group_count");
    for c in &mut cases[32..] {
        value(c, group, "100");
        label(c, "1000");
    }
    let after = b5(&cases, ResearchTrack::Detector).unwrap();
    assert_eq!(before.parameter_hash(), after.parameter_hash());
    assert_eq!(before.candidates(), after.candidates());
    assert_ne!(before.content_hash(), after.content_hash());
    cases[0].missing("news_event_count");
    let common = b5(&cases, ResearchTrack::Common).unwrap();
    assert_eq!(common.training().used_samples, 31);
    assert!(
        common
            .training()
            .exclusions
            .contains(&ComparisonTrainingExclusion::InsufficientSamples)
    );
    successful(&b5(&cases, ResearchTrack::Detector).unwrap());
}

#[test]
fn comparison_b5_fit_missing_groups_or_b2_family_keeps_unsupported_fifteen_column_model() {
    for family in [
        ResearchFeatureFamily::AbnormalGroups,
        ResearchFeatureFamily::PriceHistory,
        ResearchFeatureFamily::TurnoverHistory,
        ResearchFeatureFamily::MarketProxy,
    ] {
        let mut cases = examples(32);
        let unavailable = case(&[family]);
        for c in &mut cases {
            c.schema = unavailable.schema.clone();
            c.capabilities = unavailable.capabilities.clone();
        }
        let model = b5(&cases, ResearchTrack::Detector).unwrap();
        assert_eq!(
            model.original_capability(),
            &unavailable.capabilities.baselines[&ResearchBaseline::B5]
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
        assert_eq!(model.registered_samples, 32);
        assert_eq!(model.scaler().columns().len(), 15);
        assert_eq!(model.candidates().len(), 3);
        assert!(model.candidates().iter().all(|c| c.solution.is_none()));
        if family == ResearchFeatureFamily::AbnormalGroups {
            successful(&b2(&cases, ResearchTrack::Detector).unwrap());
        }
    }
}

#[test]
fn comparison_b5_fit_rejects_replaced_context_missing_member_row_and_future_group_source() {
    let cases = examples(32);
    for baseline in [ResearchBaseline::B2, ResearchBaseline::B4] {
        let (scaler, stats) = prepared_for(
            &cases,
            baseline,
            ResearchTrack::Detector,
            &dependencies(&cases),
        )
        .unwrap();
        assert!(
            fit_b5_candidates(
                &cases[0].capabilities,
                context(&cases[0], &scaler, 32, &ComparisonRules::baseline()),
                &stats
            )
            .is_err()
        );
    }
    let (mut input, sources) = fixture_at(cases[0].context.trigger_at);
    input
        .window
        .as_mut()
        .unwrap()
        .member_features
        .as_mut()
        .unwrap()
        .pop();
    assert!(group_features(&input, &sources, &ComparisonRules::baseline()).is_err());
    let (mut input, mut sources) = fixture_at(cases[0].context.trigger_at);
    let w = input.window.as_mut().unwrap();
    let mut source = sources.remove(&w.source).unwrap();
    source.known_at = TimeEvidence::Unverified {
        at: input.context.trigger_at + Duration::seconds(1),
        reason: "synthetic future".into(),
    };
    w.source = source.fingerprint().unwrap();
    sources.insert(w.source.clone(), source);
    assert!(group_features(&input, &sources, &ComparisonRules::baseline()).is_err());
}
