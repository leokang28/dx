//! Synthetic numeric inputs; reuse actual label/isolation contracts, not manual eligibility flags.
use super::*;
use crate::domain::{
    comparison_cohorts::tests::{Case, case, parts},
    comparison_features::ComparisonFeatureValue,
    research_capabilities::ResearchFeatureFamily,
    research_labels::ResearchLabelValue,
};

pub(crate) fn identify(c: &mut Case, id: usize) {
    c.isolation.interval.sample_id = content_hash(&("synthetic-scaling", id)).unwrap();
}
pub(crate) fn value(c: &mut Case, column: usize, raw: &str) {
    c.cells[column].value = ComparisonFeatureValue::Observed { value: raw.into() };
}
pub(crate) fn row(c: &Case) -> ComparisonCohortInput<'_> {
    ComparisonCohortInput {
        context: &c.context,
        cells: &c.cells,
        isolation: &c.isolation,
        label: c.label.as_ref(),
    }
}
fn batch(cases: &[Case], offset: usize) -> Vec<ComparisonScalingInput<'_>> {
    cases
        .iter()
        .enumerate()
        .map(|(i, c)| ComparisonScalingInput {
            ordinal: offset + i,
            row: row(c),
        })
        .collect()
}
pub(crate) fn inputs(values: &[&str]) -> Vec<Case> {
    let template = case(&[]);
    values
        .iter()
        .enumerate()
        .map(|(id, raw)| {
            let mut c = template.clone();
            identify(&mut c, id);
            value(&mut c, 0, raw);
            c
        })
        .collect()
}
pub(crate) fn fit(
    cases: &[Case],
    model: ResearchBaseline,
    track: ResearchTrack,
    chunk: usize,
) -> Result<ComparisonScaler> {
    let template = case(&[]);
    let source = cases.first().unwrap_or(&template);
    let rules = ComparisonRules::baseline();
    let mut builder =
        ComparisonScalingBuilder::new(&source.schema, track, model, cases.len(), &rules)?;
    for (i, rows) in cases.chunks(chunk).enumerate() {
        builder.accept(&batch(rows, i * chunk), &source.sources)?;
    }
    builder.finish()
}
fn transformed(scaler: &ComparisonScaler, c: &Case) -> Result<ComparisonScaledRow> {
    scaler.transform(&c.schema, row(c), &c.sources, &ComparisonRules::baseline())
}

#[test]
fn comparison_scaling_uses_registered_midrange_not_sample_mean_or_future_distribution() {
    let mut cases = inputs(&["-2", "6", "6", "100", "200", "300"]);
    for (i, stage) in ResearchStage::ALL.into_iter().skip(1).enumerate() {
        let c = &mut cases[i + 3];
        c.parts = parts(stage);
        c.isolate(true);
        identify(c, i + 3);
    }
    let scaler = fit(&cases, ResearchBaseline::B1, ResearchTrack::Common, 2).unwrap();
    assert_eq!(scaler.training_samples(), 3);
    let bounds = scaler.columns()[0].bounds.as_ref().unwrap();
    assert_eq!(
        (
            &*bounds.minimum,
            &*bounds.maximum,
            &*bounds.center,
            &*bounds.range
        ),
        ("-2", "6", "2", "8")
    );
    assert_eq!(
        transformed(&scaler, &cases[0]).unwrap().values.unwrap()[0],
        "-0.5"
    );
    assert_eq!(
        transformed(&scaler, &cases[1]).unwrap().values.unwrap()[0],
        "0.5"
    );
    let future = transformed(&scaler, &cases[3]).unwrap();
    assert_eq!(future.values.unwrap()[0], "12.25");
    assert_eq!(future.out_of_range, ["price_momentum_5"]);
    assert!(!future.in_sample);
    for c in &mut cases[3..] {
        value(c, 0, "-1000000");
        let label = c.label.as_mut().unwrap();
        label.value = Some(ResearchLabelValue::Continuous {
            value: "999999999.1234567890123456789".into(),
        });
        label.content_hash = label.fingerprint().unwrap();
        let id = c.isolation.interval.sample_id.clone();
        c.isolate(true);
        c.isolation.interval.sample_id = id;
    }
    assert_eq!(
        fit(&cases, ResearchBaseline::B1, ResearchTrack::Common, 1).unwrap(),
        scaler
    );
}

#[test]
fn comparison_scaling_training_label_values_do_not_enter_parameters_or_training_feature_root() {
    let mut cases = inputs(&["1", "5"]);
    let before = fit(&cases, ResearchBaseline::B1, ResearchTrack::Detector, 2).unwrap();
    for (i, c) in cases.iter_mut().enumerate() {
        let label = c.label.as_mut().unwrap();
        label.value = Some(ResearchLabelValue::Continuous {
            value: "-200.00000000000001".into(),
        });
        label.content_hash = label.fingerprint().unwrap();
        c.isolate(true);
        identify(c, i);
    }
    assert_eq!(
        fit(&cases, ResearchBaseline::B1, ResearchTrack::Detector, 1).unwrap(),
        before
    );
    identify(&mut cases[1], 100);
    assert_ne!(
        fit(&cases, ResearchBaseline::B1, ResearchTrack::Detector, 1)
            .unwrap()
            .content_hash(),
        before.content_hash()
    );
}

#[test]
fn comparison_scaling_constant_columns_keep_exact_center_and_flag_future_changes() {
    let raw = "1.1234567890123456789012345678";
    let cases = inputs(&[raw, raw]);
    let scaler = fit(&cases, ResearchBaseline::B1, ResearchTrack::Detector, 1).unwrap();
    let b = scaler.columns()[0].bounds.as_ref().unwrap();
    assert_eq!(
        (&*b.minimum, &*b.maximum, &*b.center, &*b.range, b.constant),
        (raw, raw, raw, "0", true)
    );
    let same = transformed(&scaler, &cases[0]).unwrap();
    assert_eq!(same.values.unwrap(), ["0", "0", "0", "0"]);
    assert!(same.out_of_range.is_empty());
    let mut future = cases[0].clone();
    value(&mut future, 0, "-99999");
    let actual = transformed(&scaler, &future).unwrap();
    assert_eq!(actual.values.unwrap()[0], "0");
    assert_eq!(actual.out_of_range, ["price_momentum_5"]);
}

#[test]
fn comparison_scaling_tiny_nonzero_range_is_never_rounded_to_constant() {
    let cases = inputs(&[
        "0.0000000000000000000000000001",
        "0.0000000000000000000000000002",
    ]);
    let scaler = fit(&cases, ResearchBaseline::B1, ResearchTrack::Detector, 2).unwrap();
    let b = scaler.columns()[0].bounds.as_ref().unwrap();
    assert!(!b.constant);
    assert_eq!(b.center, "0.0000000000000000000000000001");
    assert_eq!(b.range, "0.0000000000000000000000000001");
    assert_eq!(
        transformed(&scaler, &cases[0]).unwrap().values.unwrap()[0],
        "0"
    );
    assert_eq!(
        transformed(&scaler, &cases[1]).unwrap().values.unwrap()[0],
        "1"
    );
}

#[test]
fn comparison_scaling_half_width_and_signed_transform_use_ties_to_even() {
    for (maximum, center) in [
        ("0.000000000001", "0"),
        ("0.000000000003", "0.000000000002"),
        ("0.000000000005", "0.000000000002"),
    ] {
        let cases = inputs(&["0", maximum]);
        let scaler = fit(&cases, ResearchBaseline::B1, ResearchTrack::Detector, 2).unwrap();
        assert_eq!(scaler.columns()[0].bounds.as_ref().unwrap().center, center);
    }
    let cases = inputs(&["-1", "1"]);
    let scaler = fit(&cases, ResearchBaseline::B1, ResearchTrack::Detector, 2).unwrap();
    for (raw, expected) in [
        ("0.000000000001", "0"),
        ("0.000000000003", "0.000000000002"),
        ("-0.000000000003", "-0.000000000002"),
        ("0.0000000000010000000000000001", "0.000000000001"),
    ] {
        let mut c = cases[0].clone();
        value(&mut c, 0, raw);
        assert_eq!(
            transformed(&scaler, &c).unwrap().values.unwrap()[0],
            expected
        );
    }
}

#[test]
fn comparison_scaling_unknown_excluded_or_missing_training_rows_do_not_enter_extrema() {
    let mut cases = inputs(&["1", "5", "100", "200", "300", "400"]);
    cases[2].unknown();
    identify(&mut cases[2], 2);
    cases[3].isolate(false);
    identify(&mut cases[3], 3);
    cases[4].missing("price_momentum_20");
    cases[5].policy.embargo_sessions = 1;
    cases[5].parts.train.start = cases[5].context.trigger_at;
    cases[5].isolate(true);
    identify(&mut cases[5], 5);
    assert!(!cases[5].isolation.partition_eligible);
    let scaler = fit(&cases, ResearchBaseline::B1, ResearchTrack::Detector, 3).unwrap();
    assert_eq!(scaler.training_samples(), 2);
    assert_eq!(scaler.columns()[0].bounds.as_ref().unwrap().maximum, "5");
    for c in [&cases[2], &cases[5]] {
        let actual = transformed(&scaler, c).unwrap();
        assert!(actual.values.is_some() && actual.in_sample && !actual.label_use_eligible);
    }
    for c in [&cases[3], &cases[4]] {
        let actual = transformed(&scaler, c).unwrap();
        assert!(actual.values.is_none() && !actual.input_exclusions.is_empty());
    }
}

#[test]
fn comparison_scaling_common_and_detector_use_original_fixed_cohorts() {
    let mut cases = inputs(&["1", "5"]);
    cases[1].missing("concept_distinct_count");
    let common = fit(&cases, ResearchBaseline::B1, ResearchTrack::Common, 2).unwrap();
    let detector = fit(&cases, ResearchBaseline::B1, ResearchTrack::Detector, 2).unwrap();
    assert_eq!(common.training_samples(), 1);
    assert_eq!(detector.training_samples(), 2);
    assert!(common.columns()[0].bounds.as_ref().unwrap().constant);
    assert!(!detector.columns()[0].bounds.as_ref().unwrap().constant);
    assert!(transformed(&common, &cases[1]).unwrap().values.is_none());
    assert!(transformed(&detector, &cases[1]).unwrap().values.is_some());
}

#[test]
fn comparison_scaling_preserves_empty_unsupported_and_zero_column_states() {
    let c = case(&[]);
    let empty = fit(&[], ResearchBaseline::B1, ResearchTrack::Common, 1).unwrap();
    assert_eq!(empty.status(), ComparisonScaleStatus::NoTrainingData);
    assert_eq!(empty.columns().len(), 4);
    assert!(empty.columns().iter().all(|c| c.bounds.is_none()));
    assert!(transformed(&empty, &c).unwrap().values.is_none());
    let missing = case(&[ResearchFeatureFamily::HistoricalConcept]);
    let unsupported = fit(
        std::slice::from_ref(&missing),
        ResearchBaseline::B3,
        ResearchTrack::Detector,
        1,
    )
    .unwrap();
    assert_eq!(unsupported.status(), ComparisonScaleStatus::Unsupported);
    assert_eq!(unsupported.training_samples(), 0);
    assert_eq!(unsupported.columns().len(), 11);
    assert!(
        transformed(&unsupported, &missing)
            .unwrap()
            .values
            .is_none()
    );
    let b0 = fit(
        std::slice::from_ref(&c),
        ResearchBaseline::B0,
        ResearchTrack::Common,
        1,
    )
    .unwrap();
    assert_eq!(b0.status(), ComparisonScaleStatus::Ready);
    assert_eq!(b0.training_samples(), 1);
    assert!(b0.columns().is_empty());
    assert_eq!(transformed(&b0, &c).unwrap().values, Some(vec![]));
}

#[test]
fn comparison_scaling_crosses_256_rows_without_batch_dependent_parameters() {
    let template = case(&[]);
    let cases: Vec<_> = (0..257)
        .map(|i| {
            let mut c = template.clone();
            identify(&mut c, i);
            value(&mut c, 0, &i.to_string());
            c
        })
        .collect();
    let by_full = fit(&cases, ResearchBaseline::B1, ResearchTrack::Common, 256).unwrap();
    assert_eq!(by_full.training_samples(), 257);
    assert_eq!(by_full.columns()[0].bounds.as_ref().unwrap().center, "128");
    assert_eq!(
        by_full,
        fit(&cases, ResearchBaseline::B1, ResearchTrack::Common, 17).unwrap()
    );
    assert_eq!(
        by_full,
        fit(&cases, ResearchBaseline::B1, ResearchTrack::Common, 128).unwrap()
    );
    assert_eq!(
        fit(&cases, ResearchBaseline::B1, ResearchTrack::Common, 257)
            .unwrap_err()
            .code,
        "capacity_exceeded"
    );
}

#[test]
fn comparison_scaling_rejects_failed_batch_atomically_and_requires_complete_prefix() {
    let cases = inputs(&["1", "2", "3"]);
    let rules = ComparisonRules::baseline();
    let make = || {
        ComparisonScalingBuilder::new(
            &cases[0].schema,
            ResearchTrack::Detector,
            ResearchBaseline::B1,
            3,
            &rules,
        )
        .unwrap()
    };
    let mut incomplete = make();
    incomplete
        .accept(&batch(&cases[..2], 0), &cases[0].sources)
        .unwrap();
    assert_eq!(
        incomplete.finish().unwrap_err().field,
        "comparison_scaling_incomplete"
    );
    for variant in 0..4 {
        let mut builder = make();
        builder
            .accept(&batch(&cases[..1], 0), &cases[0].sources)
            .unwrap();
        let mut bad = cases[1..].to_vec();
        match variant {
            0 => bad[1].isolation.interval.sample_id = bad[0].isolation.interval.sample_id.clone(),
            1 => {
                bad[1].isolation.interval.sample_id = cases[0].isolation.interval.sample_id.clone()
            }
            2 => value(&mut bad[1], 0, "NaN"),
            _ => {
                bad[1].cells.swap(0, 1);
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
            fit(&cases, ResearchBaseline::B1, ResearchTrack::Detector, 3).unwrap()
        );
    }
    assert!(
        ComparisonScalingBuilder::new(
            &cases[0].schema,
            ResearchTrack::Detector,
            ResearchBaseline::B1,
            65537,
            &rules
        )
        .is_err()
    );
}

#[test]
fn comparison_scaling_arithmetic_overflow_never_becomes_a_default_scale_or_zero() {
    let largest = Decimal::MAX.to_string();
    let negative = (-Decimal::MAX).to_string();
    let cases = inputs(&[&negative, &largest]);
    assert_eq!(
        fit(&cases, ResearchBaseline::B1, ResearchTrack::Detector, 2)
            .unwrap_err()
            .code,
        "numerical_failure"
    );
    let constant = inputs(&[&largest, &largest]);
    let scaler = fit(&constant, ResearchBaseline::B1, ResearchTrack::Detector, 2).unwrap();
    assert_eq!(scaler.columns()[0].bounds.as_ref().unwrap().center, largest);
    let tiny = inputs(&["0", "0.0000000000000000000000000001"]);
    let scaler = fit(&tiny, ResearchBaseline::B1, ResearchTrack::Detector, 2).unwrap();
    let mut future = tiny[0].clone();
    value(&mut future, 0, &largest);
    assert_eq!(
        transformed(&scaler, &future).unwrap_err().code,
        "numerical_failure"
    );
}

#[test]
fn comparison_scaling_transform_rejects_wrong_schema_and_original_source_corruption() {
    let cases = inputs(&["1", "5"]);
    let scaler = fit(&cases, ResearchBaseline::B1, ResearchTrack::Detector, 2).unwrap();
    let wrong = case(&[ResearchFeatureFamily::States]);
    assert_eq!(
        transformed(&scaler, &wrong).unwrap_err().field,
        "comparison_scaler_schema"
    );
    let mut changed = cases[0].clone();
    let key = changed.cells[0].sources[0].clone();
    changed.sources.get_mut(&key).unwrap().source_as_of += chrono::Duration::days(1);
    assert!(transformed(&scaler, &changed).is_err());
}

#[test]
fn comparison_scaling_original_audit_roots_do_not_pollute_training_parameter_identity() {
    let cases = inputs(&["1", "5"]);
    let before = fit(&cases, ResearchBaseline::B1, ResearchTrack::Common, 2).unwrap();
    let mut after = cases.clone();
    let mut original = cases[0].capabilities.clone();
    original.sources[0].source_day_hash = content_hash(&"synthetic-changed-source-audit").unwrap();
    let original = crate::domain::research_capabilities::derive_capabilities(
        original.sources,
        &original.response,
        &original.random_seed,
        &crate::domain::research_rules::ResearchRules::baseline(),
    )
    .unwrap();
    let schema = crate::domain::comparison_models::comparison_model_schema(
        &original,
        &ComparisonRules::baseline(),
    )
    .unwrap();
    for c in &mut after {
        c.schema = schema.clone();
    }
    let actual = fit(&after, ResearchBaseline::B1, ResearchTrack::Common, 2).unwrap();
    assert_eq!(actual.columns(), before.columns());
    assert_eq!(actual.parameter_hash(), before.parameter_hash());
    assert_ne!(actual.content_hash(), before.content_hash());
    // Audits remain bound to the original full schema; a pure parameter root is not source proof.
    assert!(transformed(&before, &after[0]).is_err());
    value(&mut after[1], 0, "7");
    assert_ne!(
        fit(&after, ResearchBaseline::B1, ResearchTrack::Common, 2)
            .unwrap()
            .parameter_hash(),
        before.parameter_hash()
    );
}
