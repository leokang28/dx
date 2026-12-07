//! Complete read-only bodies bound to the actual fixed publication directory.
use super::{
    comparison_b0_preparation::prepare_comparison_b0,
    comparison_linear_preparation::prepare_comparison_candidates,
    comparison_model::freeze_comparison_model,
    comparison_model_publication::ComparisonModelReadRepository,
    comparison_model_restoration::{OwnedModel, RestoredComparisonModel},
    comparison_queries::{ComparisonQueryRepository, ComparisonReadContext, ComparisonUnitIndex},
    comparison_runs::{ComparisonRegistration, ComparisonRepository},
    comparison_samples::size,
    comparison_statistics_restoration::{
        ComparisonPublication, RestoredComparisonTraining, restore_comparison_training,
    },
    comparison_summary_preparation::{
        PreparedComparisonSummary, budget, prepare_comparison_summary,
    },
    comparison_summary_publication::ComparisonSummaryReadRepository,
    comparison_tuning_preparation::prepare_comparison_tuning,
    comparison_work_plan::ComparisonWorkKind,
    error::{AppError, Result},
};
use crate::domain::{
    comparison_rules::ComparisonRules, research_capabilities::ResearchBaseline,
    state_inputs::conflict,
};
use serde::Serialize;
use std::time::{Duration, Instant};

/// Complete original numeric inputs and actual publication, not JSON execution authority.
/// ```compile_fail
/// let _: dx::application::comparison_body_queries::ComparisonModelView = serde_json::from_str("{}").unwrap();
/// ```
#[derive(Debug, Serialize)]
pub struct ComparisonModelView {
    pub context: ComparisonReadContext,
    pub index: ComparisonUnitIndex,
    pub training: RestoredComparisonTraining,
    pub model: RestoredComparisonModel,
}

/// Serialized summary is exactly the original full body; its runtime proof stays private.
/// ```compile_fail
/// let _: dx::application::comparison_body_queries::ComparisonSummaryView = serde_json::from_str("{}").unwrap();
/// ```
/// Prepared statistics alone do not prove that the final body was actually published.
/// ```compile_fail
/// use dx::application::{comparison_body_queries::ComparisonSummaryView,
///     comparison_queries::{ComparisonReadContext, ComparisonUnitIndex},
///     comparison_summary_preparation::PreparedComparisonSummary};
/// fn cannot_fabricate(context: ComparisonReadContext, index: ComparisonUnitIndex,
///     summary: PreparedComparisonSummary) -> ComparisonSummaryView {
///     ComparisonSummaryView { context, index, summary }
/// }
/// ```
#[derive(Debug, Serialize)]
pub struct ComparisonSummaryView {
    pub context: ComparisonReadContext,
    pub index: ComparisonUnitIndex,
    pub summary: PreparedComparisonSummary,
    /// The actual final body and receipt were checked by the repository, not merely prepared.
    #[serde(skip)]
    publication: ComparisonPublication,
}
impl ComparisonSummaryView {
    pub(super) fn publication(&self) -> &ComparisonPublication {
        &self.publication
    }
}

async fn selected<R: ComparisonQueryRepository + ComparisonRepository + Sync>(
    repository: &R,
    context: &ComparisonReadContext,
    baseline: Option<ResearchBaseline>,
    check: &(dyn Fn() -> Result<()> + Sync),
) -> Result<(ComparisonRegistration, ComparisonUnitIndex, usize)> {
    check()?;
    context.validate()?;
    let view = repository.comparison_fixed_view(context).await?;
    check()?;
    let index = view
        .units
        .into_iter()
        .find(|entry| match (&entry.unit.work, baseline) {
            (
                ComparisonWorkKind::Model {
                    baseline: actual, ..
                },
                Some(expected),
            ) => *actual == expected,
            (ComparisonWorkKind::Summary, None) => true,
            _ => false,
        })
        .ok_or(AppError::NotFound)?;
    // Release the directory's original metadata before the bounded body restoration.
    drop(view.original);
    drop(view.configuration);
    drop(view.cohorts);
    drop(view.plan);
    drop(view.context);
    let reg = repository.comparison_registration(context.job_id).await?;
    check()?;
    if reg.registered_at() != context.registered_at
        || reg.header().content_hash() != context.header_hash
        || reg.header().plan().build_fingerprint != context.build_fingerprint
        || reg.request().business_hash(&context.build_fingerprint)? != context.business_hash
        || reg.request().rules.content_hash()? != context.rule_hash
        || reg.header().plan().units().get(index.unit.ordinal) != Some(&index.unit)
    {
        return Err(conflict("comparison_body_context").into());
    }
    let reserved = budget(
        ComparisonRules::baseline().maximum_frozen_bytes,
        &[
            size(
                &(context, &index),
                ComparisonRules::baseline().maximum_frozen_bytes,
            )?,
            512,
        ],
    )?;
    Ok((reg, index, reserved))
}
pub(super) fn check_publication(
    reg: &ComparisonRegistration,
    context: &ComparisonReadContext,
    index: &ComparisonUnitIndex,
    actual: &ComparisonPublication,
    root: &str,
) -> Result<()> {
    actual.validate_binding(reg, index.unit.ordinal, root)?;
    if index.content_hash != root
        || actual.committed_at.max(actual.receipt_committed_at) != index.available_at
        || index.available_at > context.read_as_of
    {
        return Err(conflict("comparison_body_publication").into());
    }
    Ok(())
}

pub async fn read_comparison_model<
    R: ComparisonQueryRepository + ComparisonModelReadRepository + Sync,
>(
    repository: &R,
    context: &ComparisonReadContext,
    baseline: ResearchBaseline,
    check: &(dyn Fn() -> Result<()> + Sync),
) -> Result<ComparisonModelView> {
    let timeout = Duration::from_secs(300);
    let deadline = Instant::now() + timeout;
    let check = || {
        check()?;
        if Instant::now() >= deadline {
            Err(AppError::WorkTimeout)
        } else {
            Ok(())
        }
    };
    // Own the large restoration future on the heap so callers do not carry it
    // through every nested repository poll. Timeout still drops this same work.
    tokio::time::timeout(
        timeout,
        Box::pin(async {
            let (reg, index, reserved) =
                selected(repository, context, Some(baseline), &check).await?;
            let maximum = reg.request().rules.maximum_frozen_bytes;
            let training = restore_comparison_training(repository, &reg, reserved, &check).await?;
            let extra = budget(maximum, &[reserved, size(&training, maximum)?])?;
            let owned = if baseline == ResearchBaseline::B0 {
                OwnedModel::B0 {
                    prepared: Box::new(
                        prepare_comparison_b0(repository, &reg, extra, &check).await?,
                    ),
                }
            } else {
                let candidates =
                    prepare_comparison_candidates(repository, &reg, baseline, extra, &check)
                        .await?;
                let tuning =
                    prepare_comparison_tuning(repository, &reg, &candidates, extra, &check).await?;
                OwnedModel::Linear {
                    candidates: Box::new(candidates),
                    tuning: Box::new(tuning),
                }
            };
            let extra = budget(maximum, &[reserved, size(training.publication(), maximum)?])?;
            let (actual, root) = {
                let frozen = freeze_comparison_model(
                    &reg,
                    training.training(),
                    owned.input(),
                    extra,
                    &check,
                )?;
                let actual = repository
                    .comparison_model_publication(&reg, training.training(), &frozen, extra)
                    .await?;
                check_publication(&reg, context, &index, &actual, frozen.content_hash())?;
                (actual, frozen.content_hash().to_owned())
            };
            // The original Train must remain the same actual first publication too.
            let held = budget(
                maximum,
                &[
                    reserved,
                    size(&(&owned, &actual, &root, training.publication()), maximum)?,
                    512,
                ],
            )?;
            let first = repository
                .comparison_training_publication(&reg, training.training(), held)
                .await?;
            if &first != training.publication() {
                return Err(conflict("comparison_body_training").into());
            }
            check()?;
            let model = RestoredComparisonModel::published(owned, actual, root);
            let result = ComparisonModelView {
                context: context.clone(),
                index,
                training,
                model,
            };
            budget(
                maximum,
                &[
                    size(&reg, maximum)?,
                    size(&result, maximum)?,
                    size(&result, maximum)?,
                    512,
                ],
            )?;
            Ok(result)
        }),
    )
    .await
    .map_err(|_| AppError::WorkTimeout)?
}

pub async fn read_comparison_summary<
    R: ComparisonQueryRepository + ComparisonSummaryReadRepository + Sync,
>(
    repository: &R,
    context: &ComparisonReadContext,
    check: &(dyn Fn() -> Result<()> + Sync),
) -> Result<ComparisonSummaryView> {
    let timeout = Duration::from_secs(300);
    let deadline = Instant::now() + timeout;
    let check = || {
        check()?;
        if Instant::now() >= deadline {
            Err(AppError::WorkTimeout)
        } else {
            Ok(())
        }
    };
    tokio::time::timeout(
        timeout,
        Box::pin(async {
            let (reg, index, reserved) = selected(repository, context, None, &check).await?;
            let summary = prepare_comparison_summary(repository, &reg, reserved, &check).await?;
            check()?;
            let actual = repository
                .comparison_summary_publication(&reg, &summary, reserved)
                .await?;
            check_publication(&reg, context, &index, &actual, summary.content_hash())?;
            check()?;
            let maximum = reg.request().rules.maximum_frozen_bytes;
            budget(
                maximum,
                &[
                    reserved,
                    size(&reg, maximum)?,
                    summary.retained_bytes(maximum)?,
                    size(&summary, maximum)?,
                    size(&actual, maximum)?,
                ],
            )?;
            Ok(ComparisonSummaryView {
                context: context.clone(),
                index,
                summary,
                publication: actual,
            })
        }),
    )
    .await
    .map_err(|_| AppError::WorkTimeout)?
}

/// Reuse a physically restored fixed origin while its complete caller state remains live.
pub(crate) async fn read_comparison_summary_from_origin<
    R: ComparisonSummaryReadRepository + Sync,
>(
    repository: &R,
    origin: &super::comparison_queries::ComparisonReadOrigin,
    reserved: usize,
    check: &(dyn Fn() -> Result<()> + Sync),
) -> Result<ComparisonSummaryView> {
    check()?;
    let view = origin.view();
    if view.partial || view.original.partial {
        return Err(conflict("comparison_summary_complete_origin").into());
    }
    let reg = origin.registration();
    let index = view
        .units
        .last()
        .filter(|e| e.unit.work == ComparisonWorkKind::Summary)
        .ok_or_else(|| conflict("comparison_summary_complete_origin"))?;
    let summary = prepare_comparison_summary(repository, reg, reserved, check).await?;
    check()?;
    let actual = repository
        .comparison_summary_publication(reg, &summary, reserved)
        .await?;
    check_publication(reg, &view.context, index, &actual, summary.content_hash())?;
    let maximum = reg.request().rules.maximum_frozen_bytes;
    budget(
        maximum,
        &[
            reserved,
            size(reg, maximum)?,
            summary.retained_bytes(maximum)?,
            size(&summary, maximum)?,
            size(&actual, maximum)?,
        ],
    )?;
    check()?;
    Ok(ComparisonSummaryView {
        context: view.context.clone(),
        index: index.clone(),
        summary,
        publication: actual,
    })
}
