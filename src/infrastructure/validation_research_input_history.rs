//! Original research inputs and complete actual publications, in one bounded physical snapshot.
use super::{
    comparison_read_meter::ComparisonReadMeter,
    facts::PgStore,
    validation_history_snapshot::{HistoryAnchor, HistorySnapshot},
};
use crate::{
    application::{
        comparison_samples::size,
        error::{AppError, Result},
        history_inputs::capacity,
        validation_registered_sources::RegistrationSourceCheck,
        validation_registration_scope::ValidationRegistrationScopes,
        validation_research_input_history::{
            ValidationResearchInputHistory, ValidationResearchInputHistoryQuery,
            ValidationResearchInputHistoryRepository, project, space,
        },
    },
    domain::{policy::content_hash, state_inputs::conflict, validation_rules::ValidationRules},
};
use sqlx::{Postgres, Transaction};
use std::{
    sync::Arc,
    time::{Duration, Instant},
};
use uuid::Uuid;

impl ValidationResearchInputHistoryRepository for PgStore {
    async fn validation_research_input_history(
        &self,
        query: ValidationResearchInputHistoryQuery<'_>,
        check: RegistrationSourceCheck<'_>,
    ) -> Result<ValidationResearchInputHistory> {
        check()?;
        if !(1..=300).contains(&query.timeout_seconds) || self.comparison_read_meter.is_some() {
            return Err(conflict("validation_research_history_read_scope").into());
        }
        if query.previous_source_bytes < query.scopes.source_bytes_used()
            || query.previous_visits < query.scopes.reference_visits()
        {
            return Err(conflict("validation_research_history_prefix").into());
        }
        let rules = ValidationRules::baseline();
        let base = space(&[
            query.reserved_bytes,
            size(query.scopes, rules.maximum_frozen_bytes)?,
            65536,
        ])?;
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
                .anchor(query.scopes, "validation_research_history_protocol")
                .await?;
            let output = {
                let mut tx = snapshot.tx.lock().await;
                read(&mut tx, query.scopes, &anchor, &meter, &bounded).await?
            };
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

/// Reusable by the later whole-history coordinator without releasing its snapshot/connection.
pub(super) async fn read(
    tx: &mut Transaction<'_, Postgres>,
    scopes: &ValidationRegistrationScopes,
    anchor: &HistoryAnchor,
    meter: &Arc<ComparisonReadMeter>,
    check: RegistrationSourceCheck<'_>,
) -> Result<ValidationResearchInputHistory> {
    check()?;
    let at = anchor.at;
    let rules = ValidationRules::baseline();
    let mut output = ValidationResearchInputHistory {
        version: "m4-validation-research-input-history-v3",
        protocol_id: scopes.protocol_id(),
        protocol_hash: scopes.protocol_hash().into(),
        inventory_hash: scopes.content_hash().into(),
        snapshot_revision: anchor.revision,
        snapshot_read_at: at,
        sources: Vec::new(),
        publications: Vec::new(),
        content_hash: "0".repeat(64),
        retained: 0,
        source_bytes: 0,
        visits: 0,
    };
    let mut output_bytes = size(&output, rules.maximum_frozen_bytes)?;
    let mut after = None::<Uuid>;
    loop {
        check()?;
        let _page = meter.retain(16384)?;
        // Include every physical research job, without filtering success, target, or Test.
        // A missing intent is corruption, not an empty/unused historical source.
        let page: Vec<(Uuid, String)> = sqlx::query_as(
            "SELECT id,state FROM m1_job WHERE kind='research_experiment' AND ($1::uuid IS NULL OR id>$1) ORDER BY id LIMIT 64",
        ).bind(after).fetch_all(&mut **tx).await?;
        meter.charge(page.len() * 128, page.len() + 1)?;
        for (id, state) in &page {
            check()?;
            let _output = meter.retain(space(&[output_bytes, output_bytes, output_bytes])?)?;
            if output.sources.len() >= rules.maximum_total_samples {
                return Err(capacity("validation_research_history_sources").into());
            }
            let original = super::research_registration_reads::read(tx, *id, Some(meter))
                .await
                .map_err(|e| {
                    if matches!(e, AppError::NotFound) {
                        conflict("validation_research_history_registration").into()
                    } else {
                        e
                    }
                })?;
            check()?;
            if original.registered_at > at {
                return Err(conflict("validation_research_history_clock").into());
            }
            let original_bytes = size(&original, rules.maximum_frozen_bytes)?;
            let before = meter.totals()?.1;
            let mut visits = before;
            let projected = project(
                &original,
                state.clone(),
                scopes,
                space(&[meter.reserved(), original_bytes, original_bytes])?,
                &mut visits,
                check,
            );
            meter.charge(0, visits - before)?;
            let projected = projected?;
            let projected_bytes = size(&projected, rules.maximum_frozen_bytes)?;
            let projected_held =
                meter.retain(space(&[projected_bytes, projected_bytes, projected_bytes])?)?;
            let publications = Box::pin(super::validation_research_publications::read(
                tx, &original, at, meter, check,
            ))
            .await?;
            drop(original);
            drop(projected_held);
            let bytes = space(&[
                projected_bytes,
                size(&publications, rules.maximum_frozen_bytes)?,
            ])?;
            // Keep previous sources counted while the newly projected source is admitted.
            space(&[meter.reserved(), bytes, bytes, bytes])?;
            output_bytes = output_bytes
                .checked_add(bytes + 2)
                .ok_or_else(|| capacity("validation_research_history_workspace"))?;
            output.sources.push(projected);
            output.publications.push(publications);
            after = Some(*id);
        }
        if page.len() < 64 {
            break;
        }
    }
    check()?;
    let bytes = size(&output, rules.maximum_frozen_bytes)?;
    output.retained = space(&[meter.reserved(), bytes, bytes, bytes])?;
    output.content_hash = content_hash(&output)?;
    (output.source_bytes, output.visits) = meter.totals()?;
    check()?;
    Ok(output)
}
