//! Retain the original terminal fact from the complete plan's existing read-only RR.
use super::{
    comparison_read_meter::ComparisonReadMeter,
    facts::PgStore,
    validation_history_snapshot::HistorySnapshot,
    validation_input_reads::checked,
    validation_statistics_registration::{SelectedSource, Selection},
};
use crate::{
    application::{
        comparison_summary_preparation::budget,
        error::Result,
        validation_failed_source::{
            ValidationFailedSourceQuery, ValidationFailedSourceRepository,
            VerifiedValidationFailedSource,
        },
        validation_registered_sources::RegistrationSourceCheck,
    },
    domain::{state_inputs::conflict, validation_rules::ValidationRules},
};
use std::{
    sync::Arc,
    time::{Duration, Instant},
};

impl ValidationFailedSourceRepository for PgStore {
    async fn validation_failed_source(
        &self,
        query: ValidationFailedSourceQuery<'_>,
        check: RegistrationSourceCheck<'_>,
    ) -> Result<VerifiedValidationFailedSource> {
        check()?;
        let q = &query.statistics;
        if query.source_index >= q.expected.storage_counts().0
            || !(1..=300).contains(&q.timeout_seconds)
            || self.comparison_read_meter.is_some()
            || q.previous_visits < q.expected.reference_visits()
        {
            return Err(conflict("validation_failed_source_read_scope").into());
        }
        let base = budget(
            ValidationRules::baseline().maximum_frozen_bytes,
            &[q.reserved_bytes, q.expected.retained_bytes(), 65536],
        )?;
        let deadline = Instant::now() + Duration::from_secs(q.timeout_seconds.into());
        let meter = Arc::new(ComparisonReadMeter::new(
            q.previous_source_bytes,
            q.previous_visits,
            base,
            deadline,
        )?);
        checked(
            async {
                let snapshot =
                    HistorySnapshot::begin(&self.pool, meter.clone(), deadline, check).await?;
                let (statistics, source) =
                    Box::pin(super::validation_statistics_registration::read_in(
                        &snapshot,
                        q,
                        Some(Selection::Failed(query.source_index)),
                        check,
                    ))
                    .await?;
                let Some(SelectedSource::Failed(failure)) = source else {
                    return Err(conflict("validation_failed_source_outcome").into());
                };
                let result = VerifiedValidationFailedSource::from_actual(
                    statistics,
                    query.source_index,
                    failure,
                )?;
                let _held = meter.retain(result.retained_bytes())?;
                snapshot.commit().await?;
                check()?;
                Ok(result)
            },
            &meter,
            check,
        )
        .await
    }
}
