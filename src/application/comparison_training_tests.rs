//! Synthetic multi-model numeric preparation; physical page authority is tested in PostgreSQL.
use super::*;
use crate::domain::{
    comparison_cohorts::tests::{Case, case, parts},
    comparison_scaling::{
        ComparisonScaleStatus,
        tests::{identify, inputs, row, value},
    },
    research_capabilities::ResearchFeatureFamily,
    research_partitions::ResearchStage,
};

fn prepare(
    cases: &[Case],
    track: ResearchTrack,
    chunk: usize,
) -> Result<BTreeMap<ResearchBaseline, ComparisonTrainingScale>> {
    let template = case(&[]);
    let first = cases.first().unwrap_or(&template);
    let rules = ComparisonRules::baseline();
    let mut set = ScaleSet::new(&first.schema, track, cases.len(), &rules)?;
    for (index, page) in cases.chunks(chunk).enumerate() {
        assert!(set.workspace(page.len())? < rules.maximum_frozen_bytes);
        let rows: Vec<_> = page
            .iter()
            .enumerate()
            .map(|(i, c)| ComparisonScalingInput {
                ordinal: index * chunk + i,
                row: row(c),
            })
            .collect();
        for b in set.builders.values_mut() {
            b.accept(&rows, &first.sources)?;
        }
    }
    set.finish()
}
fn scale(
    scales: &BTreeMap<ResearchBaseline, ComparisonTrainingScale>,
    baseline: ResearchBaseline,
) -> &ComparisonScaler {
    match &scales[&baseline] {
        ComparisonTrainingScale::Calculated { scaler } => scaler,
        _ => panic!("expected calculated scale"),
    }
}

#[test]
fn comparison_training_complete_train_crosses_original_pages_and_excludes_future_extrema() {
    let raw: Vec<_> = (0..257)
        .map(|i| {
            if i < 128 {
                "-2"
            } else if i < 256 {
                "6"
            } else {
                "1000000"
            }
        })
        .collect();
    let mut cases = inputs(&raw);
    cases[256].parts = parts(ResearchStage::Tune);
    cases[256].isolate(true);
    identify(&mut cases[256], 256);
    let result = prepare(&cases, ResearchTrack::Detector, 128).unwrap();
    assert_eq!(
        result.keys().copied().collect::<Vec<_>>(),
        ResearchBaseline::ALL[1..]
    );
    for baseline in ResearchBaseline::ALL[1..].iter().copied() {
        assert_eq!(scale(&result, baseline).training_samples(), 256);
    }
    let bounds = scale(&result, ResearchBaseline::B1).columns()[0]
        .bounds
        .as_ref()
        .unwrap();
    assert_eq!(
        (
            &*bounds.minimum,
            &*bounds.maximum,
            &*bounds.center,
            &*bounds.range
        ),
        ("-2", "6", "2", "8")
    );
    value(&mut cases[256], 0, "-9999999999");
    assert_eq!(
        serde_json::to_vec(&result).unwrap(),
        serde_json::to_vec(&prepare(&cases, ResearchTrack::Detector, 17).unwrap()).unwrap()
    );
}

#[test]
fn comparison_training_models_keep_common_and_detector_training_denominators() {
    let mut cases = inputs(&["1", "3", "5"]);
    let index = *cases[0]
        .schema
        .model(ResearchBaseline::B6)
        .columns()
        .last()
        .unwrap();
    let key = cases[0].cells[index].key.clone();
    cases[0].missing(&key);
    let detector = prepare(&cases, ResearchTrack::Detector, 2).unwrap();
    assert_eq!(scale(&detector, ResearchBaseline::B1).training_samples(), 3);
    assert_eq!(scale(&detector, ResearchBaseline::B6).training_samples(), 2);
    let common = prepare(&cases, ResearchTrack::Common, 2).unwrap();
    assert_eq!(scale(&common, ResearchBaseline::B1).training_samples(), 2);
    assert_eq!(scale(&common, ResearchBaseline::B6).training_samples(), 2);
}

#[test]
fn comparison_training_numeric_failure_is_independent_of_other_models_and_b0() {
    let mut cases = inputs(&["1", "3"]);
    let index = cases[0]
        .schema
        .definitions()
        .iter()
        .position(|d| d.key == "state_frozen_residual_mean")
        .unwrap();
    assert!(
        cases[0]
            .schema
            .model(ResearchBaseline::B6)
            .columns()
            .contains(&index)
    );
    assert!(
        !cases[0]
            .schema
            .model(ResearchBaseline::B3)
            .columns()
            .contains(&index)
    );
    value(
        &mut cases[0],
        index,
        &(-rust_decimal::Decimal::MAX).to_string(),
    );
    value(
        &mut cases[1],
        index,
        &rust_decimal::Decimal::MAX.to_string(),
    );
    let result = prepare(&cases, ResearchTrack::Detector, 1).unwrap();
    let ComparisonTrainingScale::NumericalFailure { error } = &result[&ResearchBaseline::B6] else {
        panic!("overflow must remain a model failure")
    };
    assert_eq!(error.code, "numerical_failure");
    for b in [
        ResearchBaseline::B1,
        ResearchBaseline::B2,
        ResearchBaseline::B4,
        ResearchBaseline::B5,
        ResearchBaseline::B3,
    ] {
        assert_eq!(scale(&result, b).status(), ComparisonScaleStatus::Ready);
    }
    assert!(!result.contains_key(&ResearchBaseline::B0));
}

#[test]
fn comparison_training_missing_train_and_unsupported_are_not_numeric_failure() {
    let empty = prepare(&[], ResearchTrack::Common, 128).unwrap();
    for b in ResearchBaseline::ALL[1..].iter().copied() {
        assert_eq!(
            scale(&empty, b).status(),
            ComparisonScaleStatus::NoTrainingData
        );
    }
    let c = case(&[ResearchFeatureFamily::HistoricalConcept]);
    let result = prepare(&[c], ResearchTrack::Detector, 128).unwrap();
    assert_eq!(
        scale(&result, ResearchBaseline::B3).status(),
        ComparisonScaleStatus::Unsupported
    );
    assert_eq!(
        scale(&result, ResearchBaseline::B1).status(),
        ComparisonScaleStatus::Ready
    );
}

#[test]
fn comparison_training_partial_inputs_are_rejected_instead_of_model_failures() {
    let c = case(&[]);
    let rules = ComparisonRules::baseline();
    let set = ScaleSet::new(&c.schema, ResearchTrack::Common, 1, &rules).unwrap();
    assert_eq!(set.finish().unwrap_err().code(), "context_conflict");
    let set = ScaleSet::new(&c.schema, ResearchTrack::Common, 1, &rules).unwrap();
    assert_eq!(set.workspace(129).unwrap_err().code(), "capacity_exceeded");
    assert!(set.workspace(128).unwrap() > set.workspace(0).unwrap());
}
