//! Synthetic original rows; labels/isolation use existing algorithms, values are explicit fixtures.
use super::*;
use crate::domain::{
    comparison_cohorts::tests::{Case, case},
    comparison_scaling::tests::{identify, inputs, row, value},
    comparison_statistics::tests::{label, stage},
    research_capabilities::{ResearchFeatureFamily, derive_capabilities},
    research_labels::ResearchLabelValue,
    research_request::ResearchComparison,
    research_rules::ResearchRules,
};

fn batch(cases: &[Case], offset: usize) -> Vec<ComparisonB0Input<'_>> {
    cases
        .iter()
        .enumerate()
        .map(|(i, c)| ComparisonB0Input {
            ordinal: offset + i,
            row: row(c),
        })
        .collect()
}
pub(crate) fn build(
    cases: &[Case],
    track: ResearchTrack,
    chunk: usize,
) -> Result<ComparisonB0Model> {
    let template = case(&[]);
    let original = cases.first().unwrap_or(&template);
    let rules = ComparisonRules::baseline();
    let mut builder = ComparisonB0Builder::new(
        &original.capabilities,
        &original.label.as_ref().unwrap().target,
        track,
        cases.len(),
        &rules,
    )?;
    for (index, rows) in cases.chunks(chunk).enumerate() {
        builder.accept(&batch(rows, index * chunk), &original.sources)?;
    }
    builder.finish()
}
fn predict(model: &ComparisonB0Model, c: &Case) -> Result<ComparisonB0Prediction> {
    model.predict(&c.schema, row(c), &c.sources, &ComparisonRules::baseline())
}
pub(crate) fn continuous(values: &[&str]) -> Vec<Case> {
    let mut cases = inputs(&vec!["0"; values.len()]);
    for (i, (c, y)) in cases.iter_mut().zip(values).enumerate() {
        label(c, y);
        c.isolation.interval.sample_id = format!("{:064x}", i + 1);
    }
    cases
}
fn binary(values: &[(&str, bool)], threshold: &str, comparison: ResearchComparison) -> Vec<Case> {
    let mut cases = continuous(&vec!["0"; values.len()]);
    for (c, (measurement, positive)) in cases.iter_mut().zip(values) {
        let id = c.isolation.interval.sample_id.clone();
        let old = c.label.as_mut().unwrap();
        old.target.response = ResearchResponse::Binary {
            comparison,
            threshold: threshold.into(),
        };
        old.value = Some(ResearchLabelValue::Binary {
            measurement: (*measurement).into(),
            positive: *positive,
        });
        old.content_hash = old.fingerprint().unwrap();
        c.isolate(true);
        c.isolation.interval.sample_id = id;
        c.capabilities = derive_capabilities(
            c.capabilities.sources.clone(),
            &c.label.as_ref().unwrap().target.response,
            &c.capabilities.random_seed,
            &ResearchRules::baseline(),
        )
        .unwrap();
        c.schema = comparison_model_schema(&c.capabilities, &ComparisonRules::baseline()).unwrap();
    }
    cases
}
fn query(cases: &mut Vec<Case>) -> Case {
    let mut q = cases[0].clone();
    stage(&mut q, ResearchStage::Test);
    q.isolation.interval.sample_id = "0".repeat(64);
    cases.push(q.clone());
    q
}

#[test]
fn comparison_b0_continuous_keeps_mean_and_seeded_original_training_response() {
    let mut cases = continuous(&["1", "3", "8"]);
    let q = query(&mut cases);
    let model = build(&cases, ResearchTrack::Detector, 2).unwrap();
    assert_eq!(model.training_samples(), 3);
    assert_eq!(model.historical().value.as_deref(), Some("4"));
    assert_eq!(
        model.original_capability(),
        &cases[0].capabilities.baselines[&ResearchBaseline::B0]
    );
    let actual = predict(&model, &q).unwrap();
    assert_eq!(
        actual.historical.kind,
        ComparisonB0ControlKind::TrainingMean
    );
    assert_eq!(
        actual.random.kind,
        ComparisonB0ControlKind::SeededTrainingResponse
    );
    assert_eq!(actual.historical.value.as_deref(), Some("4"));
    assert_eq!(actual.random.value.as_deref(), Some("3"));
    let draw = actual.draw.unwrap();
    assert_eq!(draw.training_index, Some(1));
    assert_eq!(draw.training_sample_id, Some(format!("{:064x}", 2)));
    assert!(!actual.in_sample);
    assert!(actual.input_exclusions.is_empty());
}

#[test]
fn comparison_b0_random_entropy_matches_independent_sha256_decimal_reference() {
    // Independent Python hashlib/90-digit Decimal fixture is retained in the acceptance evidence.
    let (hash, word) = random_word("0123456789abcdef", &"0".repeat(64)).unwrap();
    assert_eq!(
        hash,
        "561e7417caa778e006288674042ec53feb2fe0db4ff2bcf19b5038401a9458a5"
    );
    assert_eq!(word, 6205524982096165088);
    assert_eq!(binary_score(word).unwrap(), "0.33640218335");
    assert_eq!(sample_index(word, 3).unwrap(), 1);
    assert_eq!(sample_index(word, 257).unwrap(), 86);
    for (u, expected) in [(0, "0"), (1u64 << 63, "0.5"), (u64::MAX, "1")] {
        assert_eq!(binary_score(u).unwrap(), expected);
    }
    for n in [1, 3, 65536] {
        assert_eq!(sample_index(0, n).unwrap(), 0);
        assert_eq!(sample_index(u64::MAX, n).unwrap(), n - 1);
    }
    assert!(sample_index(1, 0).is_err());
    assert!(sample_index(1, 65537).is_err());
}

#[test]
fn comparison_b0_binary_rate_checks_exact_threshold_and_keeps_independent_uniform_score() {
    let mut cases = binary(
        &[
            ("0.1234567890123456789012345678", false),
            ("0.1234567890123456789012345679", true),
        ],
        "0.1234567890123456789012345678",
        ResearchComparison::Gt,
    );
    let q = query(&mut cases);
    let model = build(&cases, ResearchTrack::Detector, 2).unwrap();
    assert_eq!(model.training_state(), ComparisonB0TrainingState::Available);
    assert_eq!(model.historical().value.as_deref(), Some("0.5"));
    assert_eq!(model.positive_samples, Some(1));
    let actual = predict(&model, &q).unwrap();
    assert_eq!(
        actual.historical.kind,
        ComparisonB0ControlKind::TrainingRate
    );
    assert_eq!(
        actual.random.kind,
        ComparisonB0ControlKind::SeededUniformScore
    );
    assert_eq!(actual.random.value.as_deref(), Some("0.33640218335"));
    assert!(actual.draw.unwrap().training_index.is_none());
    let old = cases[1].label.as_mut().unwrap();
    if let Some(ResearchLabelValue::Binary { positive, .. }) = &mut old.value {
        *positive = false;
    }
    old.content_hash = old.fingerprint().unwrap();
    cases[1].isolate(true);
    cases[1].isolation.interval.sample_id = format!("{:064x}", 2);
    assert!(build(&cases, ResearchTrack::Detector, 2).is_err());
}

#[test]
fn comparison_b0_single_class_keeps_rate_and_random_without_training_size_gate() {
    for (measurement, positive, rate) in [("0", false, "0"), ("1", true, "1")] {
        let mut cases = binary(&[(measurement, positive)], "0.5", ResearchComparison::Ge);
        let q = query(&mut cases);
        let model = build(&cases, ResearchTrack::Common, 1).unwrap();
        assert_eq!(model.training_samples(), 1);
        assert_eq!(
            model.training_state(),
            ComparisonB0TrainingState::SingleClass
        );
        let actual = predict(&model, &q).unwrap();
        assert_eq!(actual.historical.value.as_deref(), Some(rate));
        assert_eq!(actual.random.value.as_deref(), Some("0.33640218335"));
        assert_eq!(
            actual.training_state,
            ComparisonB0TrainingState::SingleClass
        );
    }
}

#[test]
fn comparison_b0_empty_and_unknown_training_keep_both_controls_missing() {
    let empty = build(&[], ResearchTrack::Detector, 1).unwrap();
    let c = case(&[]);
    assert_eq!(
        empty.training_state(),
        ComparisonB0TrainingState::NoTrainingData
    );
    let actual = predict(&empty, &c).unwrap();
    for control in [&actual.historical, &actual.random] {
        assert_eq!(control.status, ComparisonB0ControlStatus::NoTrainingData);
        assert!(control.value.is_none());
    }
    assert!(actual.draw.is_none());
    let mut cases = continuous(&["0", "1"]);
    for (i, c) in cases.iter_mut().enumerate() {
        c.unknown();
        identify(c, i);
    }
    let unknown = build(&cases, ResearchTrack::Detector, 1).unwrap();
    assert_eq!(unknown.training_samples(), 0);
    assert_eq!(
        unknown.training_state(),
        ComparisonB0TrainingState::NoTrainingData
    );
}

#[test]
fn comparison_b0_tiny_continuous_values_do_not_require_unrelated_square_statistics() {
    let raw = "0.0000000000000000000000000001";
    let mut cases = continuous(&[raw, raw]);
    let q = query(&mut cases);
    let model = build(&cases, ResearchTrack::Detector, 2).unwrap();
    let actual = predict(&model, &q).unwrap();
    assert_eq!(actual.historical.value.as_deref(), Some("0")); // Q12 mean; raw pool remains exact.
    assert_eq!(actual.random.value.as_deref(), Some(raw));
    assert!(model.training_pool().iter().all(|r| r.value == raw));
    assert_eq!(
        crate::domain::comparison_statistics::tests::run(&cases, ResearchBaseline::B0)
            .unwrap_err()
            .code,
        "numerical_failure"
    );
}

#[test]
fn comparison_b0_history_failure_does_not_hide_or_remove_a_valid_random_control() {
    let largest = Decimal::MAX.to_string();
    let mut cases = continuous(&[&largest, &largest]);
    let q = query(&mut cases);
    let model = build(&cases, ResearchTrack::Detector, 2).unwrap();
    assert_eq!(
        model.historical().status,
        ComparisonB0ControlStatus::NumericalFailure
    );
    assert_eq!(
        model.historical().error.as_ref().unwrap().code,
        "numerical_failure"
    );
    assert!(model.historical().value.is_none());
    let actual = predict(&model, &q).unwrap();
    assert_eq!(actual.historical, model.historical().clone());
    assert_eq!(actual.random.status, ComparisonB0ControlStatus::Available);
    assert_eq!(actual.random.value.as_deref(), Some(largest.as_str()));
}

#[test]
fn comparison_b0_mean_division_uses_ties_even_without_rewriting_training_labels() {
    for (right, expected) in [
        ("0.000000000001", "0"),
        ("0.000000000003", "0.000000000002"),
        ("-0.000000000003", "-0.000000000002"),
    ] {
        let cases = continuous(&["0", right]);
        let model = build(&cases, ResearchTrack::Detector, 2).unwrap();
        assert_eq!(model.historical().value.as_deref(), Some(expected));
        assert_eq!(model.training_pool()[1].value, right);
    }
}

#[test]
fn comparison_b0_future_features_labels_and_query_label_do_not_change_scores() {
    let mut cases = continuous(&["1", "3", "100", "200", "300"]);
    for (c, s) in cases[2..].iter_mut().zip([
        ResearchStage::Tune,
        ResearchStage::Calibration,
        ResearchStage::Test,
    ]) {
        stage(c, s);
    }
    let before = build(&cases, ResearchTrack::Detector, 2).unwrap();
    let a = predict(&before, &cases[4]).unwrap();
    for c in &mut cases[2..] {
        label(c, &Decimal::MAX.to_string());
        value(c, 0, &Decimal::MAX.to_string());
    }
    let after = build(&cases, ResearchTrack::Detector, 3).unwrap();
    let b = predict(&after, &cases[4]).unwrap();
    assert_eq!(before.parameter_hash(), after.parameter_hash());
    assert_ne!(before.content_hash(), after.content_hash());
    assert_eq!(a.historical, b.historical);
    assert_eq!(a.random, b.random);
    assert_eq!(a.draw, b.draw);
    let mut unknown = cases[4].clone();
    let id = unknown.isolation.interval.sample_id.clone();
    unknown.unknown();
    unknown.isolation.interval.sample_id = id;
    let c = predict(&after, &unknown).unwrap();
    assert_eq!(c.historical, b.historical);
    assert_eq!(c.random, b.random);
    assert!(!c.label_use_eligible);
    assert_ne!(c.selection_hash, b.selection_hash);
}

#[test]
fn comparison_b0_unknown_train_prediction_remains_in_sample_but_not_in_training_pool() {
    let mut cases = continuous(&["1", "3", "999"]);
    cases[2].unknown();
    identify(&mut cases[2], 99);
    let model = build(&cases, ResearchTrack::Detector, 2).unwrap();
    let actual = predict(&model, &cases[2]).unwrap();
    assert_eq!(model.training_samples(), 2);
    assert_eq!(actual.historical.value.as_deref(), Some("2"));
    assert!(actual.in_sample);
    assert!(!actual.label_use_eligible);
    assert!(actual.random.value.is_some());
    assert!(
        model
            .training_pool()
            .iter()
            .all(|r| r.sample_id != cases[2].isolation.interval.sample_id)
    );
}

#[test]
fn comparison_b0_preserves_common_detector_and_scope_exclusions() {
    let mut cases = continuous(&["1", "3"]);
    cases[1].missing("price_momentum_5");
    let common = build(&cases, ResearchTrack::Common, 2).unwrap();
    let detector = build(&cases, ResearchTrack::Detector, 2).unwrap();
    assert_eq!(common.historical().value.as_deref(), Some("1"));
    assert_eq!(detector.historical().value.as_deref(), Some("2"));
    let blocked = predict(&common, &cases[1]).unwrap();
    assert_eq!(
        blocked.historical.status,
        ComparisonB0ControlStatus::InputExcluded
    );
    assert_eq!(
        blocked.random.status,
        ComparisonB0ControlStatus::InputExcluded
    );
    assert!(blocked.historical.value.is_none() && blocked.random.value.is_none());
    assert!(
        blocked
            .input_exclusions
            .contains(&ComparisonCohortExclusion::CommonIntersectionMissing)
    );
    assert!(
        predict(&detector, &cases[1])
            .unwrap()
            .random
            .value
            .is_some()
    );
    let mut outside = cases[0].clone();
    outside.isolate(false);
    let blocked = predict(&detector, &outside).unwrap();
    assert!(blocked.historical.value.is_none() && blocked.random.value.is_none());
    assert!(
        blocked
            .input_exclusions
            .contains(&ComparisonCohortExclusion::OutsidePopulation)
    );
}

#[test]
fn comparison_b0_embargo_unknown_and_population_exclusions_do_not_enter_pool() {
    let mut cases = continuous(&["1", "3", "100", "200"]);
    cases[2].policy.embargo_sessions = 1;
    cases[2].parts.train.start = cases[2].context.trigger_at;
    cases[2].isolate(true);
    identify(&mut cases[2], 2);
    cases[3].isolate(false);
    identify(&mut cases[3], 3);
    let model = build(&cases, ResearchTrack::Detector, 2).unwrap();
    assert_eq!(model.training_samples(), 2);
    assert_eq!(model.historical().value.as_deref(), Some("2"));
    let actual = predict(&model, &cases[2]).unwrap();
    assert!(actual.in_sample && !actual.label_use_eligible && actual.random.value.is_some());
}

#[test]
fn comparison_b0_unsupported_other_baselines_do_not_destroy_common_training() {
    let mut c = case(&[ResearchFeatureFamily::HistoricalConcept]);
    label(&mut c, "7");
    let keys: Vec<_> = c
        .schema
        .definitions()
        .iter()
        .filter(|f| f.family == ResearchFeatureFamily::HistoricalConcept)
        .map(|f| f.key.clone())
        .collect();
    for key in keys {
        c.missing(&key);
    }
    let model = build(std::slice::from_ref(&c), ResearchTrack::Common, 1).unwrap();
    assert_eq!(model.training_samples(), 1);
    assert_eq!(model.historical().value.as_deref(), Some("7"));
    assert!(!model.common_models.contains(&ResearchBaseline::B3));
    assert!(predict(&model, &c).unwrap().random.value.is_some());
}

#[test]
fn comparison_b0_failed_batches_leave_complete_prefix_pool_and_audit_unchanged() {
    let cases = continuous(&["1", "3", "8"]);
    let rules = ComparisonRules::baseline();
    let new = || {
        ComparisonB0Builder::new(
            &cases[0].capabilities,
            &cases[0].label.as_ref().unwrap().target,
            ResearchTrack::Detector,
            3,
            &rules,
        )
        .unwrap()
    };
    let mut incomplete = new();
    incomplete
        .accept(&batch(&cases[..1], 0), &cases[0].sources)
        .unwrap();
    assert!(incomplete.finish().is_err());
    for variant in 0..5 {
        let mut builder = new();
        builder
            .accept(&batch(&cases[..1], 0), &cases[0].sources)
            .unwrap();
        let mut bad = cases[1..].to_vec();
        match variant {
            0 => bad[1].isolation.interval.sample_id = bad[0].isolation.interval.sample_id.clone(),
            1 => {
                bad[1].isolation.interval.sample_id = cases[0].isolation.interval.sample_id.clone()
            }
            2 => label(&mut bad[1], "NaN"),
            3 => bad[1].label.as_mut().unwrap().content_hash = "f".repeat(64),
            _ => {
                bad[1].label.as_mut().unwrap().target.horizon = 3;
            }
        }
        assert!(builder.accept(&batch(&bad, 1), &cases[0].sources).is_err());
        assert!(
            builder
                .accept(&batch(&cases[1..], 2), &cases[0].sources)
                .is_err()
        );
        builder
            .accept(&batch(&cases[1..], 1), &cases[0].sources)
            .unwrap();
        assert_eq!(
            builder.finish().unwrap(),
            build(&cases, ResearchTrack::Detector, 3).unwrap()
        );
    }
}

#[test]
fn comparison_b0_cross_batch_and_training_order_keep_pool_scores_and_parameter_identity() {
    let template = case(&[]);
    let cases: Vec<_> = (0..257)
        .map(|i| {
            let mut c = template.clone();
            identify(&mut c, i);
            label(&mut c, &i.to_string());
            c
        })
        .collect();
    let a = build(&cases, ResearchTrack::Detector, 256).unwrap();
    assert_eq!(a.training_samples(), 257);
    assert_eq!(a.historical().value.as_deref(), Some("128"));
    let b = build(&cases, ResearchTrack::Detector, 17).unwrap();
    assert_eq!(a, b);
    let mut reordered = cases.clone();
    reordered.reverse();
    let c = build(&reordered, ResearchTrack::Detector, 128).unwrap();
    assert_eq!(a.training_pool(), c.training_pool());
    assert_eq!(a.parameter_hash(), c.parameter_hash());
    assert_ne!(a.content_hash(), c.content_hash());
    let pa = predict(&a, &cases[0]).unwrap();
    let pc = predict(&c, &cases[0]).unwrap();
    assert_eq!(pa.historical, pc.historical);
    assert_eq!(pa.random, pc.random);
    assert_eq!(pa.draw, pc.draw);
    assert_eq!(
        build(&cases, ResearchTrack::Detector, 257)
            .unwrap_err()
            .code,
        "capacity_exceeded"
    );
}

#[test]
fn comparison_b0_seed_target_capacity_and_source_context_cannot_be_overridden() {
    let cases = continuous(&["1", "3"]);
    let c = &cases[0];
    let rules = ComparisonRules::baseline();
    let model = build(&cases, ResearchTrack::Detector, 2).unwrap();
    assert_eq!(model.random_seed(), c.capabilities.random_seed);
    assert!(
        ComparisonB0Builder::new(
            &c.capabilities,
            &c.label.as_ref().unwrap().target,
            ResearchTrack::Detector,
            65537,
            &rules
        )
        .is_err()
    );
    let mut seed_changed = c.capabilities.clone();
    seed_changed.random_seed = "ffffffffffffffff".into();
    assert!(
        ComparisonB0Builder::new(
            &seed_changed,
            &c.label.as_ref().unwrap().target,
            ResearchTrack::Detector,
            2,
            &rules
        )
        .is_err()
    ); // Invalid original root.
    let mut target = c.label.as_ref().unwrap().target.clone();
    target.response = ResearchResponse::Binary {
        comparison: ResearchComparison::Ge,
        threshold: "0.5".into(),
    };
    assert!(
        ComparisonB0Builder::new(&c.capabilities, &target, ResearchTrack::Detector, 2, &rules)
            .is_err()
    );
    let wrong = case(&[ResearchFeatureFamily::States]);
    assert!(predict(&model, &wrong).is_err());
    let mut source = c.clone();
    let key = source.cells[0].sources[0].clone();
    source.sources.get_mut(&key).unwrap().source_as_of += chrono::Duration::days(1);
    assert!(predict(&model, &source).is_err());
}

#[test]
fn comparison_b0_new_registered_seed_changes_random_only_not_historical_value() {
    let mut cases = binary(&[("0", false), ("1", true)], "0.5", ResearchComparison::Ge);
    let q = query(&mut cases);
    let before = build(&cases, ResearchTrack::Detector, 2).unwrap();
    let a = predict(&before, &q).unwrap();
    for c in &mut cases {
        c.capabilities = derive_capabilities(
            c.capabilities.sources.clone(),
            &c.capabilities.response,
            "ffffffffffffffff",
            &ResearchRules::baseline(),
        )
        .unwrap();
        c.schema = comparison_model_schema(&c.capabilities, &ComparisonRules::baseline()).unwrap();
    }
    let after = build(&cases, ResearchTrack::Detector, 2).unwrap();
    let b = predict(&after, &cases[2]).unwrap();
    assert_eq!(a.historical, b.historical);
    assert_ne!(a.random, b.random);
    assert_ne!(a.draw, b.draw);
    assert_eq!(after.random_seed(), "ffffffffffffffff");
    assert_ne!(before.parameter_hash(), after.parameter_hash());
}

#[test]
fn comparison_b0_source_audit_root_changes_do_not_pollute_control_parameter_identity() {
    let mut cases = continuous(&["1", "3"]);
    let before = build(&cases, ResearchTrack::Detector, 2).unwrap();
    for c in &mut cases {
        c.capabilities.sources[0].source_day_hash =
            content_hash(&"synthetic-new-audit-root").unwrap();
        c.capabilities = derive_capabilities(
            c.capabilities.sources.clone(),
            &c.capabilities.response,
            &c.capabilities.random_seed,
            &ResearchRules::baseline(),
        )
        .unwrap();
        c.schema = comparison_model_schema(&c.capabilities, &ComparisonRules::baseline()).unwrap();
    }
    let after = build(&cases, ResearchTrack::Detector, 2).unwrap();
    assert_eq!(before.parameter_hash(), after.parameter_hash());
    assert_ne!(before.content_hash(), after.content_hash());
    assert_eq!(
        serde_json::to_vec(&after).unwrap(),
        serde_json::to_vec(&build(&cases, ResearchTrack::Detector, 1).unwrap()).unwrap()
    );
}

#[test]
fn comparison_b0_full_row_byte_budget_counts_ordinal_before_accepting_prefix() {
    let mut c = continuous(&["1"]).remove(0);
    let rules = ComparisonRules::baseline();
    c.label.as_mut().unwrap().reasons = vec![String::new()];
    c.label.as_mut().unwrap().content_hash = c.label.as_ref().unwrap().fingerprint().unwrap();
    c.isolate(true);
    let base = serde_json::to_vec(&(&c.context, &c.cells, &c.isolation, c.label.as_ref()))
        .unwrap()
        .len();
    c.label.as_mut().unwrap().reasons[0] = "x".repeat(rules.maximum_sample_bytes - base);
    c.label.as_mut().unwrap().content_hash = c.label.as_ref().unwrap().fingerprint().unwrap();
    c.isolate(true);
    assert_eq!(
        serde_json::to_vec(&(&c.context, &c.cells, &c.isolation, c.label.as_ref()))
            .unwrap()
            .len(),
        rules.maximum_sample_bytes
    );
    assert_eq!(
        serde_json::to_vec(&(0, &c.context, &c.cells, &c.isolation, c.label.as_ref()))
            .unwrap()
            .len(),
        rules.maximum_sample_bytes + 2
    );
    let target = c.label.as_ref().unwrap().target.clone();
    let mut builder =
        ComparisonB0Builder::new(&c.capabilities, &target, ResearchTrack::Detector, 1, &rules)
            .unwrap();
    assert_eq!(
        builder
            .accept(&batch(std::slice::from_ref(&c), 0), &c.sources)
            .unwrap_err()
            .code,
        "capacity_exceeded"
    );
    c.label.as_mut().unwrap().reasons[0].pop();
    c.label.as_mut().unwrap().reasons[0].pop();
    c.label.as_mut().unwrap().content_hash = c.label.as_ref().unwrap().fingerprint().unwrap();
    c.isolate(true);
    assert_eq!(
        serde_json::to_vec(&(0, &c.context, &c.cells, &c.isolation, c.label.as_ref()))
            .unwrap()
            .len(),
        rules.maximum_sample_bytes
    );
    builder
        .accept(&batch(std::slice::from_ref(&c), 0), &c.sources)
        .unwrap();
    assert_eq!(builder.finish().unwrap().training_samples(), 1);
}

#[test]
fn comparison_b0_original_normalized_threshold_and_raw_label_audit_remain_distinct() {
    let a = binary(&[("0", false), ("1", true)], "0.5", ResearchComparison::Ge);
    let b = binary(
        &[("0", false), ("1", true)],
        "0.5000",
        ResearchComparison::Ge,
    );
    let ma = build(&a, ResearchTrack::Detector, 1).unwrap();
    let mb = build(&b, ResearchTrack::Detector, 2).unwrap();
    assert_eq!(ma.historical(), mb.historical());
    assert_eq!(ma.parameter_hash(), mb.parameter_hash());
    assert_ne!(ma.content_hash(), mb.content_hash());
    assert_eq!(
        mb.target.response,
        b[0].label.as_ref().unwrap().target.response
    );
}

#[test]
fn comparison_b0_uniform_score_does_not_change_with_training_class_distribution() {
    let mut balanced = binary(&[("0", false), ("1", true)], "0.5", ResearchComparison::Ge);
    let qa = query(&mut balanced);
    let mut positive = binary(&[("1", true), ("1", true)], "0.5", ResearchComparison::Ge);
    let qb = query(&mut positive);
    let a = build(&balanced, ResearchTrack::Detector, 2).unwrap();
    let b = build(&positive, ResearchTrack::Detector, 2).unwrap();
    let pa = predict(&a, &qa).unwrap();
    let pb = predict(&b, &qb).unwrap();
    assert_ne!(pa.historical.value, pb.historical.value);
    assert_ne!(a.training_state(), b.training_state());
    assert_eq!(pa.random, pb.random);
    assert_eq!(pa.draw, pb.draw);
    assert_ne!(a.parameter_hash(), b.parameter_hash());
}
