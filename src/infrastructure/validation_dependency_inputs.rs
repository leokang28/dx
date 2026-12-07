//! Reuse the original complete plan/source traversal in one bounded read-only snapshot.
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
        validation_dependency_inputs::{
            ValidationDependencyInputRepository, VerifiedValidationDependencyInputs,
        },
        validation_registered_sources::RegistrationSourceCheck,
        validation_statistics_registration::ValidationStatisticsQuery,
    },
    domain::{state_inputs::conflict, validation_rules::ValidationRules},
};
use std::{
    sync::Arc,
    time::{Duration, Instant},
};

impl ValidationDependencyInputRepository for PgStore {
    async fn validation_dependency_inputs(
        &self,
        query: ValidationStatisticsQuery<'_>,
        check: RegistrationSourceCheck<'_>,
    ) -> Result<VerifiedValidationDependencyInputs> {
        check()?;
        if !(1..=300).contains(&query.timeout_seconds)
            || self.comparison_read_meter.is_some()
            || query.previous_visits < query.expected.reference_visits()
        {
            return Err(conflict("validation_dependency_input_read_scope").into());
        }
        let base = budget(
            ValidationRules::baseline().maximum_frozen_bytes,
            &[query.reserved_bytes, query.expected.retained_bytes(), 65536],
        )?;
        let deadline = Instant::now() + Duration::from_secs(query.timeout_seconds.into());
        let meter = Arc::new(ComparisonReadMeter::new(
            query.previous_source_bytes,
            query.previous_visits,
            base,
            deadline,
        )?);
        checked(
            async {
                let snapshot =
                    HistorySnapshot::begin(&self.pool, meter.clone(), deadline, check).await?;
                let (statistics, sources) =
                    Box::pin(super::validation_statistics_registration::read_in(
                        &snapshot,
                        &query,
                        Some(Selection::Dependencies),
                        check,
                    ))
                    .await?;
                let Some(SelectedSource::Dependencies(sources)) = sources else {
                    return Err(conflict("validation_dependency_input_outcome").into());
                };
                let result =
                    VerifiedValidationDependencyInputs::from_actual(statistics, *sources, check)?;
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
