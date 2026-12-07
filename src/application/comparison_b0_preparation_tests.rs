//! Synthetic numeric fixtures; physical frozen-input authority is covered by PostgreSQL.
use super::*;
use crate::domain::{
    comparison_b0::{
        ComparisonB0ControlStatus,
        tests::{build, continuous},
    },
    comparison_scaling::tests::row,
    comparison_statistics::tests::stage,
    research_partitions::ResearchStage,
    research_request::ResearchTrack,
};

#[test]
fn comparison_b0_preparation_workspace_tracks_complete_training_pool_without_changing_model() {
    let mut cases = continuous(&vec!["0.0000000000000000000000000001"; 257]);
    stage(&mut cases[256], ResearchStage::Test);
    let rules = ComparisonRules::baseline();
    let mut builder = ComparisonB0Builder::new(
        &cases[0].capabilities,
        &cases[0].label.as_ref().unwrap().target,
        ResearchTrack::Detector,
        cases.len(),
        &rules,
    )
    .unwrap();
    let empty = workspace(&builder, 0, &rules).unwrap();
    for (page, chunk) in cases.chunks(128).enumerate() {
        assert!(workspace(&builder, chunk.len(), &rules).unwrap() < rules.maximum_frozen_bytes);
        builder
            .accept(
                &chunk
                    .iter()
                    .enumerate()
                    .map(|(offset, c)| ComparisonB0Input {
                        ordinal: page * 128 + offset,
                        row: row(c),
                    })
                    .collect::<Vec<_>>(),
                &cases[0].sources,
            )
            .unwrap();
    }
    assert!(workspace(&builder, 0, &rules).unwrap() > empty);
    assert_eq!(
        workspace(&builder, 129, &rules).unwrap_err().code(),
        "capacity_exceeded"
    );
    assert_eq!(
        builder.retained_bytes(1).unwrap_err().code,
        "capacity_exceeded"
    );
    let model = builder.finish().unwrap();
    assert_eq!(model.training_samples(), 256);
    assert_eq!(model, build(&cases, ResearchTrack::Detector, 17).unwrap());
    let prediction = model
        .predict(
            &cases[256].schema,
            row(&cases[256]),
            &cases[256].sources,
            &rules,
        )
        .unwrap();
    assert_eq!(
        prediction.random.value.as_deref(),
        Some("0.0000000000000000000000000001")
    );
}

#[test]
fn comparison_b0_preparation_budgeted_history_failure_keeps_original_random_pool() {
    let max = rust_decimal::Decimal::MAX.to_string();
    let cases = continuous(&[&max, &max]);
    let rules = ComparisonRules::baseline();
    let mut builder = ComparisonB0Builder::new(
        &cases[0].capabilities,
        &cases[0].label.as_ref().unwrap().target,
        ResearchTrack::Detector,
        2,
        &rules,
    )
    .unwrap();
    let original = workspace(&builder, 2, &rules).unwrap();
    builder
        .accept(
            &cases
                .iter()
                .enumerate()
                .map(|(ordinal, c)| ComparisonB0Input {
                    ordinal,
                    row: row(c),
                })
                .collect::<Vec<_>>(),
            &cases[0].sources,
        )
        .unwrap();
    assert!(workspace(&builder, 2, &rules).unwrap() > original);
    let model = builder.finish().unwrap();
    assert_eq!(
        model.historical().status,
        ComparisonB0ControlStatus::NumericalFailure
    );
    let predicted = model
        .predict(&cases[0].schema, row(&cases[0]), &cases[0].sources, &rules)
        .unwrap();
    assert_eq!(
        predicted.random.status,
        ComparisonB0ControlStatus::Available
    );
    assert_eq!(predicted.random.value.as_deref(), Some(max.as_str()));
    assert_eq!(model, build(&cases, ResearchTrack::Detector, 1).unwrap());
}
