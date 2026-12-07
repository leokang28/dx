//! Actual plan and selected complete original share one read-only transaction and meter.
use super::validation_statistics_registration::{SelectedSource, Selection};
use super::{
    comparison_read_meter::{ComparisonReadMeter, Retained},
    facts::PgStore,
    validation_history_snapshot::HistorySnapshot,
    validation_input_reads::{PgValidationInputReader, checked},
};
use crate::{
    application::{
        comparison_summary_preparation::budget,
        error::Result,
        validation_input_reads::{ValidationInputReader, ValidationInputUsage},
        validation_registered_sources::RegistrationSourceCheck,
        validation_statistics_inputs::{
            ValidationStatisticsInputQuery, ValidationStatisticsInputReader,
            ValidationStatisticsInputRepository,
        },
        validation_statistics_registration::ValidationStatisticsRegistration,
    },
    domain::{state_inputs::conflict, validation_rules::ValidationRules},
};
use std::{
    sync::Arc,
    time::{Duration, Instant},
};

pub struct PgValidationStatisticsInputReader<'a> {
    // The inner reservation must unwind before the outer plan reservation.
    input: PgValidationInputReader<'a>,
    statistics: ValidationStatisticsRegistration,
    _statistics_held: Retained,
    meter: Arc<ComparisonReadMeter>,
}

impl ValidationStatisticsInputRepository for PgStore {
    type Reader<'a> = PgValidationStatisticsInputReader<'a>;
    async fn statistics_validation_inputs<'a>(
        &'a self,
        query: ValidationStatisticsInputQuery<'_>,
        check: RegistrationSourceCheck<'a>,
    ) -> Result<Self::Reader<'a>> {
        check()?;
        let original = &query.statistics;
        if query.source_index >= original.expected.storage_counts().0
            || !(1..=300).contains(&original.timeout_seconds)
            || self.comparison_read_meter.is_some()
            || original.previous_visits < original.expected.reference_visits()
        {
            return Err(conflict("validation_statistics_input_read_scope").into());
        }
        let base = budget(
            ValidationRules::baseline().maximum_frozen_bytes,
            &[
                original.reserved_bytes,
                original.expected.retained_bytes(),
                65536,
            ],
        )?;
        let deadline = Instant::now() + Duration::from_secs(original.timeout_seconds.into());
        let meter = Arc::new(ComparisonReadMeter::new(
            original.previous_source_bytes,
            original.previous_visits,
            base,
            deadline,
        )?);
        checked(
            async {
                let snapshot =
                    HistorySnapshot::begin(&self.pool, meter.clone(), deadline, check).await?;
                let (statistics, inputs) =
                    Box::pin(super::validation_statistics_registration::read_in(
                        &snapshot,
                        original,
                        Some(Selection::Published(query.source_index)),
                        check,
                    ))
                    .await?;
                let Some(SelectedSource::Published(inputs)) = inputs else {
                    return Err(conflict("validation_statistics_input_source").into());
                };
                let held = meter.retain(statistics.retained_bytes())?;
                let input = PgValidationInputReader::from_verified(snapshot, inputs, check)?;
                input.check()?;
                Ok(PgValidationStatisticsInputReader {
                    input,
                    statistics,
                    _statistics_held: held,
                    meter: meter.clone(),
                })
            },
            &meter,
            check,
        )
        .await
    }
}

impl<'a> ValidationStatisticsInputReader for PgValidationStatisticsInputReader<'a> {
    type Input = PgValidationInputReader<'a>;

    fn input(&self) -> &Self::Input {
        &self.input
    }
    fn statistics(&self) -> &ValidationStatisticsRegistration {
        &self.statistics
    }
    fn account_preparation(&self, additional: ValidationInputUsage) -> Result<()> {
        self.input.check()?;
        self.meter
            .charge(additional.source_bytes, additional.reference_visits)
    }
    async fn close(self) -> Result<ValidationInputUsage> {
        // Keep the outer reservation alive until the original input has closed and dropped.
        let held = self._statistics_held;
        let result = self.input.close().await;
        drop(held);
        result
    }
}
