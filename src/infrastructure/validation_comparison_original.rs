//! One complete original, with request-local accounting inherited by every nested repository call.
use super::{
    comparison_read_meter::ComparisonReadMeter, facts::PgStore,
    validation_history_snapshot::HistorySnapshot,
};
use crate::{
    application::{
        comparison_body_queries::read_comparison_summary_from_origin,
        comparison_queries::{ComparisonQueryRepository, ComparisonReadContext},
        comparison_samples::size,
        comparison_summary_preparation::budget,
        error::Result,
        validation_comparison_original::{
            ValidationComparisonOriginal, ValidationComparisonOriginalQuery,
            ValidationComparisonOriginalRepository,
        },
        validation_registered_sources::RegistrationSourceCheck,
    },
    domain::{state_inputs::conflict, validation_rules::ValidationRules},
};
use std::{
    sync::Arc,
    time::{Duration, Instant},
};

impl ValidationComparisonOriginalRepository for PgStore {
    async fn validation_comparison_original(
        &self,
        query: ValidationComparisonOriginalQuery<'_>,
        check: RegistrationSourceCheck<'_>,
    ) -> Result<ValidationComparisonOriginal> {
        check()?;
        query.context.validate()?;
        if !(1..=300).contains(&query.timeout_seconds) || self.comparison_read_meter.is_some() {
            return Err(conflict("validation_original_read_scope").into());
        }
        let maximum = ValidationRules::baseline().maximum_frozen_bytes;
        let base = budget(
            maximum,
            &[query.reserved_bytes, size(query.context, maximum)?, 65536],
        )?;
        let deadline = Instant::now() + Duration::from_secs(query.timeout_seconds.into());
        let meter = Arc::new(ComparisonReadMeter::new(
            query.previous_source_bytes,
            query.previous_visits,
            base,
            deadline,
        )?);
        let bounded_check = || {
            check()?;
            meter.check()
        };
        let read = Box::pin(async {
            let store =
                HistorySnapshot::begin(&self.pool, meter.clone(), deadline, &bounded_check).await?;
            let result = read_in(&store, query.context, &bounded_check).await?;
            store.commit().await?;
            bounded_check()?;
            Ok(result)
        });
        tokio::pin!(read);
        let mut poll = tokio::time::interval(Duration::from_millis(25));
        loop {
            tokio::select! {
                result=&mut read => {bounded_check()?; return result;}
                _=poll.tick()=>bounded_check()?,
            }
        }
    }
}

/// Complete original recovery in the caller's existing snapshot. The shared meter must
/// include the caller, borrowed context and scratch space; no connection/deadline is reset.
pub(super) async fn read_in(
    store: &HistorySnapshot<'_>,
    context: &ComparisonReadContext,
    check: RegistrationSourceCheck<'_>,
) -> Result<ValidationComparisonOriginal> {
    check()?;
    context.validate()?;
    let meter = &store.meter;
    let maximum = ValidationRules::baseline().maximum_frozen_bytes;
    let base = meter.reserved();
    let origin = store.comparison_fixed_origin(context).await?;
    check()?;
    if origin.view().partial || origin.view().original.partial {
        return Err(conflict("validation_complete_original").into());
    }
    let held = meter.retain(size(&(origin.registration(), origin.view()), maximum)?)?;
    let research = store
        .research_registration(origin.view().original.context.job_id)
        .await?;
    drop(held);
    check()?;
    // The original registration is already counted by the original summary implementation.
    let reserved = budget(
        maximum,
        &[
            base,
            size(&research, maximum)?,
            size(origin.view(), maximum)?,
        ],
    )?;
    let summary = read_comparison_summary_from_origin(store, &origin, reserved, check).await?;
    check()?;
    ValidationComparisonOriginal::from_actual(
        origin,
        research,
        summary,
        meter.totals()?,
        base,
        check,
    )
}
