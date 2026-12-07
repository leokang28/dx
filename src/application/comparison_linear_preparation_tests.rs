//! Synthetic numeric design points; actual publication authority is tested separately in PostgreSQL.
use super::*;
use crate::domain::{
    comparison_cohorts::tests::{Case, case},
    comparison_linear::{
        ComparisonCandidateFitStatus, ComparisonCandidateSelection, tests::examples,
    },
    comparison_scaling::tests::fit,
    comparison_statistics::{
        calculate_statistics_batch,
        tests::{dependencies, label, rows, run, stage},
    },
    research_partitions::ResearchStage,
    research_request::ResearchTrack,
};

fn calculated(cases: &[Case], baseline: ResearchBaseline) -> ComparisonCandidateResult {
    let fallback = case(&[]);
    let first = cases.first().unwrap_or(&fallback);
    let rules = ComparisonRules::baseline();
    let scaler = fit(cases, baseline, ResearchTrack::Detector, 128).unwrap();
    let scale = ComparisonTrainingScale::Calculated { scaler };
    let mut aggregate = Aggregation::new(
        &first.schema,
        &scale,
        cases.len(),
        &first.label.as_ref().unwrap().target,
        &rules,
    )
    .unwrap();
    let deps = dependencies(cases);
    for (ordinal, chunk) in cases.chunks(256).enumerate() {
        assert!(aggregate.workspace(&rules).unwrap() < rules.maximum_frozen_bytes);
        let context = aggregate.context.unwrap();
        let batch = calculate_statistics_batch(
            context,
            ordinal,
            &rows(
                chunk,
                &deps[ordinal * 256..ordinal * 256 + chunk.len()],
                ordinal * 256,
            ),
            &first.sources,
        )
        .unwrap();
        let value = PreparedComparisonModelStatistics::Calculated {
            scale_status: context.scaler.status(),
            statistics: Box::new(batch),
        };
        aggregate.accept(ordinal, &value).unwrap();
    }
    aggregate.finish(baseline, &first.capabilities).unwrap()
}

#[test]
fn comparison_linear_preparation_all_six_complete_batches_keep_original_matrices_and_fixed_candidates()
 {
    let mut cases = examples(257);
    stage(&mut cases[256], ResearchStage::Tune);
    for baseline in ResearchBaseline::ALL[1..].iter().copied() {
        let ComparisonCandidateResult::Calculated {
            statistics,
            candidates,
        } = calculated(&cases, baseline)
        else {
            panic!("nonzero supported numeric fixture")
        };
        assert_eq!(*statistics, run(&cases, baseline).unwrap());
        assert_eq!(statistics.registered_samples(), 257);
        assert_eq!(statistics.training().sample_count, 256);
        assert_eq!(statistics.training().sum_y, "512");
        assert_eq!(statistics.tuning().sample_count, 1);
        assert_eq!(statistics.batch_hashes().len(), 2);
        assert_eq!(
            candidates.original_capability(),
            &cases[0].capabilities.baselines[&baseline]
        );
        assert_eq!(candidates.scaler().baseline(), baseline);
        assert_eq!(
            candidates.selection(),
            ComparisonCandidateSelection::NotSelected
        );
        assert_eq!(
            candidates
                .candidates()
                .iter()
                .map(|c| c.penalty.as_str())
                .collect::<Vec<_>>(),
            ["0.001", "0.01", "0.1"]
        );
        assert!(
            candidates
                .candidates()
                .iter()
                .all(|c| c.status == ComparisonCandidateFitStatus::Fitted && c.solution.is_some())
        );
    }
}

#[test]
fn comparison_linear_preparation_future_labels_change_audit_but_not_training_parameters() {
    let mut cases = examples(36);
    for (c, s) in cases[32..].iter_mut().zip([
        ResearchStage::Tune,
        ResearchStage::Tune,
        ResearchStage::Calibration,
        ResearchStage::Test,
    ]) {
        stage(c, s);
    }
    let ComparisonCandidateResult::Calculated {
        candidates: before, ..
    } = calculated(&cases, ResearchBaseline::B1)
    else {
        panic!()
    };
    for c in &mut cases[32..] {
        label(c, "12345");
    }
    let ComparisonCandidateResult::Calculated {
        candidates: after, ..
    } = calculated(&cases, ResearchBaseline::B1)
    else {
        panic!()
    };
    assert_eq!(before.parameter_hash(), after.parameter_hash());
    assert_eq!(before.candidates(), after.candidates());
    assert_ne!(before.content_hash(), after.content_hash());
}

#[test]
fn comparison_linear_preparation_cross_batch_overflow_remains_aggregation_failure_after_all_batches()
 {
    let mut cases = examples(768);
    for c in &mut cases {
        label(c, "15000000000000");
    }
    let ComparisonCandidateResult::NumericalFailure { failure } =
        calculated(&cases, ResearchBaseline::B1)
    else {
        panic!("two individually valid moments overflow in aggregate")
    };
    assert_eq!(failure.stage, ComparisonCandidateFailureStage::Aggregation);
    assert_eq!(failure.batch, Some(1));
    assert_eq!(failure.error.code, "numerical_failure");
    assert_eq!(
        run(&cases, ResearchBaseline::B1).unwrap_err().code,
        "numerical_failure"
    );
}

#[test]
fn comparison_linear_preparation_scaling_and_statistics_failure_do_not_authorize_partial_inputs() {
    let cases = examples(257);
    let first = &cases[0];
    let rules = ComparisonRules::baseline();
    let target = &first.label.as_ref().unwrap().target;
    let error = DomainError::new(
        "numerical_failure",
        "synthetic_exact_overflow",
        "synthetic numeric failure",
    );
    for scaling in [true, false] {
        let scale = if scaling {
            ComparisonTrainingScale::NumericalFailure {
                error: error.clone(),
            }
        } else {
            ComparisonTrainingScale::Calculated {
                scaler: fit(&cases, ResearchBaseline::B1, ResearchTrack::Detector, 128).unwrap(),
            }
        };
        let mut aggregate = Aggregation::new(&first.schema, &scale, 257, target, &rules).unwrap();
        let value = PreparedComparisonModelStatistics::NumericalFailure {
            stage: if scaling {
                ComparisonStatisticsFailureStage::Scaling
            } else {
                ComparisonStatisticsFailureStage::Statistics
            },
            error: error.clone(),
        };
        assert_eq!(
            aggregate.accept(1, &value).unwrap_err().code(),
            "context_conflict"
        );
        aggregate.accept(0, &value).unwrap();
        assert_eq!(
            aggregate.accept(0, &value).unwrap_err().code(),
            "context_conflict"
        );
        assert_eq!(
            aggregate
                .finish(ResearchBaseline::B1, &first.capabilities)
                .unwrap_err()
                .code(),
            "context_conflict"
        );
        let mut complete = Aggregation::new(&first.schema, &scale, 257, target, &rules).unwrap();
        complete.accept(0, &value).unwrap();
        let wrong_stage = PreparedComparisonModelStatistics::NumericalFailure {
            stage: if scaling {
                ComparisonStatisticsFailureStage::Statistics
            } else {
                ComparisonStatisticsFailureStage::Scaling
            },
            error: error.clone(),
        };
        assert_eq!(
            complete.accept(1, &wrong_stage).unwrap_err().code(),
            "context_conflict"
        );
        complete.accept(1, &value).unwrap();
        let ComparisonCandidateResult::NumericalFailure { failure } = complete
            .finish(ResearchBaseline::B1, &first.capabilities)
            .unwrap()
        else {
            panic!()
        };
        assert_eq!(
            failure.stage,
            if scaling {
                ComparisonCandidateFailureStage::Scaling
            } else {
                ComparisonCandidateFailureStage::Statistics
            }
        );
        assert_eq!(failure.batch, if scaling { None } else { Some(0) });
    }
}

#[test]
fn comparison_linear_preparation_complete_zero_keeps_six_unselected_candidates_and_shared_budget() {
    for baseline in ResearchBaseline::ALL[1..].iter().copied() {
        let ComparisonCandidateResult::Calculated {
            statistics,
            candidates,
        } = calculated(&[], baseline)
        else {
            panic!()
        };
        assert_eq!(statistics.registered_samples(), 0);
        assert!(statistics.batch_hashes().is_empty());
        assert_eq!(candidates.candidates().len(), 3);
        assert!(
            candidates
                .candidates()
                .iter()
                .all(|c| c.status == ComparisonCandidateFitStatus::TrainingUnavailable)
        );
    }
    let cases = examples(2);
    let rules = ComparisonRules::baseline();
    let scale = ComparisonTrainingScale::Calculated {
        scaler: fit(&cases, ResearchBaseline::B1, ResearchTrack::Detector, 1).unwrap(),
    };
    let aggregate = Aggregation::new(
        &cases[0].schema,
        &scale,
        2,
        &cases[0].label.as_ref().unwrap().target,
        &rules,
    )
    .unwrap();
    assert!(aggregate.workspace(&rules).unwrap() > rules.maximum_sample_bytes);
    assert_eq!(
        aggregate
            .builder
            .as_ref()
            .unwrap()
            .retained_bytes(1)
            .unwrap_err()
            .code,
        "capacity_exceeded"
    );
}
