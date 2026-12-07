//! Coordinate the original source scans in one physical RR snapshot and cumulative budget.
use super::{
    comparison_read_meter::ComparisonReadMeter,
    facts::PgStore,
    validation_history_snapshot::{HistoryAnchor, HistorySnapshot},
};
use crate::{
    application::{
        comparison_samples::size,
        comparison_summary_preparation::budget,
        error::Result,
        validation_registered_sources::RegistrationSourceCheck,
        validation_registration_scope::ValidationRegistrationScopes,
        validation_research_input_history::space,
        validation_source_history::{
            ValidationSourceHistory, ValidationSourceHistoryQuery,
            ValidationSourceHistoryRepository,
        },
    },
    domain::{policy::content_hash, state_inputs::conflict, validation_rules::ValidationRules},
};
use std::{
    sync::Arc,
    time::{Duration, Instant},
};

#[path = "validation_prior_scan_history.rs"]
mod prior_scans;

impl ValidationSourceHistoryRepository for PgStore {
    async fn validation_source_history(
        &self,
        query: ValidationSourceHistoryQuery<'_>,
        check: RegistrationSourceCheck<'_>,
    ) -> Result<ValidationSourceHistory> {
        check()?;
        if !(1..=300).contains(&query.timeout_seconds) || self.comparison_read_meter.is_some() {
            return Err(conflict("validation_source_history_read_scope").into());
        }
        if query.previous_source_bytes < query.scopes.source_bytes_used()
            || query.previous_visits < query.scopes.reference_visits()
        {
            return Err(conflict("validation_source_history_prefix").into());
        }
        let maximum = ValidationRules::baseline().maximum_frozen_bytes;
        let base = space(&[query.reserved_bytes, size(query.scopes, maximum)?, 65536])?;
        let deadline = Instant::now() + Duration::from_secs(query.timeout_seconds.into());
        let meter = Arc::new(ComparisonReadMeter::new(
            query.previous_source_bytes,
            query.previous_visits,
            base,
            deadline,
        )?);
        let bounded = || {
            check()?;
            meter.check()
        };
        let read = Box::pin(async {
            let snapshot =
                HistorySnapshot::begin(&self.pool, meter.clone(), deadline, &bounded).await?;
            let anchor = snapshot
                .anchor(query.scopes, "validation_source_history_protocol")
                .await?;
            let output = read_sources(&snapshot, query.scopes, &anchor, &bounded).await?;
            snapshot.commit().await?;
            bounded()?;
            Ok(output)
        });
        tokio::pin!(read);
        let mut poll = tokio::time::interval(Duration::from_millis(25));
        poll.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
        loop {
            tokio::select! { result=&mut read=>return result, _=poll.tick()=>bounded()?, }
        }
    }
}

/// The full-use coordinator also needs prior reservations in this same snapshot/anchor.
pub(super) async fn read_sources(
    snapshot: &HistorySnapshot<'_>,
    scopes: &ValidationRegistrationScopes,
    anchor: &HistoryAnchor,
    check: RegistrationSourceCheck<'_>,
) -> Result<ValidationSourceHistory> {
    check()?;
    let meter = &snapshot.meter;
    let maximum = ValidationRules::baseline().maximum_frozen_bytes;
    let reservations = Box::new(
        super::validation_reservation_scopes::read(snapshot, scopes, anchor, check).await?,
    );
    let reservation_bytes = size(&reservations, maximum)?;
    let retained_reservations = meter.retain(space(&[
        reservation_bytes,
        reservation_bytes,
        reservation_bytes,
        reservations.retained_extra(),
    ])?)?;
    let prior_scans = prior_scans::read(snapshot, &reservations, anchor, check).await?;
    let proof_bytes = prior_scans::space(prior_scans.len())?;
    let retained_proofs = meter.retain(proof_bytes)?;
    let research = {
        let mut tx = snapshot.tx.lock().await;
        Box::new(
            super::validation_research_input_history::read(&mut tx, scopes, anchor, meter, check)
                .await?,
        )
    };
    let research_bytes = size(&research, maximum)?;
    // Retain all previous material while the comparison scan performs nested original reads.
    let comparisons = {
        let _research = meter.retain(space(&[research_bytes, research_bytes, research_bytes])?)?;
        Box::new(
            super::validation_comparison_model_history::read(
                snapshot,
                scopes,
                anchor,
                budget(
                    ValidationRules::baseline().maximum_total_samples,
                    &[reservations.reservations().len(), research.sources().len()],
                )?,
                check,
            )
            .await?,
        )
    };
    drop(retained_proofs);
    drop(retained_reservations);
    let mut output = ValidationSourceHistory {
        version: "m4-validation-source-history-v7",
        prior_scans,
        reservations,
        research,
        comparisons,
        catalog: Vec::new(),
        content_hash: "0".repeat(64),
        retained: 0,
        source_bytes: 0,
        visits: 0,
    };
    check()?;
    let original_bytes = size(&output, maximum)?;
    output.catalog = {
        let _original = meter.retain(space(&[
            original_bytes,
            original_bytes,
            original_bytes,
            output.reservations.retained_extra(),
            proof_bytes,
        ])?)?;
        super::validation_history_catalog::read(snapshot, &output, anchor, check).await?
    };
    let bytes = size(&output, maximum)?;
    output.retained = space(&[
        meter.reserved(),
        bytes,
        bytes,
        bytes,
        output.reservations.retained_extra(),
        proof_bytes,
    ])?;
    // Canonical hashing copies the old ledger trees only for this call. Do not
    // carry that peak into the subsequent use/child projections.
    space(&[output.retained, output.reservations.retained_extra()])?;
    output.content_hash = content_hash(&output)?;
    (output.source_bytes, output.visits) = meter.totals()?;
    check()?;
    Ok(output)
}
