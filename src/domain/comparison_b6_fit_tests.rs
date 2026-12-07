//! Synthetic numeric design points prove model composition, never original member/state qualification.
//! Original source/proof-to-fit paths are separately accepted under task 2.9b.
use super::b2_tests::b2;
use super::b4_tests::b4;
use super::b5_tests::b5;
use super::tests::{context, examples, predict, prepared_for, successful};
use super::*;
use crate::domain::{
    comparison_cohorts::tests::{Case, case},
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

pub(crate) fn b6(cases: &[Case], track: ResearchTrack) -> Result<ComparisonLinearCandidates> {
    let c = &cases[0];
    let (scaler, stats) = prepared_for(cases, ResearchBaseline::B6, track, &dependencies(cases))?;
    fit_b6_candidates(
        &c.capabilities,
        context(c, &scaler, cases.len(), &ComparisonRules::baseline()),
        &stats,
    )
}
fn set_matrix(cases: &mut [Case], matrix: &ResearchCapabilities) {
    let schema = comparison_model_schema(matrix, &ComparisonRules::baseline()).unwrap();
    for c in cases {
        // The optional column shifts later indexes; preserve cells by registered key.
        c.cells = schema
            .definitions()
            .iter()
            .map(|d| c.cells.iter().find(|f| f.key == d.key).unwrap().clone())
            .collect();
        c.capabilities = matrix.clone();
        c.schema = schema.clone();
    }
}
fn column(c: &Case, key: &str) -> usize {
    c.schema
        .definitions()
        .iter()
        .position(|d| d.key == key)
        .unwrap()
}

#[test]
fn comparison_b6_fit_fixed_48_columns_keep_original_capability_and_unknown_predictions() {
    let mut cases = examples(36);
    for (c, s) in cases[32..35].iter_mut().zip([
        ResearchStage::Tune,
        ResearchStage::Calibration,
        ResearchStage::Test,
    ]) {
        stage(c, s);
    }
    cases[35].unknown();
    identify(&mut cases[35], 35);
    let model = b6(&cases, ResearchTrack::Detector).unwrap();
    successful(&model);
    assert_eq!(
        model.original_capability(),
        &cases[0].capabilities.baselines[&ResearchBaseline::B6]
    );
    assert_eq!(
        model.original_capability().actual_name,
        "B1+market_proxy+news+abnormal_groups+dynamic_links+validated_members+states"
    );
    assert_eq!(
        model.original_capability().status,
        ResearchCapabilityStatus::Degraded
    );
    assert_eq!(model.training().used_samples, 32);
    assert_eq!(model.training().combined_groups, 3);
    assert_eq!(model.registered_samples, 36);
    let columns = cases[0].schema.model(ResearchBaseline::B6).columns();
    assert_eq!(columns, (0..7).chain(11..52).collect::<Vec<_>>());
    assert_eq!(model.scaler().columns().len(), 48);
    assert_eq!(
        model
            .scaler()
            .columns()
            .iter()
            .map(|c| &c.key)
            .collect::<Vec<_>>(),
        columns
            .iter()
            .map(|&i| &cases[0].cells[i].key)
            .collect::<Vec<_>>()
    );
    let base = b2(&cases, ResearchTrack::Detector).unwrap();
    for (a, b) in base.candidates().iter().zip(model.candidates()) {
        let a = a.solution.as_ref().unwrap();
        let b = b.solution.as_ref().unwrap();
        assert_eq!(a.coefficients(), &b.coefficients()[..7]);
        assert!(b.coefficients()[7..].iter().all(|v| v == "0"));
        assert_eq!(a.intercept(), b.intercept());
    }
    for (i, c) in cases.iter().enumerate() {
        let p = predict(&model, c).unwrap();
        assert_eq!(p.scores, predict(&base, c).unwrap().scores);
        assert_eq!(p.in_sample, i < 32 || i == 35);
        assert_eq!(p.label_use_eligible, i != 35);
    }
    assert_eq!(model, b6(&cases, ResearchTrack::Detector).unwrap());
}

#[test]
fn comparison_b6_fit_whole_range_missing_members_fixes_47_columns_but_states_remain_required() {
    let mut cases = examples(32);
    let absent = case(&[ResearchFeatureFamily::ValidatedMembers]);
    set_matrix(&mut cases, &absent.capabilities);
    let model = b6(&cases, ResearchTrack::Detector).unwrap();
    successful(&model);
    assert_eq!(model.scaler().columns().len(), 47);
    assert_eq!(cases[0].schema.definitions().len(), 51);
    assert!(
        model
            .scaler()
            .columns()
            .iter()
            .all(|c| c.key != "member_independent_fraction")
    );
    assert_eq!(
        model
            .scaler()
            .columns()
            .iter()
            .filter(|c| c.key.starts_with("state_"))
            .count(),
        14
    );
    assert_eq!(
        model.original_capability().actual_name,
        "B1+market_proxy+news+abnormal_groups+dynamic_links+states"
    );
    assert!(
        model
            .original_capability()
            .missing_families
            .contains(&ResearchFeatureFamily::ValidatedMembers)
    );
    assert_eq!(
        model.original_capability().status,
        ResearchCapabilityStatus::Degraded
    );
    let missing = case(&[
        ResearchFeatureFamily::ValidatedMembers,
        ResearchFeatureFamily::States,
    ]);
    set_matrix(&mut cases, &missing.capabilities);
    let model = b6(&cases, ResearchTrack::Detector).unwrap();
    assert_eq!(
        model.original_capability().status,
        ResearchCapabilityStatus::Unsupported
    );
    assert_eq!(model.scaler().columns().len(), 47);
    assert!(model.candidates().iter().all(|c| c.solution.is_none()));
}

#[test]
fn comparison_b6_fit_partly_available_members_never_drop_the_column_for_missing_rows() {
    let mut cases = examples(32);
    let old = &cases[0].capabilities;
    let mut days = old.sources.clone();
    let mut later = days[0].clone();
    later.as_of += Duration::days(1);
    later.source_day_hash = content_hash(&"synthetic-later-missing-members").unwrap();
    later.families.insert(
        ResearchFeatureFamily::ValidatedMembers,
        ResearchCapabilityEvidence::Missing {
            reason: "synthetic missing current member evidence".into(),
        },
    );
    for (family, evidence) in &mut later.families {
        if let ResearchCapabilityEvidence::Available {
            source_ref_hash,
            known_at,
            received_at,
            ..
        } = evidence
        {
            *source_ref_hash = content_hash(&("synthetic later", family)).unwrap();
            *known_at = TimeEvidence::Trusted {
                at: later.as_of,
                evidence: "synthetic".into(),
            };
            *received_at = later.as_of;
        }
    }
    days.push(later);
    let matrix = derive_capabilities(
        days,
        &old.response,
        &old.random_seed,
        &ResearchRules::baseline(),
    )
    .unwrap();
    set_matrix(&mut cases, &matrix);
    let ready = b6(&cases, ResearchTrack::Detector).unwrap();
    successful(&ready);
    assert_eq!(ready.scaler().columns().len(), 48);
    assert!(
        ready
            .original_capability()
            .partial_families
            .contains(&ResearchFeatureFamily::ValidatedMembers)
    );
    assert!(
        ready
            .original_capability()
            .limitations
            .contains(&"partial_source_days:validated_members".into())
    );
    cases[0].missing("member_independent_fraction");
    let partial = b6(&cases, ResearchTrack::Detector).unwrap();
    assert_eq!(partial.registered_samples, 32);
    assert_eq!(partial.scaler().columns().len(), 48);
    assert_eq!(partial.training().used_samples, 31);
    assert!(
        partial
            .training()
            .exclusions
            .contains(&ComparisonTrainingExclusion::InsufficientSamples)
    );
    assert!(
        !partial
            .training()
            .exclusions
            .contains(&ComparisonTrainingExclusion::Unsupported)
    );
    assert!(partial.candidates().iter().all(|c| c.solution.is_none()));
    assert!(
        predict(&partial, &cases[0])
            .unwrap()
            .input_exclusions
            .contains(&ComparisonCohortExclusion::MissingFeatures)
    );
}

#[test]
fn comparison_b6_fit_each_required_family_missing_keeps_all_columns_and_unavailable_candidates() {
    for family in [
        ResearchFeatureFamily::PriceHistory,
        ResearchFeatureFamily::TurnoverHistory,
        ResearchFeatureFamily::MarketProxy,
        ResearchFeatureFamily::News,
        ResearchFeatureFamily::AbnormalGroups,
        ResearchFeatureFamily::DynamicLinks,
        ResearchFeatureFamily::States,
    ] {
        let mut cases = examples(32);
        let missing = case(&[family]);
        set_matrix(&mut cases, &missing.capabilities);
        let model = b6(&cases, ResearchTrack::Detector).unwrap();
        assert_eq!(
            model.original_capability(),
            &missing.capabilities.baselines[&ResearchBaseline::B6]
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
        assert_eq!(model.scaler().columns().len(), 48);
        assert_eq!(model.candidates().len(), 3);
        assert!(model.candidates().iter().all(|c| c.status
            == ComparisonCandidateFitStatus::TrainingUnavailable
            && c.solution.is_none()));
        assert!(
            predict(&model, &cases[0])
                .unwrap()
                .scores
                .iter()
                .all(|s| s.value.is_none())
        );
    }
}

#[test]
fn comparison_b6_fit_all_48_noncontiguous_columns_match_independent_orthogonal_reference() {
    // Numeric design only: state flags here are independent regressors, not asserted valid one-hot states.
    // Walsh columns have mean .5 and covariance I/4; y=100+sum(w*x), so b=688 and beta=250*w/251.
    // Expectations were separately calculated with 90-digit Decimal and ties-even Q12.
    let mut cases = examples(64);
    let columns = cases[0]
        .schema
        .model(ResearchBaseline::B6)
        .columns()
        .to_vec();
    for (i, c) in cases.iter_mut().enumerate() {
        let mut y = 100;
        for (j, &col) in columns.iter().enumerate() {
            let bit = (i & (j + 1)).count_ones() % 2;
            value(c, col, if bit == 1 { "1" } else { "0" });
            y += (j + 1) * bit as usize;
        }
        label(c, &y.to_string());
    }
    let model = b6(&cases, ResearchTrack::Detector).unwrap();
    successful(&model);
    let solution = model.candidates()[0].solution.as_ref().unwrap();
    assert_eq!(solution.intercept(), "688");
    assert_eq!(
        solution.coefficients(),
        [
            "0.996015936255",
            "1.99203187251",
            "2.988047808765",
            "3.98406374502",
            "4.980079681275",
            "5.97609561753",
            "6.972111553785",
            "7.96812749004",
            "8.964143426295",
            "9.96015936255",
            "10.956175298805",
            "11.95219123506",
            "12.948207171315",
            "13.94422310757",
            "14.940239043825",
            "15.93625498008",
            "16.932270916335",
            "17.92828685259",
            "18.924302788845",
            "19.9203187251",
            "20.916334661355",
            "21.91235059761",
            "22.908366533865",
            "23.90438247012",
            "24.900398406375",
            "25.896414342629",
            "26.892430278884",
            "27.888446215139",
            "28.884462151394",
            "29.880478087649",
            "30.876494023904",
            "31.872509960159",
            "32.868525896414",
            "33.864541832669",
            "34.860557768924",
            "35.856573705179",
            "36.852589641434",
            "37.848605577689",
            "38.844621513944",
            "39.840637450199",
            "40.836653386454",
            "41.832669322709",
            "42.828685258964",
            "43.824701195219",
            "44.820717131474",
            "45.816733067729",
            "46.812749003984",
            "47.808764940239"
        ]
    );
    assert_eq!(
        predict(&model, &cases[0]).unwrap().scores[0]
            .value
            .as_deref(),
        Some("102.342629482071")
    );
}

#[test]
fn comparison_b6_fit_dynamic_families_affect_only_dependent_model_parameters() {
    for (key, news, groups) in [
        ("news_event_count", true, false),
        ("group_count", false, true),
        ("dynamic_news_pair_count", false, false),
        ("member_independent_fraction", false, false),
        ("state_frozen_breadth", false, false),
    ] {
        let mut cases = examples(32);
        let old = [
            b2(&cases, ResearchTrack::Detector).unwrap(),
            b4(&cases, ResearchTrack::Detector).unwrap(),
            b5(&cases, ResearchTrack::Detector).unwrap(),
            b6(&cases, ResearchTrack::Detector).unwrap(),
        ];
        let col = column(&cases[0], key);
        for (i, c) in cases.iter_mut().enumerate() {
            value(c, col, if i % 2 == 1 { "1" } else { "0" });
        }
        let new = [
            b2(&cases, ResearchTrack::Detector).unwrap(),
            b4(&cases, ResearchTrack::Detector).unwrap(),
            b5(&cases, ResearchTrack::Detector).unwrap(),
            b6(&cases, ResearchTrack::Detector).unwrap(),
        ];
        for ((a, b), changed) in old.iter().zip(&new).zip([false, news, groups, true]) {
            assert_eq!(a.parameter_hash() != b.parameter_hash(), changed, "{key}");
            assert_eq!(
                predict(a, &cases[1]).unwrap().scores != predict(b, &cases[1]).unwrap().scores,
                changed,
                "{key}"
            );
        }
    }
}

#[test]
fn comparison_b6_fit_supported_family_with_missing_cell_cannot_turn_into_a_smaller_model() {
    for key in [
        "news_event_count",
        "group_count",
        "dynamic_news_pair_count",
        "member_independent_fraction",
        "state_frozen_breadth",
        "state_is_expanding",
    ] {
        let mut cases = examples(32);
        for c in &mut cases {
            c.missing(key);
        }
        let model = b6(&cases, ResearchTrack::Detector).unwrap();
        assert_eq!(
            model.original_capability().status,
            ResearchCapabilityStatus::Degraded
        );
        assert_eq!(model.scaler().columns().len(), 48);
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
        assert!(model.candidates().iter().all(|c| c.solution.is_none()));
        assert!(
            predict(&model, &cases[0])
                .unwrap()
                .input_exclusions
                .contains(&ComparisonCohortExclusion::MissingFeatures)
        );
    }
}

#[test]
fn comparison_b6_fit_concepts_future_stages_and_common_population_are_separate() {
    let mut cases = examples(35);
    for (c, s) in cases[32..].iter_mut().zip([
        ResearchStage::Tune,
        ResearchStage::Calibration,
        ResearchStage::Test,
    ]) {
        stage(c, s);
    }
    let before = b6(&cases, ResearchTrack::Detector).unwrap();
    for c in &mut cases {
        for col in 7..11 {
            value(c, col, "1");
        }
    }
    let columns = cases[0]
        .schema
        .model(ResearchBaseline::B6)
        .columns()
        .to_vec();
    for c in &mut cases[32..] {
        for &col in &columns {
            value(c, col, "1");
        }
        label(c, "1000");
    }
    let after = b6(&cases, ResearchTrack::Detector).unwrap();
    assert_eq!(before.parameter_hash(), after.parameter_hash());
    assert_eq!(before.candidates(), after.candidates());
    assert_ne!(before.content_hash(), after.content_hash());
    let key = cases[0].cells[7].key.clone();
    cases[0].missing(&key);
    assert_eq!(
        b6(&cases, ResearchTrack::Common)
            .unwrap()
            .training()
            .used_samples,
        31
    );
    successful(&b6(&cases, ResearchTrack::Detector).unwrap());
    set_matrix(
        &mut cases,
        &case(&[ResearchFeatureFamily::HistoricalConcept]).capabilities,
    );
    successful(&b6(&cases, ResearchTrack::Common).unwrap());
}

#[test]
fn comparison_b6_fit_rejects_other_baselines_and_recomputed_future_source_identity() {
    let mut cases = examples(32);
    for baseline in [ResearchBaseline::B4, ResearchBaseline::B5] {
        let (scaler, stats) = prepared_for(
            &cases,
            baseline,
            ResearchTrack::Detector,
            &dependencies(&cases),
        )
        .unwrap();
        assert!(
            fit_b6_candidates(
                &cases[0].capabilities,
                context(&cases[0], &scaler, 32, &ComparisonRules::baseline()),
                &stats
            )
            .is_err()
        );
    }
    let model = b6(&cases, ResearchTrack::Detector).unwrap();
    let col = column(&cases[0], "state_frozen_breadth");
    let old = cases[0].cells[col].sources[0].clone();
    let mut source = cases[0].sources[&old].clone();
    source.known_at = TimeEvidence::Trusted {
        at: cases[0].context.trigger_at + Duration::seconds(1),
        evidence: "synthetic future".into(),
    };
    source.received_at = cases[0].context.trigger_at + Duration::seconds(1);
    let id = source.fingerprint().unwrap();
    cases[0].sources.insert(id.clone(), source);
    cases[0].cells[col].sources = vec![id];
    assert!(predict(&model, &cases[0]).is_err());
    assert!(b6(&cases, ResearchTrack::Detector).is_err());
}
