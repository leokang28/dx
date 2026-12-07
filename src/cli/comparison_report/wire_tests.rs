//! Synthetic actual domain calculations, not hand-authored fitted JSON.
use super::{integrity, pages, wire};
use crate::domain::{
    comparison_cohorts::tests::case,
    comparison_linear::tests::binary,
    comparison_rules::{ComparisonRules, ComparisonThreshold},
    comparison_scaling::tests::row,
    comparison_trigger::{ComparisonTriggerModel, ComparisonTriggerPolicy, evaluate_trigger},
    comparison_tuning::tests::{Fixture, dataset},
    policy::content_hash,
    research_request::ResearchComparison,
};
fn roundtrip<T: serde::de::DeserializeOwned + serde::Serialize>(
    original: &impl serde::Serialize,
) -> T {
    let value = serde_json::to_value(original).unwrap();
    let decoded: T = serde_json::from_value(value.clone()).unwrap();
    assert_eq!(value, serde_json::to_value(&decoded).unwrap());
    decoded
}
#[test]
fn comparison_report_wire_actual_fits_tune_scores_and_exclusions_keep_every_field() {
    let mut cases = dataset(8);
    binary(&mut cases, None, "0.5");
    let fixture = Fixture::new(cases);
    let selection = fixture.select();
    let model: wire::ComparisonLinearCandidates = roundtrip(&fixture.model);
    let selected: wire::ComparisonTuningSelection = roundtrip(&selection);
    assert!(model.candidates.iter().all(|c| c.solution.is_some()));
    assert!(selected.selected_penalty.is_some());
    let mut rendered = Vec::new();
    super::render_models::linear_candidates(&mut rendered, &model).unwrap();
    super::render_models::selection(&mut rendered, &selected).unwrap();
    let text = String::from_utf8(rendered).unwrap();
    assert!(text.contains("已拟合（fitted）") && text.contains("已选择（selected）"));
    assert!(text.contains(&format!(
        "原选择 λ={}",
        selected.selected_penalty.as_deref().unwrap()
    )));
    for candidate in &model.candidates {
        let solution = candidate.solution.as_ref().unwrap();
        assert!(text.contains(&solution.intercept));
        for coefficient in &solution.coefficients {
            assert!(text.contains(coefficient));
        }
    }
    integrity::root(
        &model,
        crate::domain::comparison_linear::COMPARISON_LINEAR_VERSION,
        true,
    )
    .unwrap();
    for candidate in &model.candidates {
        integrity::root(
            candidate.solution.as_ref().unwrap(),
            crate::domain::comparison_l2::COMPARISON_L2_VERSION,
            true,
        )
        .unwrap();
    }
    let rules = ComparisonRules::baseline();
    let policy = ComparisonTriggerPolicy::new(
        &fixture.template.label.as_ref().unwrap().target,
        &ComparisonThreshold {
            comparison: ResearchComparison::Ge,
            threshold: "0.5".into(),
        },
        None,
        &rules,
    )
    .unwrap();
    for c in &fixture.cases {
        let original = evaluate_trigger(
            &policy,
            ComparisonTriggerModel::Linear {
                model: &fixture.model,
                selection: &selection,
            },
            &fixture.template.schema,
            row(c),
            &fixture.template.sources,
            &rules,
        )
        .unwrap();
        let decoded: wire::ComparisonTriggerRow = roundtrip(&original);
        integrity::root(
            &decoded,
            crate::domain::comparison_trigger::COMPARISON_TRIGGER_VERSION,
            true,
        )
        .unwrap();
        assert_eq!(
            pages::excluded(&decoded),
            crate::application::comparison_pages::ComparisonExclusionFilter::default()
                .includes(&original)
        );
        let mut rendered = Vec::new();
        super::render_pages::trigger(&mut rendered, &decoded).unwrap();
        let text = String::from_utf8(rendered).unwrap();
        let wire::ComparisonTriggerPrediction::Linear { prediction, .. } = &decoded.prediction
        else {
            unreachable!()
        };
        for score in &prediction.scores {
            if let Some(value) = &score.value {
                assert!(text.contains(value));
            }
        }
        assert!(text.contains("原始响应分数") && !text.contains("上涨概率："));
    }
    let before = content_hash(&fixture.model).unwrap();
    let mut corrupt = serde_json::to_value(&model).unwrap();
    corrupt["candidates"][0]["solution"]["intercept"] = "99".into();
    let changed: wire::ComparisonLinearCandidates = serde_json::from_value(corrupt).unwrap();
    assert!(
        integrity::root(
            &changed,
            crate::domain::comparison_linear::COMPARISON_LINEAR_VERSION,
            true
        )
        .is_err()
    );
    assert_eq!(content_hash(&fixture.model).unwrap(), before);
}
#[test]
fn comparison_report_wire_empty_training_retains_unselected_and_unknown() {
    let fixture = Fixture::new(vec![]);
    let selection = fixture.select();
    let model: wire::ComparisonLinearCandidates = roundtrip(&fixture.model);
    let selected: wire::ComparisonTuningSelection = roundtrip(&selection);
    assert_eq!(selected.status, wire::ComparisonTuningStatus::NotSelected);
    assert!(selected.selected_penalty.is_none());
    assert!(model.candidates.iter().all(|c| c.solution.is_none()));
    let c = case(&[]);
    let rules = ComparisonRules::baseline();
    let policy = ComparisonTriggerPolicy::new(
        &c.label.as_ref().unwrap().target,
        &ComparisonThreshold {
            comparison: ResearchComparison::Ge,
            threshold: "0.5".into(),
        },
        None,
        &rules,
    )
    .unwrap();
    let original = evaluate_trigger(
        &policy,
        ComparisonTriggerModel::Linear {
            model: &fixture.model,
            selection: &selection,
        },
        &c.schema,
        row(&c),
        &c.sources,
        &rules,
    )
    .unwrap();
    let decoded: wire::ComparisonTriggerRow = roundtrip(&original);
    assert_eq!(
        decoded.components[0].state,
        wire::ComparisonTriggerState::Unknown
    );
    assert_eq!(
        pages::excluded(&decoded),
        crate::application::comparison_pages::ComparisonExclusionFilter::default()
            .includes(&original)
    );
}

#[test]
fn comparison_report_wire_actual_solver_failure_keeps_candidates_and_tune_error() {
    use crate::domain::{comparison_scaling::tests::value, comparison_statistics::tests::label};
    let mut cases = dataset(8);
    for (i, case) in cases[..32].iter_mut().enumerate() {
        value(case, 0, &(i % 3).to_string());
        label(case, &((i % 3) as u64 * 1_000_000_000_000).to_string());
    }
    let fixture = Fixture::new(cases);
    let selection = fixture.select();
    let model: wire::ComparisonLinearCandidates = roundtrip(&fixture.model);
    let selected: wire::ComparisonTuningSelection = roundtrip(&selection);
    integrity::root(
        &model,
        crate::domain::comparison_linear::COMPARISON_LINEAR_VERSION,
        true,
    )
    .unwrap();
    integrity::root(
        &selected,
        crate::domain::comparison_tuning::COMPARISON_TUNING_VERSION,
        true,
    )
    .unwrap();
    assert_eq!((model.candidates.len(), selected.losses.len()), (3, 3));
    let mut failures = 0;
    for (fit, loss) in model.candidates.iter().zip(&selected.losses) {
        if fit.status == wire::ComparisonCandidateFitStatus::NumericalFailure {
            failures += 1;
            assert!(fit.solution.is_none() && fit.error.is_some());
            assert_eq!(
                loss.status,
                wire::ComparisonTuningLossStatus::FitNumericalFailure
            );
            assert_eq!(loss.fit_error, fit.error);
            assert!(loss.sum_squared_error.is_none());
            assert_ne!(selected.selected_penalty.as_ref(), Some(&fit.penalty));
        }
    }
    assert!(failures > 0, "must exercise an actual solver failure");
    let mut rendered = Vec::new();
    super::render_models::linear_candidates(&mut rendered, &model).unwrap();
    super::render_models::selection(&mut rendered, &selected).unwrap();
    let text = String::from_utf8(rendered).unwrap();
    assert!(text.contains("数值计算失败") && text.contains("拟合数值失败"));
    for fit in &model.candidates {
        if let Some(error) = &fit.error {
            assert!(text.contains(&super::output::Text(&error.field).to_string()));
        }
    }
}

#[test]
fn comparison_report_wire_preserves_scaling_statistics_and_candidate_failures() {
    use crate::{
        application::{
            comparison_linear_preparation::{
                ComparisonCandidateBatchState, ComparisonCandidateResult,
            },
            comparison_statistics_preparation::ComparisonStatisticsFailureStage,
            comparison_training::ComparisonTrainingScale,
            comparison_tuning_preparation::ComparisonTuningResult,
        },
        domain::{
            comparison_linear::{ComparisonCandidateFailure, ComparisonCandidateFailureStage},
            error::DomainError,
        },
    };
    let error = DomainError::new(
        "numerical_failure",
        "synthetic_exact_overflow",
        "受检十进制溢出",
    );
    let source = ComparisonTrainingScale::NumericalFailure {
        error: error.clone(),
    };
    let decoded: wire::ComparisonTrainingScale = roundtrip(&source);
    assert!(
        matches!(decoded,wire::ComparisonTrainingScale::NumericalFailure{error: e} if e==error)
    );
    for stage in [
        ComparisonStatisticsFailureStage::Scaling,
        ComparisonStatisticsFailureStage::Statistics,
    ] {
        let source = ComparisonCandidateBatchState::NumericalFailure {
            stage,
            error: error.clone(),
        };
        let _: wire::ComparisonCandidateBatchState = roundtrip(&source);
    }
    for stage in [
        ComparisonCandidateFailureStage::Scaling,
        ComparisonCandidateFailureStage::Statistics,
        ComparisonCandidateFailureStage::Aggregation,
    ] {
        for batch in [None, Some(0), Some(255)] {
            let failure = ComparisonCandidateFailure {
                stage,
                batch,
                error: error.clone(),
            };
            let source = ComparisonCandidateResult::NumericalFailure {
                failure: failure.clone(),
            };
            let decoded: wire::ComparisonCandidateResult = roundtrip(&source);
            let wire::ComparisonCandidateResult::NumericalFailure { failure: actual } = decoded
            else {
                panic!("failure replaced by numeric result");
            };
            assert_eq!(actual.batch, batch);
            assert_eq!(actual.error, error);
            let source = ComparisonTuningResult::CandidateNumericalFailure { failure };
            let _: wire::ComparisonTuningResult = roundtrip(&source);
        }
    }
}
