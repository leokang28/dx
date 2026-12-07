//! Synthetic original computations; no publication or research validity is inferred.
use super::*;
use crate::domain::{
    comparison_detection::tests::Data, comparison_scaling::tests::identify,
    comparison_statistics::tests::stage, comparison_tuning::tests::dataset,
    research_partitions::ResearchStage, research_request::ResearchTrack,
};

fn filter(baseline: ResearchBaseline, axis: ComparisonExclusionAxis) -> ComparisonExclusionFilter {
    ComparisonExclusionFilter {
        baseline: Some(baseline),
        axis: Some(axis),
    }
}
#[test]
fn comparison_page_filter_unknown_label_keeps_available_original_predictions() {
    let mut cases = dataset(9);
    let last = cases.len() - 1;
    stage(&mut cases[last], ResearchStage::Test);
    cases[last].unknown();
    identify(&mut cases[last], last);
    let rows = Data::new(cases, ResearchTrack::Detector).render();
    let row = &rows[last][0];
    assert_eq!(row.baseline(), ResearchBaseline::B0);
    assert!(
        row.components()
            .iter()
            .all(|c| c.score.is_some() && c.unknown_reason.is_none())
    );
    assert!(
        !filter(
            ResearchBaseline::B0,
            ComparisonExclusionAxis::PredictionInput
        )
        .includes(row)
    );
    assert!(
        !filter(
            ResearchBaseline::B0,
            ComparisonExclusionAxis::PredictionOutput
        )
        .includes(row)
    );
    assert!(filter(ResearchBaseline::B0, ComparisonExclusionAxis::LabelUse).includes(row));
    assert!(
        filter(
            ResearchBaseline::B0,
            ComparisonExclusionAxis::OutcomeEvaluation
        )
        .includes(row)
    );
    assert!(ComparisonExclusionFilter::default().includes(row));
    assert!(!filter(ResearchBaseline::B1, ComparisonExclusionAxis::LabelUse).includes(row));
}
#[test]
fn comparison_page_filter_unselected_model_is_output_limitation_not_input_exclusion() {
    let rows = Data::new(dataset(0), ResearchTrack::Detector).render();
    let row = &rows[0][1];
    assert_eq!(row.baseline(), ResearchBaseline::B1);
    assert!(row.cohort().prediction_input_eligible);
    assert!(
        row.components()
            .iter()
            .all(|c| c.state == ComparisonTriggerState::Unknown)
    );
    assert!(
        !filter(
            ResearchBaseline::B1,
            ComparisonExclusionAxis::PredictionInput
        )
        .includes(row)
    );
    assert!(
        filter(
            ResearchBaseline::B1,
            ComparisonExclusionAxis::PredictionOutput
        )
        .includes(row)
    );
}
#[test]
fn comparison_page_filter_known_non_trigger_and_missing_input_remain_distinct() {
    let mut cases = dataset(9);
    let last = cases.len() - 1;
    stage(&mut cases[last], ResearchStage::Test);
    let column = cases[last].schema.model(ResearchBaseline::B1).columns()[0];
    let key = cases[last].schema.definitions()[column].key.clone();
    cases[last].missing(&key);
    let rows = Data::new(cases, ResearchTrack::Detector).render();
    assert!(rows.iter().any(|r| {
        r[0].components()
            .iter()
            .any(|c| c.state == ComparisonTriggerState::NotTriggered)
    }));
    assert!(rows.iter().all(|r| {
        !filter(
            ResearchBaseline::B0,
            ComparisonExclusionAxis::PredictionOutput,
        )
        .includes(&r[0])
    }));
    let excluded = &rows[last][1];
    assert!(
        filter(
            ResearchBaseline::B1,
            ComparisonExclusionAxis::PredictionInput
        )
        .includes(excluded)
    );
    assert!(
        filter(
            ResearchBaseline::B1,
            ComparisonExclusionAxis::PredictionOutput
        )
        .includes(excluded)
    );
    assert!(excluded.cohort().missing_columns.contains(&key));
    assert!(
        !filter(
            ResearchBaseline::B0,
            ComparisonExclusionAxis::PredictionInput
        )
        .includes(&rows[last][0])
    );
}
#[test]
fn comparison_page_request_limits_and_unknown_filter_fields_are_explicit() {
    let at = "2026-11-20T08:00:00Z".parse().unwrap();
    let context = ComparisonReadContext {
        job_id: uuid::Uuid::from_u128(1),
        read_as_of: at,
        registered_at: at,
        build_fingerprint: "0".repeat(64),
        business_hash: "0".repeat(64),
        header_hash: "0".repeat(64),
        rule_hash: "0".repeat(64),
        through_units: 0,
        view_hash: "0".repeat(64),
    };
    let mut request = ComparisonPageRequest {
        context,
        input_page: 511,
    };
    request.validate().unwrap();
    for index in [512, usize::MAX] {
        request.input_page = index;
        assert_eq!(request.validate().unwrap_err().code(), "context_conflict");
    }
    let mut encoded = serde_json::to_value(&request).unwrap();
    encoded["extra"] = true.into();
    assert!(serde_json::from_value::<ComparisonPageRequest>(encoded).is_err());
    assert!(
        serde_json::from_str::<ComparisonExclusionFilter>(r#"{"baseline":null,"axis":"missing"}"#)
            .is_err()
    );
    assert!(
        serde_json::from_str::<ComparisonExclusionFilter>(
            r#"{"baseline":"B0","axis":null,"extra":true}"#
        )
        .is_err()
    );
    let filter: ComparisonExclusionFilter =
        serde_json::from_str(r#"{"baseline":"B0","axis":"prediction_input"}"#).unwrap();
    assert_eq!(
        filter,
        ComparisonExclusionFilter {
            baseline: Some(ResearchBaseline::B0),
            axis: Some(ComparisonExclusionAxis::PredictionInput)
        }
    );
}

#[test]
fn comparison_page_filter_numeric_failure_preserves_the_other_b0_control() {
    use crate::domain::{
        comparison_b0::tests::build,
        comparison_rules::{ComparisonRules, ComparisonThreshold},
        comparison_scaling::tests::row,
        comparison_statistics::tests::label,
        comparison_trigger::{ComparisonTriggerModel, evaluate_trigger},
        research_request::ResearchComparison,
    };
    let mut cases = dataset(0);
    for c in &mut cases {
        label(c, "79228162514264337593543950335");
    }
    let model = build(&cases, ResearchTrack::Detector, 128).unwrap();
    assert_eq!(
        model.historical().status,
        ComparisonB0ControlStatus::NumericalFailure
    );
    let c = &cases[0];
    let rules = ComparisonRules::baseline();
    let policy = ComparisonTriggerPolicy::new(
        model.target(),
        &ComparisonThreshold {
            comparison: ResearchComparison::Ge,
            threshold: "1".into(),
        },
        None,
        &rules,
    )
    .unwrap();
    let computed = evaluate_trigger(
        &policy,
        ComparisonTriggerModel::B0(&model),
        &c.schema,
        row(c),
        &c.sources,
        &rules,
    )
    .unwrap();
    assert_eq!(
        computed.components()[0].state,
        ComparisonTriggerState::Unknown
    );
    assert!(computed.components()[1].score.is_some());
    assert!(
        filter(
            ResearchBaseline::B0,
            ComparisonExclusionAxis::PredictionOutput
        )
        .includes(&computed)
    );
    assert!(
        !filter(
            ResearchBaseline::B0,
            ComparisonExclusionAxis::PredictionInput
        )
        .includes(&computed)
    );
}
