//! Synthetic original news windows use M1 discovery/M2 projection; numeric design points are separate.
use super::b2_tests::{b2, shared_market};
use super::b3_tests::b3;
use super::tests::{
    context, examples, predict, prepared_for, priced_examples, successful, trained,
};
use super::*;
use crate::domain::{
    comparison_cohorts::tests::{Case, case},
    comparison_features::ComparisonFeatureValue,
    comparison_news_features::{
        ComparisonNewsFeatures, ComparisonNewsInput, news_feature_definitions, news_features,
        tests::fixture_at,
    },
    comparison_scaling::tests::{identify, value},
    comparison_statistics::tests::{dependencies, label, stage},
    research_capabilities::ResearchFeatureFamily,
    research_partitions::ResearchStage,
    research_request::ResearchTrack,
    time::TimeEvidence,
};
use chrono::Duration;

pub(super) fn b4(cases: &[Case], track: ResearchTrack) -> Result<ComparisonLinearCandidates> {
    let c = &cases[0];
    let (scaler, stats) = prepared_for(cases, ResearchBaseline::B4, track, &dependencies(cases))?;
    fit_b4_candidates(
        &c.capabilities,
        context(c, &scaler, cases.len(), &ComparisonRules::baseline()),
        &stats,
    )
}
fn attach(
    cases: &mut [Case],
    input: &ComparisonNewsInput,
    sources: &BTreeMap<String, ComparisonSourceReference>,
) -> ComparisonNewsFeatures {
    assert_eq!(cases[0].context, input.context);
    assert_eq!(input.observation.members, ["TEST.000001.SZ"]);
    let original = serde_json::to_vec(input).unwrap();
    let output = news_features(input, sources, &ComparisonRules::baseline()).unwrap();
    assert_eq!(original, serde_json::to_vec(input).unwrap());
    for c in cases {
        for cell in &output.cells {
            let column = c
                .schema
                .definitions()
                .iter()
                .position(|d| d.key == cell.key)
                .unwrap();
            c.cells[column] = cell.clone();
        }
        c.sources.extend(sources.clone());
    }
    output
}
fn window(
    c: &Case,
    bodies: &[&str],
) -> (
    ComparisonNewsInput,
    BTreeMap<String, ComparisonSourceReference>,
) {
    fixture_at(bodies, vec![], c.context.trigger_at)
}
fn column(c: &Case, key: &str) -> usize {
    c.schema
        .definitions()
        .iter()
        .position(|d| d.key == key)
        .unwrap()
}

#[test]
fn comparison_b4_fit_original_text_to_sixteen_columns_keeps_unknown_event_denominator_and_b2_limits()
 {
    let mut cases = priced_examples(36);
    shared_market(&mut cases, 100);
    let (input, sources) = window(
        &cases[0],
        &[
            "000001.SZ签订订单1亿元。",
            "000001.SZ净利润同比下降5%。",
            "000001.SZ净利润同比增长10%；000001.SZ营收同比下降5%。",
            "000001.SZ投产产能10万吨。",
            "000001.SZ开展专题交流。",
        ],
    );
    let news = attach(&mut cases, &input, &sources);
    assert_eq!(
        (
            news.counts.related_events,
            news.counts.concrete_events,
            news.counts.unknown_events
        ),
        (5, 4, 2)
    );
    assert_eq!(
        news.cells
            .iter()
            .map(|c| match &c.value {
                ComparisonFeatureValue::Observed { value } => value.as_str(),
                _ => panic!("full original window"),
            })
            .collect::<Vec<_>>(),
        ["5", "5", "0.8", "0.2", "0.2", "0.2", "0.4", "1", "7196"]
    );
    assert!(
        news.cells
            .iter()
            .all(|c| c.coverage.covered == 5 && c.coverage.expected == Some(5))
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
    let base = b2(&cases, ResearchTrack::Detector).unwrap();
    let model = b4(&cases, ResearchTrack::Detector).unwrap();
    successful(&model);
    assert_eq!(
        model.original_capability(),
        &cases[0].capabilities.baselines[&ResearchBaseline::B4]
    );
    assert_eq!(
        model.original_capability().actual_name,
        "B1+market_proxy+news"
    );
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
    assert_eq!(model.training().used_samples, 32);
    assert_eq!(model.scaler().columns().len(), 16);
    assert_eq!(&model.scaler().columns()[..7], base.scaler().columns());
    assert_eq!(
        model.scaler().columns()[7..]
            .iter()
            .map(|c| c.key.clone())
            .collect::<Vec<_>>(),
        news_feature_definitions()
            .iter()
            .map(|d| d.key.clone())
            .collect::<Vec<_>>()
    );
    assert!(
        model
            .scaler()
            .columns()
            .iter()
            .all(|c| !c.key.starts_with("concept_"))
    );
    for (a, b) in base.candidates().iter().zip(model.candidates()) {
        let a = a.solution.as_ref().unwrap();
        let b = b.solution.as_ref().unwrap();
        assert_eq!(a.coefficients(), &b.coefficients()[..7]);
        assert!(b.coefficients()[7..].iter().all(|x| x == "0"));
        assert_eq!(a.intercept(), b.intercept());
    }
    for (i, c) in cases.iter().enumerate() {
        let p = predict(&model, c).unwrap();
        assert_eq!(p.scores, predict(&base, c).unwrap().scores);
        assert_eq!(p.in_sample, i < 32 || i == 35);
        assert_eq!(p.label_use_eligible, i != 35);
    }
    assert_eq!(model, b4(&cases, ResearchTrack::Detector).unwrap());
}

#[test]
fn comparison_b4_fit_complete_empty_and_unrelated_scans_use_registered_zero_and_na() {
    for bodies in [vec![], vec!["000002.SZ签订订单1亿元。"]] {
        let mut cases = examples(32);
        let (input, sources) = window(&cases[0], &bodies);
        let news = attach(&mut cases, &input, &sources);
        assert_eq!(news.counts.related_events, 0);
        for (i, c) in news.cells.iter().enumerate() {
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
            assert_eq!(c.coverage.expected, Some(bodies.len()));
        }
        let model = b4(&cases, ResearchTrack::Detector).unwrap();
        successful(&model);
        assert_eq!(model.training().used_samples, 32);
        assert!(
            model.scaler().columns()[7..]
                .iter()
                .all(|c| c.bounds.as_ref().unwrap().minimum == "0"
                    && c.bounds.as_ref().unwrap().constant)
        );
        assert_eq!(
            predict(&model, &cases[0]).unwrap().scores,
            predict(&b2(&cases, ResearchTrack::Detector).unwrap(), &cases[0])
                .unwrap()
                .scores
        );
    }
}

#[test]
fn comparison_b4_fit_incomplete_news_is_missing_and_preserves_full_registered_rows() {
    for variant in 0..5 {
        let mut cases = examples(32);
        let (mut input, mut sources) = window(
            &cases[0],
            if variant == 3 {
                &[]
            } else {
                &["000001.SZ签订订单1亿元。"]
            },
        );
        match variant {
            0 => input.window = None,
            1 => input.window.as_mut().unwrap().complete_scan = false,
            2 => {
                let scan = &mut input.window.as_mut().unwrap().scans[0];
                scan.scanned += 1;
                scan.rejected = 1;
            }
            3 => input.window.as_mut().unwrap().scans.clear(),
            _ => {
                let w = input.window.as_mut().unwrap();
                let mut source = sources.remove(&w.source).unwrap();
                source.known_at = TimeEvidence::Missing {
                    reason: "synthetic_unknown_clock".into(),
                };
                w.source = source.fingerprint().unwrap();
                sources.insert(w.source.clone(), source);
            }
        }
        let news = attach(&mut cases, &input, &sources);
        assert!(
            news.cells
                .iter()
                .all(|c| matches!(c.value, ComparisonFeatureValue::Missing { .. }))
        );
        if variant == 2 {
            assert_eq!(
                (
                    news.cells[0].coverage.covered,
                    news.cells[0].coverage.expected
                ),
                (1, Some(2))
            );
        } else if variant != 4 {
            assert_eq!(news.cells[0].coverage.expected, None);
        }
        let model = b4(&cases, ResearchTrack::Detector).unwrap();
        assert_eq!(model.registered_samples, 32);
        assert_eq!(model.scaler().columns().len(), 16);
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
fn comparison_b4_fit_reposts_keep_training_parameters_but_preserve_different_original_audits() {
    let mut cases = examples(32);
    let (input, sources) = window(&cases[0], &["000001.SZ签订订单1亿元。"]);
    let first = attach(&mut cases, &input, &sources);
    let model = b4(&cases, ResearchTrack::Detector).unwrap();
    let (input, sources) = window(&cases[0], &vec!["000001.SZ签订订单1亿元。"; 100]);
    let repeated = attach(&mut cases, &input, &sources);
    let other = b4(&cases, ResearchTrack::Detector).unwrap();
    assert_eq!(
        (
            first.counts.related_source_articles,
            repeated.counts.related_source_articles
        ),
        (1, 100)
    );
    assert_eq!(
        (
            repeated.counts.related_events,
            repeated.counts.related_article_groups
        ),
        (1, 1)
    );
    assert_eq!(model.parameter_hash(), other.parameter_hash());
    assert_ne!(model.content_hash(), other.content_hash());
    assert_eq!(model.candidates(), other.candidates());
}

#[test]
fn comparison_b4_fit_each_registered_news_column_uses_correct_noncontiguous_mapping() {
    // Independent numeric design points verify wiring, not a joint semantic news observation.
    for (offset, definition) in news_feature_definitions().iter().enumerate() {
        let mut cases = examples(32);
        let selected = column(&cases[0], &definition.key);
        let columns = cases[0]
            .schema
            .model(ResearchBaseline::B4)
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
        let model = b4(&cases, ResearchTrack::Detector).unwrap();
        successful(&model);
        let solution = model.candidates()[0].solution.as_ref().unwrap();
        assert_eq!(solution.coefficients().len(), 16);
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
fn comparison_b4_fit_news_changes_affect_b4_and_preserve_b1_b2_b3_parameters() {
    let mut cases = examples(32);
    let a = trained(&cases, ResearchTrack::Detector).unwrap();
    let b = b2(&cases, ResearchTrack::Detector).unwrap();
    let c = b3(&cases, ResearchTrack::Detector).unwrap();
    let before = b4(&cases, ResearchTrack::Detector).unwrap();
    let index = column(&cases[0], "news_event_count");
    for (i, row) in cases.iter_mut().enumerate() {
        value(row, index, if i % 2 == 1 { "1" } else { "0" });
    }
    let after = b4(&cases, ResearchTrack::Detector).unwrap();
    assert_ne!(before.parameter_hash(), after.parameter_hash());
    assert_ne!(
        predict(&before, &cases[1]).unwrap().scores,
        predict(&after, &cases[1]).unwrap().scores
    );
    for (old, new) in [
        (a, trained(&cases, ResearchTrack::Detector).unwrap()),
        (b, b2(&cases, ResearchTrack::Detector).unwrap()),
        (c, b3(&cases, ResearchTrack::Detector).unwrap()),
    ] {
        assert_eq!(old.parameter_hash(), new.parameter_hash());
        assert_eq!(
            predict(&old, &cases[1]).unwrap().scores,
            predict(&new, &cases[1]).unwrap().scores
        );
    }
}

#[test]
fn comparison_b4_fit_unrelated_fields_and_future_segments_do_not_enter_training() {
    let mut cases = examples(35);
    for (c, s) in cases[32..].iter_mut().zip([
        ResearchStage::Tune,
        ResearchStage::Calibration,
        ResearchStage::Test,
    ]) {
        stage(c, s);
    }
    let before = b4(&cases, ResearchTrack::Detector).unwrap();
    let columns = cases[0]
        .schema
        .model(ResearchBaseline::B4)
        .columns()
        .to_vec();
    for c in &mut cases {
        for col in 0..c.cells.len() {
            if !columns.contains(&col) {
                value(c, col, "1");
            }
        }
    }
    let news = column(&cases[0], "news_event_count");
    for c in &mut cases[32..] {
        value(c, news, "100");
        label(c, "1000");
    }
    let after = b4(&cases, ResearchTrack::Detector).unwrap();
    assert_eq!(before.parameter_hash(), after.parameter_hash());
    assert_eq!(before.candidates(), after.candidates());
    assert_ne!(before.content_hash(), after.content_hash());
    let group = cases[0]
        .schema
        .model(ResearchBaseline::B5)
        .columns()
        .iter()
        .find(|col| !columns.contains(col))
        .copied()
        .unwrap();
    let key = cases[0].cells[group].key.clone();
    cases[0].missing(&key);
    assert_eq!(
        b4(&cases, ResearchTrack::Common)
            .unwrap()
            .training()
            .used_samples,
        31
    );
    successful(&b4(&cases, ResearchTrack::Detector).unwrap());
}

#[test]
fn comparison_b4_fit_missing_news_or_b2_family_stays_unsupported_without_dropping_columns() {
    for family in [
        ResearchFeatureFamily::News,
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
        let model = b4(&cases, ResearchTrack::Detector).unwrap();
        assert_eq!(
            model.original_capability(),
            &unavailable.capabilities.baselines[&ResearchBaseline::B4]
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
        assert_eq!(model.scaler().columns().len(), 16);
        assert_eq!(model.candidates().len(), 3);
        assert!(model.candidates().iter().all(|c| c.solution.is_none()));
        if family == ResearchFeatureFamily::News {
            successful(&b2(&cases, ResearchTrack::Detector).unwrap());
        }
    }
}

#[test]
fn comparison_b4_fit_baseline_replacement_and_future_news_context_are_rejected() {
    let cases = examples(32);
    for baseline in [ResearchBaseline::B2, ResearchBaseline::B3] {
        let (scaler, stats) = prepared_for(
            &cases,
            baseline,
            ResearchTrack::Detector,
            &dependencies(&cases),
        )
        .unwrap();
        assert!(
            fit_b4_candidates(
                &cases[0].capabilities,
                context(&cases[0], &scaler, 32, &ComparisonRules::baseline()),
                &stats
            )
            .is_err()
        );
    }
    let (mut input, mut sources) = window(&cases[0], &["000001.SZ签订订单1亿元。"]);
    let w = input.window.as_mut().unwrap();
    let old = w.source.clone();
    let mut source = sources[&old].clone();
    source.known_at = TimeEvidence::Trusted {
        at: input.context.trigger_at + Duration::seconds(1),
        evidence: "synthetic future".into(),
    };
    w.source = source.fingerprint().unwrap();
    sources.insert(w.source.clone(), source);
    assert!(news_features(&input, &sources, &ComparisonRules::baseline()).is_err());
    let (mut input, sources) = window(&cases[0], &["000001.SZ签订订单1亿元。"]);
    input.window.as_mut().unwrap().articles[0].published_at =
        input.context.trigger_at + Duration::seconds(1);
    assert!(news_features(&input, &sources, &ComparisonRules::baseline()).is_err());
}
