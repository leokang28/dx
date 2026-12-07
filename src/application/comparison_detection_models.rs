//! Audit immutable model inputs against the complete frozen feature ledger, without refitting.
use super::{
    comparison_samples::{ComparisonFeatureLedger, ComparisonSampleFeatures, size},
    error::Result,
    research_queries::ResearchView,
};
use crate::domain::{
    comparison_b0::{ComparisonB0Builder, ComparisonB0Input, ComparisonB0Model},
    comparison_cohorts::ComparisonCohortInput,
    comparison_linear::ComparisonLinearCandidates,
    comparison_models::ComparisonModelSchema,
    comparison_rules::ComparisonRules,
    comparison_scaling::{ComparisonScalingBuilder, ComparisonScalingInput},
    comparison_statistics::{
        ComparisonStatistics, ComparisonStatisticsBatch, ComparisonStatisticsContext,
        ComparisonStatisticsInput,
    },
    comparison_trigger::ComparisonTriggerModel,
    comparison_tuning::ComparisonTuningSelection,
    research_capabilities::ResearchBaseline,
    state_inputs::conflict,
};
use serde::Serialize;

/// Runtime-created immutable artifacts; persisted JSON must first be reconstituted and verified.
#[derive(Clone, Copy, Serialize)]
pub struct ComparisonLinearInputProof<'a> {
    pub model: &'a ComparisonLinearCandidates,
    pub selection: &'a ComparisonTuningSelection,
    pub statistics: &'a ComparisonStatistics,
    pub batches: &'a [ComparisonStatisticsBatch],
}
#[derive(Clone, Copy, Serialize)]
pub struct ComparisonDetectionModels<'a> {
    pub b0: &'a ComparisonB0Model,
    /// Exact B1..B6 order; an unavailable model still has an immutable proof.
    pub linear: &'a [ComparisonLinearInputProof<'a>],
}

pub(super) fn input(row: &ComparisonSampleFeatures) -> ComparisonCohortInput<'_> {
    ComparisonCohortInput {
        context: &row.original.context,
        cells: &row.cells,
        isolation: &row.original.isolation,
        label: row.original.outcome.label.as_ref(),
    }
}
fn scaling(rows: &[ComparisonSampleFeatures]) -> Vec<ComparisonScalingInput<'_>> {
    rows.iter()
        .map(|row| ComparisonScalingInput {
            ordinal: row.original.ordinal,
            row: input(row),
        })
        .collect()
}
impl<'a> ComparisonDetectionModels<'a> {
    pub(super) fn triggers(&self) -> Vec<ComparisonTriggerModel<'a>> {
        std::iter::once(ComparisonTriggerModel::B0(self.b0))
            .chain(
                self.linear
                    .iter()
                    .map(|proof| ComparisonTriggerModel::Linear {
                        model: proof.model,
                        selection: proof.selection,
                    }),
            )
            .collect()
    }

    pub(super) fn validate(
        &self,
        view: &ResearchView,
        features: &ComparisonFeatureLedger,
        schema: &ComparisonModelSchema,
        rules: &ComparisonRules,
    ) -> Result<()> {
        if self.linear.len() != 6 {
            return Err(conflict("comparison_detection_models").into());
        }
        // A bounded proof inventory is audited one model at a time. No quadratic matrices rebuilt.
        size(&(features, self.b0), rules.maximum_frozen_bytes)?;
        let config = &view.configuration;
        let mut b0 = ComparisonB0Builder::new(
            &view.capabilities,
            &config.target,
            config.track,
            features.samples.len(),
            rules,
        )?;
        for rows in features.samples.chunks(rules.statistics_batch_size) {
            b0.accept(
                &rows
                    .iter()
                    .map(|row| ComparisonB0Input {
                        ordinal: row.original.ordinal,
                        row: input(row),
                    })
                    .collect::<Vec<_>>(),
                &features.sources,
            )?;
        }
        if b0.finish()? != *self.b0 {
            return Err(conflict("comparison_detection_b0_inputs").into());
        }
        for (baseline, proof) in ResearchBaseline::ALL[1..].iter().zip(self.linear) {
            size(&(features, proof), rules.maximum_frozen_bytes)?;
            if proof.model.scaler().baseline() != *baseline
                || proof.model.scaler().track() != config.track
                || proof.batches.len()
                    != features.samples.len().div_ceil(rules.statistics_batch_size)
            {
                return Err(conflict("comparison_detection_linear_inputs").into());
            }
            let mut scaler = ComparisonScalingBuilder::new(
                schema,
                config.track,
                *baseline,
                features.samples.len(),
                rules,
            )?;
            for rows in features.samples.chunks(rules.statistics_batch_size) {
                scaler.accept(&scaling(rows), &features.sources)?;
            }
            if scaler.finish()? != *proof.model.scaler() {
                return Err(conflict("comparison_detection_training_transform").into());
            }
            let context = ComparisonStatisticsContext {
                schema,
                scaler: proof.model.scaler(),
                target: &config.target,
                expected_samples: features.samples.len(),
                rules,
            };
            proof.model.validate_statistics(context, proof.statistics)?;
            proof.selection.selected_candidate(proof.model)?;
            for (index, rows) in features
                .samples
                .chunks(rules.statistics_batch_size)
                .enumerate()
            {
                let inputs: Vec<_> = rows
                    .iter()
                    .map(|row| ComparisonStatisticsInput {
                        sample: ComparisonScalingInput {
                            ordinal: row.original.ordinal,
                            row: input(row),
                        },
                        dependency: &row.original.dependency,
                    })
                    .collect();
                proof.statistics.validate_batch_input(
                    context,
                    index,
                    &proof.batches[index],
                    &inputs,
                )?;
            }
        }
        Ok(())
    }
}
