use super::{integrity::*, wire::*};
use crate::{
    application::{comparison_queries::ComparisonView, comparison_work_plan::ComparisonWorkKind},
    domain::{
        comparison_b0::COMPARISON_B0_VERSION, comparison_l2::COMPARISON_L2_VERSION,
        comparison_linear::COMPARISON_LINEAR_VERSION,
        comparison_scaling::COMPARISON_SCALING_VERSION,
        comparison_statistics::COMPARISON_STATISTICS_VERSION,
        comparison_tuning::COMPARISON_TUNING_VERSION, episode_contract::digest,
        policy::content_hash, research_capabilities::ResearchBaseline,
    },
};
use anyhow::{Result, ensure};
use serde::Serialize;
use std::collections::BTreeMap;

#[derive(Serialize)]
pub(super) struct ModelLink {
    pub(super) publication: ComparisonPublicationResponse,
    pub(super) model_hash: String,
    pub(super) tuning_hash: Option<String>,
    pub(super) selected_penalty: Option<String>,
}
#[derive(Default, Serialize)]
pub(super) struct Models {
    pub(super) training: Option<ComparisonPublicationResponse>,
    pub(super) input_page_hashes: Vec<String>,
    pub(super) entries: BTreeMap<ResearchBaseline, ModelLink>,
}
impl Models {
    pub(super) fn accept(
        &mut self,
        view: &ComparisonView,
        payload: &ComparisonModelPayload,
    ) -> Result<()> {
        context(view, &payload.context, &payload.index)?;
        let ComparisonWorkKind::Model { baseline, .. } = payload.index.unit.work else {
            anyhow::bail!("comparison_report_model_unit");
        };
        ensure!(
            !self.entries.contains_key(&baseline),
            "comparison_report_duplicate_model"
        );
        indexed_publication(view, &payload.model.publication, &payload.index)?;
        ensure!(
            payload.model.source_content_hash == payload.index.content_hash,
            "comparison_report_model_root"
        );
        let train = &payload.training.training;
        root(train, "m4-comparison-training-context-v1", false)?;
        publication(view, &payload.training.publication)?;
        ensure!(
            payload.training.publication.ordinal == 0
                && payload.training.publication.content_hash == train.content_hash
                && train.job_id == view.context.job_id
                && train.header_hash == view.context.header_hash
                && train.schema_hash == view.cohorts.model_schema_hash
                && train.track == view.original.configuration.track
                && train.registered_samples == view.original.counts.registered
                && train.input_page_hashes.len() == view.plan.input_pages().len()
                && train.input_page_hashes.iter().all(|v| digest(v))
                && train.scales.keys().copied().collect::<Vec<_>>() == ResearchBaseline::ALL[1..],
            "comparison_report_training"
        );
        if let Some(previous) = &self.training {
            ensure!(
                previous == &payload.training.publication,
                "comparison_report_training_changed"
            );
        }
        for (key, scale) in &train.scales {
            if let ComparisonTrainingScale::Calculated { scaler } = scale {
                root(scaler, COMPARISON_SCALING_VERSION, true)?;
                ensure!(
                    scaler.baseline == *key
                        && scaler.schema_hash == train.schema_hash
                        && scaler.track == train.track,
                    "comparison_report_scaler_binding"
                );
            }
        }
        let (model_hash, tuning_hash, selected_penalty) = match &payload.model.model {
            ComparisonModelPayloadBody::B0 { prepared } => {
                ensure!(
                    baseline == ResearchBaseline::B0,
                    "comparison_report_model_kind"
                );
                root(prepared, "m4-comparison-b0-preparation-v1", false)?;
                ensure!(
                    prepared.job_id == view.context.job_id
                        && prepared.header_hash == view.context.header_hash
                        && prepared.unit == payload.index.unit
                        && prepared.input_page_hashes == train.input_page_hashes,
                    "comparison_report_b0_binding"
                );
                let model = &prepared.model;
                root(model, COMPARISON_B0_VERSION, true)?;
                ensure!(
                    model.schema_hash == train.schema_hash
                        && model.rules_hash == view.context.rule_hash
                        && model.target == view.original.configuration.target
                        && model.track == train.track
                        && model.registered_samples == train.registered_samples
                        && model.original_capability == view.cohorts.model_capabilities[&baseline],
                    "comparison_report_b0_context"
                );
                (model.content_hash.clone(), None, None)
            }
            ComparisonModelPayloadBody::Linear { candidates, tuning } => {
                ensure!(
                    baseline != ResearchBaseline::B0
                        && candidates.version == "m4-comparison-linear-preparation-v1"
                        && candidates.job_id == view.context.job_id
                        && candidates.header_hash == view.context.header_hash
                        && candidates.unit == payload.index.unit
                        && candidates.registered_samples == train.registered_samples
                        && candidates.training_hash == train.content_hash
                        && digest(&candidates.source_content_hash),
                    "comparison_report_candidate_context"
                );
                ensure!(
                    candidates.training_publication.as_ref()
                        == if train.registered_samples == 0 {
                            None
                        } else {
                            Some(&payload.training.publication)
                        },
                    "comparison_report_candidate_training"
                );
                let statistics: Vec<_> = view
                    .units
                    .iter()
                    .filter(|u| matches!(u.unit.work, ComparisonWorkKind::Statistics { .. }))
                    .collect();
                ensure!(
                    candidates.batches.len() == statistics.len(),
                    "comparison_report_statistics_count"
                );
                for (batch, index) in candidates.batches.iter().zip(statistics) {
                    indexed_publication(view, &batch.publication, index)?;
                    let ComparisonWorkKind::Statistics { input_pages, .. } = &index.unit.work
                    else {
                        unreachable!()
                    };
                    let count: usize = input_pages
                        .iter()
                        .map(|i| view.plan.input_pages()[*i].samples)
                        .sum();
                    ensure!(
                        batch.samples == count,
                        "comparison_report_statistics_samples"
                    );
                }
                root(tuning, "m4-comparison-tuning-preparation-v1", false)?;
                ensure!(
                    tuning.job_id == view.context.job_id
                        && tuning.header_hash == view.context.header_hash
                        && tuning.unit == payload.index.unit
                        && tuning.registered_samples == train.registered_samples
                        && tuning.candidates_hash == candidates.source_content_hash
                        && tuning.training_hash == train.content_hash
                        && tuning.input_page_hashes == train.input_page_hashes,
                    "comparison_report_tuning_context"
                );
                match (&candidates.result, &tuning.result) {
                    (
                        ComparisonCandidateResult::NumericalFailure { failure: a },
                        ComparisonTuningResult::CandidateNumericalFailure { failure: b },
                    ) => {
                        ensure!(a == b, "comparison_report_preparation_failure");
                        (
                            candidates.source_content_hash.clone(),
                            Some(tuning.content_hash.clone()),
                            None,
                        )
                    }
                    (
                        ComparisonCandidateResult::Calculated {
                            statistics,
                            candidates: model,
                        },
                        ComparisonTuningResult::Calculated { selection },
                    ) => {
                        root(statistics, COMPARISON_STATISTICS_VERSION, true)?;
                        root(model, COMPARISON_LINEAR_VERSION, true)?;
                        root(selection, COMPARISON_TUNING_VERSION, true)?;
                        ensure!(
                            model.schema_hash == train.schema_hash
                                && model.rules_hash == view.context.rule_hash
                                && model.target == view.original.configuration.target
                                && model.registered_samples == train.registered_samples
                                && model.original_capability
                                    == view.cohorts.model_capabilities[&baseline]
                                && model.scaler.baseline == baseline
                                && model.statistics_hash == statistics.content_hash
                                && statistics.registered_samples == train.registered_samples
                                && selection.model_hash == model.content_hash
                                && selection.statistics_hash == statistics.content_hash
                                && selection.registered_samples == train.registered_samples,
                            "comparison_report_linear_binding"
                        );
                        let ComparisonTrainingScale::Calculated { scaler } =
                            &train.scales[&baseline]
                        else {
                            anyhow::bail!("comparison_report_linear_scale");
                        };
                        ensure!(&model.scaler == scaler, "comparison_report_linear_scale");
                        ensure!(
                            model
                                .candidates
                                .iter()
                                .map(|c| c.penalty.as_str())
                                .collect::<Vec<_>>()
                                == ["0.001", "0.01", "0.1"]
                                && selection
                                    .losses
                                    .iter()
                                    .map(|c| c.penalty.as_str())
                                    .collect::<Vec<_>>()
                                    == ["0.001", "0.01", "0.1"],
                            "comparison_report_penalties"
                        );
                        for candidate in &model.candidates {
                            if let Some(solution) = &candidate.solution {
                                root(solution, COMPARISON_L2_VERSION, true)?;
                                ensure!(
                                    candidate.status == ComparisonCandidateFitStatus::Fitted
                                        && solution.penalty == candidate.penalty
                                        && solution.rules_hash == model.rules_hash
                                        && solution.sample_count
                                            == statistics.training.sample_count
                                        && solution.equation.content_hash
                                            == content_hash(&(
                                                COMPARISON_L2_VERSION,
                                                &solution.equation.matrix,
                                                &solution.equation.right_hand_side
                                            ))?,
                                    "comparison_report_solution"
                                );
                            } else {
                                ensure!(
                                    candidate.status != ComparisonCandidateFitStatus::Fitted,
                                    "comparison_report_missing_solution"
                                );
                            }
                        }
                        ensure!(
                            (selection.status == ComparisonTuningStatus::Selected)
                                == selection.selected_penalty.is_some(),
                            "comparison_report_selection"
                        );
                        if let Some(penalty) = &selection.selected_penalty {
                            ensure!(
                                model.candidates.iter().any(|c| &c.penalty == penalty
                                    && c.status == ComparisonCandidateFitStatus::Fitted),
                                "comparison_report_selected_fit"
                            );
                        }
                        (
                            model.content_hash.clone(),
                            Some(selection.content_hash.clone()),
                            selection.selected_penalty.clone(),
                        )
                    }
                    _ => anyhow::bail!("comparison_report_tuning_failure_kind"),
                }
            }
        };
        self.training = Some(payload.training.publication.clone());
        self.input_page_hashes.clone_from(&train.input_page_hashes);
        self.entries.insert(
            baseline,
            ModelLink {
                publication: payload.model.publication.clone(),
                model_hash,
                tuning_hash,
                selected_penalty,
            },
        );
        Ok(())
    }
    pub(super) fn publications(
        &self,
        actual: &BTreeMap<ResearchBaseline, ComparisonPublicationResponse>,
    ) -> Result<()> {
        ensure!(
            self.entries.len() == 7 && actual.len() == 7,
            "comparison_report_all_models_required"
        );
        for (baseline, expected) in &self.entries {
            ensure!(
                actual.get(baseline) == Some(&expected.publication),
                "comparison_report_model_publication_changed"
            );
        }
        Ok(())
    }
}
