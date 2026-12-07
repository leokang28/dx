//! Original read contracts sharing one physical read-only transaction and one budget.
//! Nested repository calls release the transaction mutex before re-entering this adapter.
use super::{comparison_read_meter::ComparisonReadMeter, research_batch_reads::limits};
use crate::{
    application::{
        comparison_model::PreparedComparisonModel,
        comparison_model_publication::ComparisonModelReadRepository,
        comparison_model_restoration::RestoredComparisonModels,
        comparison_prediction_preparation::{
            PreparedComparisonPrediction, prepare_comparison_prediction_with_input,
        },
        comparison_prediction_publication::ComparisonPredictionReadRepository,
        comparison_queries::{
            ComparisonQueryRepository, ComparisonReadContext, ComparisonReadOrigin, ComparisonView,
            ComparisonViewRequest,
        },
        comparison_request::ComparisonRequest,
        comparison_runs::{ComparisonInputPage, ComparisonRegistration, ComparisonRepository},
        comparison_samples::size,
        comparison_statistics_preparation::PreparedComparisonStatistics,
        comparison_statistics_restoration::{
            ComparisonPublication, ComparisonStatisticsReadRepository, RestoredComparisonTraining,
        },
        comparison_summary_preparation::PreparedComparisonSummary,
        comparison_summary_publication::ComparisonSummaryReadRepository,
        comparison_training::ComparisonTraining,
        comparison_work_plan::ComparisonWorkKind,
        error::{AppError, Result},
        research_runs::ResearchRegistration,
        validation_registered_sources::RegistrationSourceCheck,
        validation_registration::{ValidationRegistration, ValidationRegistrationQuery},
        validation_registration_scope::ValidationRegistrationScopes,
    },
    domain::{m1_job::M1Job, state_inputs::conflict},
};
use chrono::{DateTime, Utc};
use sqlx::{PgPool, Postgres, Transaction};
use std::{sync::Arc, time::Instant};
use tokio::sync::Mutex;
use uuid::Uuid;

pub(super) struct HistorySnapshot<'a> {
    pub(super) tx: Mutex<Transaction<'static, Postgres>>,
    pub(super) meter: Arc<ComparisonReadMeter>,
    deadline: Instant,
    check: RegistrationSourceCheck<'a>,
}
/// Constructed only after reading the actual revision and original parent in this snapshot.
pub(super) struct HistoryAnchor {
    pub(super) revision: i64,
    pub(super) at: DateTime<Utc>,
}
impl<'a> HistorySnapshot<'a> {
    pub(super) async fn begin(
        pool: &PgPool,
        meter: Arc<ComparisonReadMeter>,
        deadline: Instant,
        check: RegistrationSourceCheck<'a>,
    ) -> Result<Self> {
        check()?;
        meter.check()?;
        let mut tx = pool.begin().await?;
        sqlx::query("SET TRANSACTION ISOLATION LEVEL REPEATABLE READ, READ ONLY")
            .execute(&mut *tx)
            .await?;
        limits(&mut tx).await?;
        let snapshot = Self {
            tx: Mutex::new(tx),
            meter,
            deadline,
            check,
        };
        snapshot.check()?;
        Ok(snapshot)
    }
    pub(super) async fn anchor(
        &self,
        scopes: &ValidationRegistrationScopes,
        field: &'static str,
    ) -> Result<HistoryAnchor> {
        self.check()?;
        // The first data query fixes the RR version and clock before restoring any parent.
        let (revision, at): (i64, DateTime<Utc>) = {
            let mut tx = self.tx.lock().await;
            sqlx::query_as(
                "SELECT revision,clock_timestamp() FROM validation_history_revision WHERE singleton",
            )
            .fetch_one(&mut **tx)
            .await?
        };
        self.meter.charge(32, 1)?;
        let original = self
            .validation_registration(scopes.protocol_id())
            .await
            .map_err(|error| {
                if matches!(error, AppError::NotFound) {
                    conflict(field).into()
                } else {
                    error
                }
            })?;
        if original.document().parent().protocol_hash() != scopes.protocol_hash()
            || original.document().content()["content_hash"].as_str()
                != Some(scopes.preparation_hash())
        {
            return Err(conflict(field).into());
        }
        self.meter.charge(0, original.children().len() + 1)?;
        if original.registered_at() > at
            || original.prepared_at() > at
            || original
                .children()
                .iter()
                .any(|child| child.reserved_at() > at)
        {
            return Err(conflict("validation_history_registration_clock").into());
        }
        self.check()?;
        Ok(HistoryAnchor { revision, at })
    }
    fn check(&self) -> Result<()> {
        (self.check)()?;
        self.meter.check()
    }
    fn reserved(&self, caller: usize) -> usize {
        caller.max(self.meter.reserved())
    }
    pub(super) async fn commit(self) -> Result<()> {
        self.check()?;
        self.tx.into_inner().commit().await?;
        (self.check)()?;
        self.meter.check()
    }
    pub(super) async fn validation_registration(&self, id: Uuid) -> Result<ValidationRegistration> {
        self.check()?;
        let (bytes, visits) = self.meter.totals()?;
        let query = ValidationRegistrationQuery {
            job_id: id,
            reserved_bytes: self.meter.reserved(),
            previous_source_bytes: bytes,
            previous_visits: visits,
            // No new deadline is created: read_in uses this snapshot's check below.
            timeout_seconds: 300,
        };
        let mut tx = self.tx.lock().await;
        let original =
            super::validation_registration_reads::read_in(&mut tx, query, &|| self.check()).await?;
        self.meter.charge(
            original
                .source_bytes_used()
                .checked_sub(bytes)
                .ok_or_else(|| conflict("validation_history_registration_prefix"))?,
            original
                .reference_visits()
                .checked_sub(visits)
                .ok_or_else(|| conflict("validation_history_registration_prefix"))?,
        )?;
        self.check()?;
        Ok(original)
    }
    pub(super) async fn research_registration(&self, id: Uuid) -> Result<ResearchRegistration> {
        self.check()?;
        let mut tx = self.tx.lock().await;
        let original =
            super::research_registration_reads::read(&mut tx, id, Some(&self.meter)).await?;
        self.check()?;
        Ok(original)
    }
    pub(super) async fn origin(
        &self,
        request: &ComparisonViewRequest,
    ) -> Result<ComparisonReadOrigin> {
        self.check()?;
        request.validate()?;
        let reg = self.comparison_registration(request.job_id).await?;
        let units = {
            let mut tx = self.tx.lock().await;
            super::comparison_queries::indices_in(&mut tx, &reg, request, Some(&self.meter)).await?
        };
        self.check()?;
        let origin = ComparisonReadOrigin::new_reserved(
            reg,
            request.read_as_of,
            units,
            self.meter.reserved(),
        )?;
        self.check()?;
        Ok(origin)
    }
}

impl ComparisonRepository for HistorySnapshot<'_> {
    // The existing mixed repository trait is required by original preparation functions.
    // This private adapter has no write implementation or pool escape hatch.
    async fn create_comparison_job(&self, _: &ComparisonRequest) -> Result<M1Job> {
        Err(conflict("validation_history_read_only").into())
    }
    async fn comparison_registration(&self, id: Uuid) -> Result<ComparisonRegistration> {
        self.check()?;
        let mut tx = self.tx.lock().await;
        let request =
            super::comparison_registration_reads::request_in(&mut tx, id, Some(&self.meter))
                .await?;
        let original = {
            let _held = self
                .meter
                .retain(size(&request, self.meter.allowance()?)?)?;
            let registration = super::research_registration_reads::read(
                &mut tx,
                request.original.job_id,
                Some(&self.meter),
            )
            .await?;
            super::research_queries::view_in(
                &mut tx,
                &request.original.request()?,
                &registration,
                Some(&self.meter),
            )
            .await?
        };
        self.check()?;
        let reg = super::comparison_registration_reads::registration_in(
            &mut tx,
            id,
            request,
            original,
            Some(&self.meter),
            self.deadline,
        )
        .await?;
        self.check()?;
        Ok(reg)
    }
    async fn comparison_input_page(
        &self,
        reg: &ComparisonRegistration,
        ordinal: usize,
    ) -> Result<ComparisonInputPage> {
        self.comparison_input_page_reserved(reg, ordinal, 0).await
    }
    async fn comparison_input_page_reserved(
        &self,
        reg: &ComparisonRegistration,
        ordinal: usize,
        reserved: usize,
    ) -> Result<ComparisonInputPage> {
        self.check()?;
        let mut tx = self.tx.lock().await;
        let page = super::comparison_registration_reads::page_in(
            &mut tx,
            reg,
            ordinal,
            reserved,
            Some(&self.meter),
            self.deadline,
        )
        .await?;
        self.check()?;
        Ok(page)
    }
}
impl ComparisonQueryRepository for HistorySnapshot<'_> {
    async fn comparison_view(&self, request: &ComparisonViewRequest) -> Result<ComparisonView> {
        Ok(self.origin(request).await?.into_parts().1)
    }
    async fn comparison_fixed_view(
        &self,
        context: &ComparisonReadContext,
    ) -> Result<ComparisonView> {
        Ok(self.comparison_fixed_origin(context).await?.into_parts().1)
    }
    async fn comparison_fixed_origin(
        &self,
        context: &ComparisonReadContext,
    ) -> Result<ComparisonReadOrigin> {
        let origin = self.origin(&context.request()?).await?;
        if origin.view().context != *context {
            return Err(conflict("comparison_fixed_context").into());
        }
        Ok(origin)
    }
}
impl ComparisonStatisticsReadRepository for HistorySnapshot<'_> {
    async fn comparison_training_publication(
        &self,
        reg: &ComparisonRegistration,
        training: &ComparisonTraining,
        reserved: usize,
    ) -> Result<ComparisonPublication> {
        self.check()?;
        let encoded = super::comparison_statistics_reads::Encoded::new(
            reg,
            training,
            None,
            self.reserved(reserved),
        )?;
        let mut tx = self.tx.lock().await;
        let result =
            super::comparison_statistics_reads::read_in(&mut tx, reg, training, None, &encoded)
                .await?;
        self.check()?;
        Ok(result)
    }
    async fn comparison_statistics_publication(
        &self,
        reg: &ComparisonRegistration,
        training: &RestoredComparisonTraining,
        statistics: &PreparedComparisonStatistics,
        reserved: usize,
    ) -> Result<ComparisonPublication> {
        self.check()?;
        training.validate_registration(reg)?;
        let reserved = crate::application::comparison_summary_preparation::budget(
            reg.request().rules.maximum_frozen_bytes,
            &[
                self.reserved(reserved),
                size(
                    training.publication(),
                    reg.request().rules.maximum_frozen_bytes,
                )?,
                16,
            ],
        )?;
        let encoded = super::comparison_statistics_reads::Encoded::new(
            reg,
            training.training(),
            Some(statistics),
            reserved,
        )?;
        let mut tx = self.tx.lock().await;
        let result = super::comparison_statistics_reads::read_in(
            &mut tx,
            reg,
            training.training(),
            Some((training.publication(), statistics)),
            &encoded,
        )
        .await?;
        self.check()?;
        Ok(result)
    }
}
impl ComparisonModelReadRepository for HistorySnapshot<'_> {
    async fn comparison_model_publication(
        &self,
        reg: &ComparisonRegistration,
        training: &ComparisonTraining,
        model: &PreparedComparisonModel<'_>,
        reserved: usize,
    ) -> Result<ComparisonPublication> {
        self.check()?;
        let encoded = super::comparison_model_reads::Encoded::new(
            reg,
            training,
            model,
            self.reserved(reserved),
        )?;
        let mut tx = self.tx.lock().await;
        let result =
            super::comparison_model_reads::read_in(&mut tx, reg, training, model, &encoded).await?;
        self.check()?;
        Ok(result)
    }
}
impl ComparisonPredictionReadRepository for HistorySnapshot<'_> {
    async fn comparison_published_prediction<'a>(
        &'a self,
        reg: &'a ComparisonRegistration,
        models: &'a RestoredComparisonModels,
        ordinal: usize,
        reserved: usize,
        check: &'a (dyn Fn() -> Result<()> + Sync),
    ) -> Result<(PreparedComparisonPrediction, ComparisonPublication)> {
        let bounded = || {
            check()?;
            self.check()
        };
        bounded()?;
        let reserved = self.reserved(reserved);
        let (prediction, input) = prepare_comparison_prediction_with_input(
            self, reg, models, ordinal, reserved, &bounded,
        )
        .await?;
        let input = input.ok_or_else(|| conflict("comparison_prediction_source"))?;
        let _held = self.meter.retain(size(
            &(&input, &prediction),
            reg.request().rules.maximum_frozen_bytes,
        )?)?;
        let publication = self
            .prediction_publication_from_input(reg, models, &prediction, &input, reserved)
            .await?;
        bounded()?;
        Ok((prediction, publication))
    }

    async fn comparison_prediction_publication(
        &self,
        reg: &ComparisonRegistration,
        models: &RestoredComparisonModels,
        prediction: &PreparedComparisonPrediction,
        reserved: usize,
    ) -> Result<ComparisonPublication> {
        self.check()?;
        let ComparisonWorkKind::Prediction { input_page, .. } = prediction.unit().work else {
            return Err(conflict("comparison_prediction_unit").into());
        };
        let encoded = super::comparison_predictions::Encoded::new(
            self,
            input_page,
            reg,
            models,
            prediction,
            self.reserved(reserved),
        )
        .await?;
        self.check()?;
        let mut tx = self.tx.lock().await;
        let result =
            super::comparison_prediction_reads::read_in(&mut tx, reg, models, prediction, &encoded)
                .await?;
        self.check()?;
        Ok(result)
    }
}

impl HistorySnapshot<'_> {
    pub(super) async fn prediction_publication_from_input(
        &self,
        reg: &ComparisonRegistration,
        models: &RestoredComparisonModels,
        prediction: &PreparedComparisonPrediction,
        input: &ComparisonInputPage,
        reserved: usize,
    ) -> Result<ComparisonPublication> {
        self.check()?;
        let encoded = super::comparison_predictions::Encoded::from_input(
            reg, models, prediction, input, reserved,
        )?;
        self.check()?;
        let mut tx = self.tx.lock().await;
        let publication =
            super::comparison_prediction_reads::read_in(&mut tx, reg, models, prediction, &encoded)
                .await?;
        self.check()?;
        Ok(publication)
    }
}
impl ComparisonSummaryReadRepository for HistorySnapshot<'_> {
    async fn comparison_summary_publication(
        &self,
        reg: &ComparisonRegistration,
        summary: &PreparedComparisonSummary,
        reserved: usize,
    ) -> Result<ComparisonPublication> {
        self.check()?;
        summary.validate_registration(reg)?;
        let reserved = self.reserved(reserved);
        super::comparison_summaries::sources(self, reg, summary, reserved, &|| self.check())
            .await?;
        let encoded = super::comparison_summaries::Encoded::new(reg, summary, reserved)?;
        self.check()?;
        let mut tx = self.tx.lock().await;
        super::comparison_summary_reads::read_in(&mut tx, reg, summary, &encoded, &|| self.check())
            .await
    }
}
