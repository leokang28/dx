//! Read all original sources in one snapshot; retain one complete source at a time.
use super::{
    comparison_read_meter::ComparisonReadMeter, facts::PgStore,
    validation_history_snapshot::HistorySnapshot,
};
use crate::{
    application::{
        comparison_samples::size,
        comparison_summary_preparation::budget,
        error::{AppError, Result},
        validation_registered_sources::RegistrationSourceCheck,
        validation_registration_scope::{
            ScopeBuilder, ScopeSource, ValidationRegistrationScopeQuery,
            ValidationRegistrationScopeRepository, ValidationRegistrationScopes, tick,
        },
        validation_sources::ValidationSourceSelection,
    },
    domain::{state_inputs::conflict, validation_rules::ValidationRules},
};
use std::{
    sync::Arc,
    time::{Duration, Instant},
};

impl ValidationRegistrationScopeRepository for PgStore {
    async fn validation_registration_scopes(
        &self,
        query: ValidationRegistrationScopeQuery<'_>,
        check: RegistrationSourceCheck<'_>,
    ) -> Result<ValidationRegistrationScopes> {
        check()?;
        if !(1..=300).contains(&query.timeout_seconds) {
            return Err(conflict("validation_registration_scope_timeout").into());
        }
        let deadline = Instant::now() + Duration::from_secs(query.timeout_seconds.into());
        let bounded = || {
            check()?;
            if Instant::now() < deadline {
                Ok(())
            } else {
                Err(AppError::WorkTimeout)
            }
        };
        // Preserve the original admission before acquiring a connection.
        let builder = ScopeBuilder::new(&query, &bounded)?;
        let meter = Arc::new(ComparisonReadMeter::new(
            builder.source_bytes,
            builder.visits,
            query.reserved_bytes,
            deadline,
        )?);
        let read = Box::pin(async {
            let snapshot = HistorySnapshot::begin(&self.pool, meter, deadline, &bounded).await?;
            let result = read_in(&snapshot, builder, &bounded).await?;
            snapshot.commit().await?;
            bounded()?;
            Ok(result)
        });
        tokio::pin!(read);
        let mut poll = tokio::time::interval(Duration::from_millis(25));
        poll.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
        loop {
            tokio::select! {r=&mut read=>return r,_=poll.tick()=>bounded()?,}
        }
    }
}

// A caller restoring old reservations passes the same snapshot and a builder whose
// original registration and prior output remain included in its reserved workspace.
pub(super) async fn read_in(
    snapshot: &HistorySnapshot<'_>,
    mut builder: ScopeBuilder<'_>,
    check: RegistrationSourceCheck<'_>,
) -> Result<ValidationRegistrationScopes> {
    let rules = ValidationRules::baseline();
    let meter = &snapshot.meter;
    charge_prefix(meter, builder.source_bytes, builder.visits)?;
    for index in 0..builder.len() {
        check()?;
        let held = builder.held()?;
        let extra = held
            .checked_sub(meter.reserved())
            .ok_or_else(|| conflict("validation_registration_scope_workspace_prefix"))?;
        let _held = meter.retain(extra)?;
        match builder.source(index)? {
            ValidationSourceSelection::RegisteredRun {
                research,
                research_build_fingerprint,
                ..
            } => {
                let mut remaining = rules.maximum_source_bytes - builder.source_bytes;
                // Keep the original source validation/hash and projection workspaces.
                let mut retained = meter.allowance()? / 4;
                let source = {
                    let mut tx = snapshot.tx.lock().await;
                    super::research_source_index::source_index_at_build(
                        &mut tx,
                        research,
                        research_build_fingerprint,
                        &mut remaining,
                        &mut retained,
                    )
                    .await?
                };
                check()?;
                let mut visits = builder.visits;
                for n in [
                    source.capabilities.days.len(),
                    source.lineage.sources.len(),
                    source.outcomes.labels.len(),
                ] {
                    tick(&mut visits, n, check)?;
                }
                let source_held = budget(
                    rules.maximum_frozen_bytes,
                    &[size(&source, rules.maximum_frozen_bytes)?, 65536],
                )?;
                builder.accept(
                    index,
                    ScopeSource {
                        request: research,
                        source: &source,
                        retained: source_held,
                        bytes: rules.maximum_source_bytes - remaining,
                        visits,
                    },
                    check,
                )?;
            }
            ValidationSourceSelection::RetrospectiveReview { comparison } => {
                let original = {
                    // The public original-body reader charged this same context and scratch.
                    let extra = budget(
                        rules.maximum_frozen_bytes,
                        &[size(comparison, rules.maximum_frozen_bytes)?, 65536],
                    )?;
                    let _context = meter.retain(extra)?;
                    super::validation_comparison_original::read_in(snapshot, comparison, check)
                        .await?
                };
                check()?;
                builder.accept(
                    index,
                    ScopeSource {
                        request: &original.research().request,
                        source: &original.research().prepared.source,
                        retained: original.retained_bytes(),
                        bytes: original.source_bytes_used(),
                        visits: original.reference_visits(),
                    },
                    check,
                )?;
            }
        }
        // Nested original readers already charged their bytes/visits. Only the projection
        // delta joins the meter; the next source inherits it rather than starting again.
        charge_prefix(meter, builder.source_bytes, builder.visits)?;
    }
    let result = builder.finish(check)?;
    charge_prefix(meter, result.source_bytes_used(), result.reference_visits())?;
    check()?;
    Ok(result)
}
fn charge_prefix(meter: &ComparisonReadMeter, bytes: usize, visits: usize) -> Result<()> {
    let used = meter.totals()?;
    meter.charge(
        bytes
            .checked_sub(used.0)
            .ok_or_else(|| conflict("validation_registration_scope_prefix"))?,
        visits
            .checked_sub(used.1)
            .ok_or_else(|| conflict("validation_registration_scope_prefix"))?,
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn scope_projection_synchronizes_only_its_delta_without_resetting_nested_reads() {
        let meter =
            ComparisonReadMeter::new(17, 19, 0, Instant::now() + Duration::from_secs(30)).unwrap();
        charge_prefix(&meter, 23, 29).unwrap();
        assert_eq!(meter.totals().unwrap(), (23, 29));
        charge_prefix(&meter, 23, 29).unwrap();
        assert_eq!(meter.totals().unwrap(), (23, 29));
        // A nested original reader has already consumed this prefix before projection.
        meter.charge(5, 7).unwrap();
        charge_prefix(&meter, 28, 41).unwrap();
        assert_eq!(meter.totals().unwrap(), (28, 41));
        for (bytes, visits) in [(27, 41), (28, 40), (27, 40)] {
            assert_eq!(
                charge_prefix(&meter, bytes, visits).unwrap_err().code(),
                "context_conflict"
            );
            assert_eq!(meter.totals().unwrap(), (28, 41));
        }
    }
}
