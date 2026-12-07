//! Actual fixed-prefix prediction reads; one complete model set, one current page.
use super::{
    comparison_body_queries::check_publication,
    comparison_model_restoration::{RestoredComparisonModels, restore_comparison_models},
    comparison_pages::{
        ComparisonExclusionFilter, ComparisonExclusionPage, ComparisonPageRequest,
        ComparisonPredictionPage,
    },
    comparison_prediction_preparation::prepare_comparison_prediction,
    comparison_prediction_publication::ComparisonPredictionReadRepository,
    comparison_queries::{ComparisonQueryRepository, ComparisonReadContext, ComparisonView},
    comparison_runs::ComparisonRegistration,
    comparison_samples::size,
    comparison_summary_preparation::budget,
    comparison_work_plan::ComparisonWorkKind,
    error::{AppError, Result},
};
use crate::domain::comparison_rules::ComparisonRules;
use std::time::{Duration, Instant};

/// An invocation-local read owner, not a deserializable or persistent cache.
/// ```compile_fail
/// let _: dx::application::comparison_page_queries::ComparisonPageReader<'_, dx::infrastructure::facts::PgStore> = serde_json::from_str("{}").unwrap();
/// ```
pub struct ComparisonPageReader<'a, R> {
    repository: &'a R,
    registration: ComparisonRegistration,
    view: ComparisonView,
    models: Option<RestoredComparisonModels>,
    deadline: Instant,
}
impl<R> std::fmt::Debug for ComparisonPageReader<'_, R> {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("ComparisonPageReader")
            .field("context", &self.view.context)
            .finish_non_exhaustive()
    }
}
impl<'a, R: ComparisonQueryRepository + ComparisonPredictionReadRepository + Sync>
    ComparisonPageReader<'a, R>
{
    pub async fn open(
        repository: &'a R,
        context: &ComparisonReadContext,
        check: &(dyn Fn() -> Result<()> + Sync),
    ) -> Result<Self> {
        let timeout = Duration::from_secs(300);
        let deadline = Instant::now() + timeout;
        let check = || {
            check()?;
            before_deadline(deadline)
        };
        tokio::time::timeout(
            timeout,
            Box::pin(async {
                check()?;
                context.validate()?;
                let (registration, view) = repository
                    .comparison_fixed_origin(context)
                    .await?
                    .into_parts();
                check()?;
                let maximum = ComparisonRules::baseline().maximum_frozen_bytes;
                let bytes = size(&view, maximum)?;
                let extra = budget(maximum, &[bytes, bytes, bytes, bytes, 4096])?;
                let models = if view.published_prediction_samples > 0 {
                    Some(restore_comparison_models(repository, &registration, extra, &check).await?)
                } else {
                    // A legitimate empty visible prefix must not require future models.
                    None
                };
                let reader = Self {
                    repository,
                    registration,
                    view,
                    models,
                    deadline,
                };
                budget(maximum, &[extra, reader.retained_bytes()?])?;
                check()?;
                Ok(reader)
            }),
        )
        .await
        .map_err(|_| AppError::WorkTimeout)?
    }
    pub fn view(&self) -> &ComparisonView {
        &self.view
    }
    /// Retained state beyond the directory, for the shared page/collector budget.
    pub fn retained_bytes(&self) -> Result<usize> {
        let maximum = ComparisonRules::baseline().maximum_frozen_bytes;
        budget(
            maximum,
            &[size(&(&self.registration, &self.models), maximum)?, 4096],
        )
    }
    fn operation_reserved(&self, caller_reserved: usize) -> Result<usize> {
        let maximum = ComparisonRules::baseline().maximum_frozen_bytes;
        let view = size(&self.view, maximum)?;
        budget(maximum, &[caller_reserved, view, view, view, view, 4096])
    }
    pub async fn prediction_page(
        &self,
        input_page: usize,
        caller_reserved: usize,
        check: &(dyn Fn() -> Result<()> + Sync),
    ) -> Result<ComparisonPredictionPage> {
        let check = || {
            check()?;
            before_deadline(self.deadline)
        };
        tokio::time::timeout_at(
            tokio::time::Instant::from_std(self.deadline),
            Box::pin(async {
                check()?;
                ComparisonPageRequest {
                    context: self.view.context.clone(),
                    input_page,
                }
                .validate()?;
                let index = self.view.units.iter().find(|u| {
                    matches!(u.unit.work, ComparisonWorkKind::Prediction { input_page: p, .. } if p == input_page)
                }).ok_or(AppError::NotFound)?;
                let models = self.models.as_ref().ok_or(AppError::NotFound)?;
                let reserved = self.operation_reserved(caller_reserved)?;
                let prepared = prepare_comparison_prediction(
                    self.repository, &self.registration, models, index.unit.ordinal, reserved, &check,
                ).await?;
                check()?;
                let publication = self.repository.comparison_prediction_publication(
                    &self.registration, models, &prepared, reserved,
                ).await?;
                check_publication(&self.registration, &self.view.context, index, &publication, prepared.content_hash())?;
                let page = ComparisonPredictionPage::new(
                    &self.view, prepared,
                    budget(ComparisonRules::baseline().maximum_frozen_bytes, &[self.retained_bytes()?, caller_reserved])?,
                    &check,
                )?;
                check()?;
                Ok(page)
            }),
        )
        .await
        .map_err(|_| AppError::WorkTimeout)?
    }
    pub async fn exclusions(
        &self,
        input_page: usize,
        filter: ComparisonExclusionFilter,
        caller_reserved: usize,
        check: &(dyn Fn() -> Result<()> + Sync),
    ) -> Result<ComparisonExclusionPage> {
        let page = self
            .prediction_page(input_page, caller_reserved, check)
            .await?;
        let check = || {
            check()?;
            before_deadline(self.deadline)
        };
        let result = ComparisonExclusionPage::from_predictions(
            &self.view,
            &page,
            filter,
            budget(
                ComparisonRules::baseline().maximum_frozen_bytes,
                &[self.retained_bytes()?, caller_reserved],
            )?,
            &check,
        )?;
        check()?;
        Ok(result)
    }
}
fn before_deadline(deadline: Instant) -> Result<()> {
    if Instant::now() >= deadline {
        Err(AppError::WorkTimeout)
    } else {
        Ok(())
    }
}

pub async fn read_comparison_prediction<
    R: ComparisonQueryRepository + ComparisonPredictionReadRepository + Sync,
>(
    repository: &R,
    request: &ComparisonPageRequest,
    check: &(dyn Fn() -> Result<()> + Sync),
) -> Result<ComparisonPredictionPage> {
    Box::pin(async {
        request.validate()?;
        let reader = ComparisonPageReader::open(repository, &request.context, check).await?;
        reader.prediction_page(request.input_page, 0, check).await
    })
    .await
}
pub async fn read_comparison_exclusions<
    R: ComparisonQueryRepository + ComparisonPredictionReadRepository + Sync,
>(
    repository: &R,
    request: &ComparisonPageRequest,
    filter: ComparisonExclusionFilter,
    check: &(dyn Fn() -> Result<()> + Sync),
) -> Result<ComparisonExclusionPage> {
    Box::pin(async {
        request.validate()?;
        let reader = ComparisonPageReader::open(repository, &request.context, check).await?;
        reader
            .exclusions(request.input_page, filter, 0, check)
            .await
    })
    .await
}
