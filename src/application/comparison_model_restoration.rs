//! Restore every original committed model before any prediction can consume it.
use super::{
    comparison_b0_preparation::{PreparedComparisonB0, prepare_comparison_b0},
    comparison_linear_preparation::PreparedComparisonCandidates,
    comparison_model::{ComparisonModelInput, freeze_comparison_model},
    comparison_model_publication::ComparisonModelReadRepository,
    comparison_model_recovery_inputs::{self, budget},
    comparison_runs::ComparisonRegistration,
    comparison_samples::size,
    comparison_statistics_restoration::{
        ComparisonPublication, RestoredComparisonTraining, restore_comparison_training,
    },
    comparison_tuning_preparation::PreparedComparisonTuning,
    comparison_work_plan::ComparisonWorkKind,
    error::{AppError, Result},
    history_inputs::capacity,
};
use crate::domain::{
    policy::content_hash, research_capabilities::ResearchBaseline, state_inputs::conflict,
};
use serde::Serialize;
use std::{
    collections::BTreeMap,
    time::{Duration, Instant},
};
use uuid::Uuid;

#[derive(Debug, Serialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub(super) enum OwnedModel {
    B0 {
        prepared: Box<PreparedComparisonB0>,
    },
    Linear {
        candidates: Box<PreparedComparisonCandidates>,
        tuning: Box<PreparedComparisonTuning>,
    },
}
impl OwnedModel {
    pub(super) fn input(&self) -> ComparisonModelInput<'_> {
        match self {
            Self::B0 { prepared } => ComparisonModelInput::B0 { prepared },
            Self::Linear { candidates, tuning } => {
                ComparisonModelInput::Linear { candidates, tuning }
            }
        }
    }
}

/// Complete original preparation and the actual first publication, never JSON authority.
/// ```compile_fail
/// let _: dx::application::comparison_model_restoration::RestoredComparisonModel = serde_json::from_str("{}").unwrap();
/// ```
#[derive(Debug, Serialize)]
pub struct RestoredComparisonModel {
    model: OwnedModel,
    publication: ComparisonPublication,
    content_hash: String,
}
impl RestoredComparisonModel {
    pub(super) fn published(
        model: OwnedModel,
        publication: ComparisonPublication,
        content_hash: String,
    ) -> Self {
        Self {
            model,
            publication,
            content_hash,
        }
    }
    pub fn model(&self) -> ComparisonModelInput<'_> {
        self.model.input()
    }
    pub fn publication(&self) -> &ComparisonPublication {
        &self.publication
    }
    pub fn content_hash(&self) -> &str {
        &self.content_hash
    }
}

/// Private complete-set authority, reusable across bounded prediction pages.
/// ```compile_fail
/// let _: dx::application::comparison_model_restoration::RestoredComparisonModels = serde_json::from_str("{}").unwrap();
/// ```
#[derive(Debug, Serialize)]
pub struct RestoredComparisonModels {
    version: String,
    job_id: Uuid,
    header_hash: String,
    training: RestoredComparisonTraining,
    models: BTreeMap<ResearchBaseline, RestoredComparisonModel>,
    content_hash: String,
}
impl RestoredComparisonModels {
    pub fn training(&self) -> &RestoredComparisonTraining {
        &self.training
    }
    pub fn models(&self) -> &BTreeMap<ResearchBaseline, RestoredComparisonModel> {
        &self.models
    }
    pub fn content_hash(&self) -> &str {
        &self.content_hash
    }
    pub fn retained_bytes(&self, maximum: usize) -> Result<usize> {
        size(self, maximum)
    }
    pub fn validate_registration(&self, reg: &ComparisonRegistration) -> Result<()> {
        self.training.validate_registration(reg)?;
        if self.job_id != reg.job_id()
            || self.header_hash != reg.header().content_hash()
            || self.models.keys().copied().collect::<Vec<_>>() != ResearchBaseline::ALL
        {
            return Err(conflict("comparison_model_restoration_set").into());
        }
        for (&baseline, value) in &self.models {
            let input = value.model();
            input.validate(reg, self.training.training())?;
            if !matches!(input.unit().work,ComparisonWorkKind::Model{baseline:b,..} if b==baseline)
            {
                return Err(conflict("comparison_model_restoration_unit").into());
            }
            value
                .publication
                .validate_binding(reg, input.unit().ordinal, &value.content_hash)?;
        }
        Ok(())
    }
}

pub async fn restore_comparison_models<R: ComparisonModelReadRepository + Sync>(
    repository: &R,
    reg: &ComparisonRegistration,
    reserved_bytes: usize,
    check: &(dyn Fn() -> Result<()> + Sync),
) -> Result<RestoredComparisonModels> {
    let timeout = Duration::from_secs(reg.request().retry.unit_timeout_seconds.into());
    let deadline = Instant::now() + timeout;
    let check = || {
        check()?;
        if Instant::now() >= deadline {
            return Err(AppError::WorkTimeout);
        }
        Ok(())
    };
    tokio::time::timeout(timeout, restore(repository, reg, reserved_bytes, &check))
        .await
        .map_err(|_| AppError::WorkTimeout)?
}
async fn restore<R: ComparisonModelReadRepository + Sync>(
    repository: &R,
    reg: &ComparisonRegistration,
    reserved: usize,
    check: &(dyn Fn() -> Result<()> + Sync),
) -> Result<RestoredComparisonModels> {
    check()?;
    let maximum = reg
        .request()
        .rules
        .maximum_frozen_bytes
        .checked_sub(reserved)
        .ok_or_else(|| capacity("comparison_model_restoration_workspace"))?;
    let training = restore_comparison_training(repository, reg, reserved, check).await?;
    let b0 = prepare_comparison_b0(
        repository,
        reg,
        budget(
            reg.request().rules.maximum_frozen_bytes,
            &[reserved, size(&training, maximum)?],
        )?,
        check,
    )
    .await?;
    let mut models = BTreeMap::new();
    let extra = budget(
        reg.request().rules.maximum_frozen_bytes,
        &[reserved, size(training.publication(), maximum)?, 256],
    )?;
    let frozen = freeze_comparison_model(
        reg,
        training.training(),
        ComparisonModelInput::B0 { prepared: &b0 },
        extra,
        check,
    )?;
    let publication = repository
        .comparison_model_publication(reg, training.training(), &frozen, extra)
        .await?;
    publication.validate_binding(reg, frozen.unit().ordinal, frozen.content_hash())?;
    let root = frozen.content_hash().to_owned();
    models.insert(
        ResearchBaseline::B0,
        RestoredComparisonModel {
            model: OwnedModel::B0 {
                prepared: Box::new(b0),
            },
            publication,
            content_hash: root,
        },
    );
    check()?;
    let extra = budget(
        reg.request().rules.maximum_frozen_bytes,
        &[reserved, size(&models, maximum)?, 256],
    )?;
    let mut candidates =
        comparison_model_recovery_inputs::candidates(repository, reg, &training, extra, check)
            .await?;
    let mut tuning = comparison_model_recovery_inputs::tuning(
        repository,
        reg,
        &training,
        &candidates,
        extra,
        check,
    )
    .await?;
    for &baseline in &ResearchBaseline::ALL[1..] {
        check()?;
        let current = candidates
            .remove(&baseline)
            .ok_or_else(|| conflict("comparison_model_restoration_missing_candidate"))?;
        let selected = tuning
            .remove(&baseline)
            .ok_or_else(|| conflict("comparison_model_restoration_missing_tuning"))?;
        let extra = budget(
            reg.request().rules.maximum_frozen_bytes,
            &[
                reserved,
                size(
                    &(&models, &candidates, &tuning, training.publication()),
                    maximum,
                )?,
                512,
            ],
        )?;
        let frozen = freeze_comparison_model(
            reg,
            training.training(),
            ComparisonModelInput::Linear {
                candidates: &current,
                tuning: &selected,
            },
            extra,
            check,
        )?;
        let publication = repository
            .comparison_model_publication(reg, training.training(), &frozen, extra)
            .await?;
        publication.validate_binding(reg, frozen.unit().ordinal, frozen.content_hash())?;
        let root = frozen.content_hash().to_owned();
        models.insert(
            baseline,
            RestoredComparisonModel {
                model: OwnedModel::Linear {
                    candidates: Box::new(current),
                    tuning: Box::new(selected),
                },
                publication,
                content_hash: root,
            },
        );
        check()?;
        tokio::task::yield_now().await;
    }
    let mut result = RestoredComparisonModels {
        version: "m4-comparison-restored-models-v1".into(),
        job_id: reg.job_id(),
        header_hash: reg.header().content_hash().into(),
        training,
        models,
        content_hash: String::new(),
    };
    let bytes = size(&result, maximum)?;
    budget(maximum, &[bytes, bytes, bytes, size(reg, maximum)?])?;
    result.content_hash = content_hash(&result)?;
    result.validate_registration(reg)?;
    check()?;
    Ok(result)
}
