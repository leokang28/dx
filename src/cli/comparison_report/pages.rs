use super::{integrity::*, models::Models, wire::*};
use crate::{
    application::{
        comparison_pages::ComparisonExclusionFilter, comparison_queries::ComparisonView,
        comparison_work_plan::ComparisonWorkKind,
    },
    domain::{
        comparison_b0::COMPARISON_B0_VERSION, comparison_linear::COMPARISON_LINEAR_VERSION,
        comparison_scaling::COMPARISON_SCALING_VERSION,
        comparison_trigger::COMPARISON_TRIGGER_VERSION, episode_contract::digest,
        policy::content_hash, research_capabilities::ResearchBaseline,
        research_request::ResearchResponse,
    },
};
use anyhow::{Result, ensure};

pub(super) fn visible_pages(view: &ComparisonView) -> usize {
    view.units
        .iter()
        .filter(|u| matches!(u.unit.work, ComparisonWorkKind::Prediction { .. }))
        .count()
}
// Display-only projection of the four explicit exclusion axes. Roundtrip tests
// compare it against the application's original filter on computed trigger rows.
pub(super) fn excluded(row: &ComparisonTriggerRow) -> bool {
    !row.cohort.prediction_input_eligible
        || !row.cohort.label_use_eligible
        || !row.outcome.evaluation_eligible
        || row
            .components
            .iter()
            .any(|v| v.state == ComparisonTriggerState::Unknown)
        || match &row.prediction {
            ComparisonTriggerPrediction::PreparationFailure { .. } => true,
            ComparisonTriggerPrediction::Linear { prediction, .. } => {
                prediction.transform_error.is_some()
                    || prediction
                        .scores
                        .iter()
                        .any(|v| v.status != ComparisonCandidateScoreStatus::Available)
            }
            ComparisonTriggerPrediction::B0 { prediction } => {
                prediction.historical.status != ComparisonB0ControlStatus::Available
                    || prediction.random.status != ComparisonB0ControlStatus::Available
            }
        }
}

pub(super) fn validate(
    view: &ComparisonView,
    models: &Models,
    ordinal: usize,
    page: &ComparisonPredictionPayload,
    exclusions: &ComparisonExclusionPayload,
    previous_id: Option<&str>,
) -> Result<()> {
    context(view, &page.context, &page.index)?;
    context(view, &exclusions.context, &exclusions.index)?;
    let plan = view
        .plan
        .input_pages()
        .get(ordinal)
        .ok_or_else(|| anyhow::anyhow!("comparison_report_page_index"))?;
    let body = &page.prediction;
    let next = (ordinal + 1 < visible_pages(view)).then_some(ordinal + 1);
    ensure!(
        page.input_page == ordinal
            && page.next_input_page == next
            && body.version == "m4-comparison-prediction-preparation-v1"
            && body.job_id == view.context.job_id
            && body.header_hash == view.context.header_hash
            && body.unit == page.index.unit
            && body.source_content_hash == page.index.content_hash
            && matches!(body.unit.work, ComparisonWorkKind::Prediction { input_page, .. } if input_page == ordinal)
            && body.first_sample == plan.first_sample
            && body.samples.len() == plan.samples
            && body.registered_samples == view.original.counts.registered
            && body.schema_hash == view.cohorts.model_schema_hash
            && Some(&body.input_page_hash) == models.input_page_hashes.get(ordinal)
            && body.original_page_hash == view.original.batches[ordinal].plan.content_hash
            && digest(&body.model_set_hash),
        "comparison_report_prediction_page"
    );
    models.publications(&body.model_publications)?;
    let expected_policy = crate::domain::comparison_trigger::ComparisonTriggerPolicy::new(
        &view.original.configuration.target,
        &view.configuration.score_threshold,
        view.configuration.outcome_event.as_ref(),
        &view.configuration.rules,
    )?;
    ensure!(
        content_hash(&body.policy)? == content_hash(&expected_policy)?,
        "comparison_report_prediction_policy"
    );
    let binary = matches!(
        view.original.configuration.target.response,
        ResearchResponse::Binary { .. }
    );
    let controls = if binary {
        [
            ComparisonB0ControlKind::TrainingRate,
            ComparisonB0ControlKind::SeededUniformScore,
        ]
    } else {
        [
            ComparisonB0ControlKind::TrainingMean,
            ComparisonB0ControlKind::SeededTrainingResponse,
        ]
    };
    let mut previous = previous_id;
    for (offset, sample) in body.samples.iter().enumerate() {
        ensure!(
            sample.ordinal == plan.first_sample + offset
                && digest(&sample.original_sample_hash)
                && digest(&sample.feature_row_hash)
                && digest(&sample.snapshot_id)
                && digest(&sample.episode_id)
                && sample
                    .triggers
                    .iter()
                    .map(|r| r.baseline)
                    .collect::<Vec<_>>()
                    == ResearchBaseline::ALL,
            "comparison_report_prediction_sample"
        );
        let first = &sample.triggers[0];
        let id = first.original_isolation.interval.sample_id.as_str();
        ensure!(
            digest(id) && previous.is_none_or(|p| p < id),
            "comparison_report_prediction_order"
        );
        previous = Some(id);
        for row in &sample.triggers {
            root(row, COMPARISON_TRIGGER_VERSION, true)?;
            row.context.validate()?;
            ensure!(
                row.context == first.context
                    && row.original_isolation == first.original_isolation
                    && row.original_label == first.original_label
                    && row.track == view.original.configuration.track
                    && row.policy_hash == body.policy.content_hash
                    && row.context.trigger_at == row.original_isolation.interval.trigger_at,
                "comparison_report_trigger_context"
            );
            if let Some(label) = &row.original_label {
                ensure!(
                    label.content_hash == label.fingerprint()?
                        && row.original_isolation.interval.label_hash.as_ref()
                            == Some(&label.content_hash),
                    "comparison_report_original_label"
                );
            } else {
                ensure!(
                    row.original_isolation.interval.label_hash.is_none(),
                    "comparison_report_original_label"
                );
            }
            let kinds: Vec<_> = row.components.iter().map(|v| v.kind).collect();
            let expected = if row.baseline == ResearchBaseline::B0 {
                controls
                    .into_iter()
                    .map(ComparisonTriggerComponentKind::B0)
                    .collect()
            } else {
                vec![ComparisonTriggerComponentKind::SelectedLinear]
            };
            ensure!(kinds == expected, "comparison_report_components");
            let model = &models.entries[&row.baseline];
            match &row.prediction {
                ComparisonTriggerPrediction::B0 { prediction } => {
                    ensure!(
                        row.baseline == ResearchBaseline::B0
                            && prediction.sample_id == id
                            && prediction.model_hash == model.model_hash
                            && prediction.in_sample == row.cohort.in_sample
                            && prediction.label_use_eligible == row.cohort.label_use_eligible
                            && prediction.input_exclusions == row.cohort.prediction_exclusions,
                        "comparison_report_b0_prediction"
                    );
                    root(prediction, COMPARISON_B0_VERSION, true)?;
                }
                ComparisonTriggerPrediction::Linear {
                    prediction,
                    tuning_hash,
                    selected_penalty,
                    ..
                } => {
                    ensure!(
                        row.baseline != ResearchBaseline::B0
                            && prediction.sample_id == id
                            && prediction.model_hash == model.model_hash
                            && Some(tuning_hash) == model.tuning_hash.as_ref()
                            && selected_penalty == &model.selected_penalty
                            && prediction.in_sample == row.cohort.in_sample
                            && prediction.label_use_eligible == row.cohort.label_use_eligible
                            && prediction.input_exclusions == row.cohort.prediction_exclusions,
                        "comparison_report_linear_prediction"
                    );
                    root(prediction, COMPARISON_LINEAR_VERSION, true)?;
                    if let Some(transformed) = &prediction.transformed {
                        root(transformed, COMPARISON_SCALING_VERSION, true)?;
                    }
                }
                ComparisonTriggerPrediction::PreparationFailure {
                    model_hash,
                    tuning_hash,
                    ..
                } => {
                    ensure!(
                        row.baseline != ResearchBaseline::B0
                            && model_hash == &model.model_hash
                            && Some(tuning_hash) == model.tuning_hash.as_ref(),
                        "comparison_report_prediction_failure"
                    );
                }
            }
        }
    }
    ensure!(
        exclusions.index == page.index
            && exclusions.input_page == ordinal
            && exclusions.next_input_page == next
            && exclusions.source_content_hash == body.source_content_hash
            && exclusions.scanned_samples == body.samples.len()
            && exclusions.filter == ComparisonExclusionFilter::default(),
        "comparison_report_exclusion_context"
    );
    let mut actual = exclusions.samples.iter();
    for original in &body.samples {
        let wanted: Vec<_> = original.triggers.iter().filter(|r| excluded(r)).collect();
        if wanted.is_empty() {
            continue;
        }
        let row = actual
            .next()
            .ok_or_else(|| anyhow::anyhow!("comparison_report_missing_exclusion"))?;
        ensure!(
            row.ordinal == original.ordinal
                && row.original_sample_hash == original.original_sample_hash
                && row.feature_row_hash == original.feature_row_hash
                && row.snapshot_id == original.snapshot_id
                && row.episode_id == original.episode_id
                && row.triggers.iter().collect::<Vec<_>>() == wanted,
            "comparison_report_exclusion_projection"
        );
    }
    ensure!(actual.next().is_none(), "comparison_report_extra_exclusion");
    Ok(())
}
