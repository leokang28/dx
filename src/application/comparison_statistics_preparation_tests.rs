//! Synthetic actual scaling and exact statistics; SQL verifies physical frozen-page authority.
use super::*;
use crate::domain::{
    comparison_cohorts::tests::{Case, case},
    comparison_scaling::tests::{fit, inputs, value},
    comparison_statistics::{
        calculate_statistics_batch,
        tests::{dependencies, label, rows, stage},
    },
    research_partitions::ResearchStage,
    research_request::ResearchTrack,
};
fn scales(cases: &[Case]) -> BTreeMap<ResearchBaseline, ComparisonTrainingScale> {
    ResearchBaseline::ALL[1..]
        .iter()
        .map(|&b| {
            let value = match fit(cases, b, ResearchTrack::Detector, 128) {
                Ok(scaler) => ComparisonTrainingScale::Calculated { scaler },
                Err(error) if error.code == "numerical_failure" => {
                    ComparisonTrainingScale::NumericalFailure { error }
                }
                Err(error) => panic!("unexpected invalid fixture: {error}"),
            };
            (b, value)
        })
        .collect()
}
#[test]
fn comparison_statistics_preparation_streams_six_models_with_complete_original_train() {
    let mut cases = inputs(
        &(0..257)
            .map(|i| if i < 128 { "-2" } else { "6" })
            .collect::<Vec<_>>(),
    );
    for c in &mut cases {
        label(c, "1");
    }
    stage(&mut cases[256], ResearchStage::Tune);
    let scales = scales(&cases);
    let deps = dependencies(&cases);
    let rules = ComparisonRules::baseline();
    for (batch, part) in cases.chunks(256).enumerate() {
        let offset = batch * 256;
        let mut set = StatisticsSet::new(
            &cases[0].schema,
            &scales,
            cases.len(),
            &cases[0].label.as_ref().unwrap().target,
            &rules,
            batch,
        )
        .unwrap();
        let rows = rows(part, &deps[offset..offset + part.len()], offset);
        for page in rows.chunks(128) {
            assert!(set.workspace(page.len()).unwrap() < rules.maximum_frozen_bytes);
            for state in set.models.values_mut() {
                state.accept(page, &cases[0].sources).unwrap();
            }
        }
        for (baseline, value) in set.finish().unwrap() {
            let PreparedComparisonModelStatistics::Calculated {
                scale_status,
                statistics,
            } = value
            else {
                panic!("complete numeric fixture")
            };
            let ComparisonTrainingScale::Calculated { scaler } = &scales[&baseline] else {
                panic!()
            };
            assert_eq!(scale_status, ComparisonScaleStatus::Ready);
            assert_eq!(
                *statistics,
                calculate_statistics_batch(
                    ComparisonStatisticsContext {
                        schema: &cases[0].schema,
                        scaler,
                        target: &cases[0].label.as_ref().unwrap().target,
                        expected_samples: cases.len(),
                        rules: &rules,
                    },
                    batch,
                    &rows,
                    &cases[0].sources
                )
                .unwrap()
            );
            assert_eq!(
                statistics.training().sample_count,
                if batch == 0 { 256 } else { 0 }
            );
            assert_eq!(
                statistics.tuning().sample_count,
                if batch == 0 { 0 } else { 1 }
            );
        }
    }
}
#[test]
fn comparison_statistics_preparation_keeps_scaling_and_statistics_failures_independent() {
    for scaling_failure in [false, true] {
        let mut cases = inputs(&["1", "3", "5"]);
        let column = cases[0]
            .schema
            .definitions()
            .iter()
            .position(|d| d.key == "state_frozen_residual_mean")
            .unwrap();
        label(&mut cases[0], "1");
        label(&mut cases[1], "1");
        label(&mut cases[2], "1");
        stage(&mut cases[2], ResearchStage::Tune);
        let maximum = rust_decimal::Decimal::MAX.to_string();
        let minimum = format!("-{maximum}");
        value(
            &mut cases[0],
            column,
            if scaling_failure { &minimum } else { "-1" },
        );
        value(
            &mut cases[1],
            column,
            if scaling_failure { &maximum } else { "1" },
        );
        value(&mut cases[2], column, &maximum);
        let scales = scales(&cases);
        let deps = dependencies(&cases);
        let rules = ComparisonRules::baseline();
        let mut set = StatisticsSet::new(
            &cases[0].schema,
            &scales,
            cases.len(),
            &cases[0].label.as_ref().unwrap().target,
            &rules,
            0,
        )
        .unwrap();
        for part in rows(&cases, &deps, 0).chunks(1) {
            for state in set.models.values_mut() {
                state.accept(part, &cases[0].sources).unwrap();
            }
        }
        let result = set.finish().unwrap();
        let PreparedComparisonModelStatistics::NumericalFailure { stage, error } =
            &result[&ResearchBaseline::B6]
        else {
            panic!("must preserve numeric failure")
        };
        assert_eq!(error.code, "numerical_failure");
        assert_eq!(
            *stage,
            if scaling_failure {
                ComparisonStatisticsFailureStage::Scaling
            } else {
                ComparisonStatisticsFailureStage::Statistics
            }
        );
        for baseline in ResearchBaseline::ALL[1..6].iter() {
            let PreparedComparisonModelStatistics::Calculated { statistics, .. } =
                &result[baseline]
            else {
                panic!("independent model")
            };
            assert_eq!(statistics.training().sample_count, 2);
            assert_eq!(statistics.tuning().sample_count, 1);
        }
    }
}
#[test]
fn comparison_statistics_preparation_rejects_incomplete_zero_and_excess_workspace() {
    let cases = inputs(&["1", "3"]);
    let scales = scales(&cases);
    let rules = ComparisonRules::baseline();
    let mut set = StatisticsSet::new(
        &cases[0].schema,
        &scales,
        cases.len(),
        &cases[0].label.as_ref().unwrap().target,
        &rules,
        0,
    )
    .unwrap();
    assert_eq!(set.workspace(129).unwrap_err().code(), "capacity_exceeded");
    let deps = dependencies(&cases);
    for state in set.models.values_mut() {
        state
            .accept(&rows(&cases[..1], &deps[..1], 0), &cases[0].sources)
            .unwrap();
    }
    assert!(set.finish().is_err());
    let template = case(&[]);
    assert!(
        StatisticsSet::new(
            &template.schema,
            &scales,
            0,
            &template.label.as_ref().unwrap().target,
            &rules,
            0
        )
        .is_err()
    );
}
