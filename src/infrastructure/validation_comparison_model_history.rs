//! All original comparison states and complete actual publications in one physical snapshot.
use super::{
    comparison_read_meter::ComparisonReadMeter,
    facts::PgStore,
    validation_history_snapshot::{HistoryAnchor, HistorySnapshot},
};
use crate::{
    application::{
        comparison_body_queries::read_comparison_model,
        comparison_model_restoration::restore_comparison_models,
        comparison_queries::ComparisonViewRequest,
        comparison_runs::ComparisonRepository,
        comparison_samples::size,
        comparison_work_plan::ComparisonWorkKind,
        error::{AppError, Result},
        history_inputs::capacity,
        validation_comparison_model_history::{
            ValidationComparisonModelHistory, ValidationComparisonModelHistoryQuery as Query,
            ValidationComparisonModelHistoryRepository, ValidationPriorComparisonModels,
            ValidationPriorModel, accept_page, project_model, project_restored_model,
        },
        validation_registered_sources::RegistrationSourceCheck,
        validation_registration_scope::ValidationRegistrationScopes,
        validation_research_input_history::{project, space},
    },
    domain::{
        policy::content_hash, research_capabilities::ResearchBaseline, state_inputs::conflict,
        validation_rules::ValidationRules,
    },
};
use chrono::{DateTime, Utc};
use std::{
    collections::BTreeMap,
    sync::Arc,
    time::{Duration, Instant},
};
use uuid::Uuid;

impl ValidationComparisonModelHistoryRepository for PgStore {
    async fn validation_comparison_model_history(
        &self,
        query: Query<'_>,
        check: RegistrationSourceCheck<'_>,
    ) -> Result<ValidationComparisonModelHistory> {
        check()?;
        if !(1..=300).contains(&query.timeout_seconds) || self.comparison_read_meter.is_some() {
            return Err(conflict("validation_model_history_read_scope").into());
        }
        if query.previous_source_bytes < query.scopes.source_bytes_used()
            || query.previous_visits < query.scopes.reference_visits()
        {
            return Err(conflict("validation_model_history_prefix").into());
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
                .anchor(query.scopes, "validation_model_history_protocol")
                .await?;
            let result = read(&snapshot, query.scopes, &anchor, 0, &bounded).await?;
            snapshot.commit().await?;
            bounded()?;
            Ok(result)
        });
        tokio::pin!(read);
        let mut poll = tokio::time::interval(Duration::from_millis(25));
        poll.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
        loop {
            tokio::select! {result=&mut read=>return result,_=poll.tick()=>bounded()?,}
        }
    }
}

pub(super) async fn read(
    snapshot: &HistorySnapshot<'_>,
    scopes: &ValidationRegistrationScopes,
    anchor: &HistoryAnchor,
    previous_sources: usize,
    check: RegistrationSourceCheck<'_>,
) -> Result<ValidationComparisonModelHistory> {
    check()?;
    let at = anchor.at;
    let meter = &snapshot.meter;
    let rules = ValidationRules::baseline();
    let mut output = ValidationComparisonModelHistory {
        version: "m4-validation-comparison-model-history-v4",
        protocol_id: scopes.protocol_id(),
        protocol_hash: scopes.protocol_hash().into(),
        inventory_hash: scopes.content_hash().into(),
        snapshot_revision: anchor.revision,
        snapshot_read_at: at,
        sources: Vec::new(),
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
        let page: Vec<(Uuid, String)> = {
            let mut tx = snapshot.tx.lock().await;
            sqlx::query_as("SELECT id,state FROM m1_job WHERE kind='research_comparison' AND ($1::uuid IS NULL OR id>$1) ORDER BY id LIMIT 64").bind(after).fetch_all(&mut **tx).await?
        };
        meter.charge(page.len() * 128, page.len() + 1)?;
        for (id, state) in &page {
            check()?;
            if previous_sources
                .checked_add(output.sources.len())
                .is_none_or(|n| n >= rules.maximum_total_samples)
            {
                return Err(capacity("validation_model_history_sources").into());
            }
            let _output = meter.retain(space(&[output_bytes, output_bytes, output_bytes])?)?;
            let source = Box::pin(source(snapshot, scopes, *id, state.clone(), at, check))
                .await
                .map_err(|e| {
                    if matches!(e, AppError::NotFound) {
                        conflict("validation_model_history_original").into()
                    } else {
                        e
                    }
                })?;
            let bytes = size(&source, rules.maximum_frozen_bytes)?;
            space(&[meter.reserved(), bytes, bytes, bytes])?;
            output_bytes = space(&[output_bytes, bytes, 1])?;
            output.sources.push(source);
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
async fn source(
    snapshot: &HistorySnapshot<'_>,
    scopes: &ValidationRegistrationScopes,
    id: Uuid,
    state: String,
    at: DateTime<Utc>,
    check: RegistrationSourceCheck<'_>,
) -> Result<ValidationPriorComparisonModels> {
    let meter = &snapshot.meter;
    let maximum = ValidationRules::baseline().maximum_frozen_bytes;
    let origin = snapshot
        .origin(&ComparisonViewRequest {
            job_id: id,
            read_as_of: at,
            through_units: None,
        })
        .await?;
    check()?;
    let reg = origin.registration();
    let _origin = meter.retain(size(&(reg, origin.view()), maximum)?)?;
    let research = snapshot
        .research_registration(reg.request().original.job_id)
        .await?;
    let (original_state, checkpoint): (String, i32) = {
        let mut tx = snapshot.tx.lock().await;
        sqlx::query_as("SELECT r.state,c.checkpoint FROM m1_job r CROSS JOIN m1_job c WHERE r.id=$1 AND c.id=$2")
            .bind(research.job_id).bind(id).fetch_one(&mut **tx).await?
    };
    meter.charge(original_state.len() + 4, 2)?;
    // A historical API may select an earlier prefix. This scan must account for every
    // physical publication in its snapshot, including a corrupt future clock.
    if usize::try_from(checkpoint).ok() != Some(origin.view().units.len()) {
        return Err(conflict("validation_model_history_publication_clock").into());
    }
    let before = meter.totals()?.1;
    let mut visits = before;
    let original = project(
        &research,
        original_state,
        scopes,
        space(&[
            meter.reserved(),
            size(&research, maximum)?,
            size(&research, maximum)?,
        ])?,
        &mut visits,
        check,
    );
    meter.charge(0, visits - before)?;
    let original = original?;
    drop(research);
    let original_bytes = size(&original, maximum)?;
    let request_bytes = size(reg.request(), maximum)?;
    // The original projection stays live while the comparison request is cloned.
    space(&[
        meter.reserved(),
        original_bytes,
        original_bytes,
        original_bytes,
        request_bytes,
        request_bytes,
        request_bytes,
    ])?;
    let mut result = ValidationPriorComparisonModels {
        context: origin.view().context.clone(),
        request: Box::new(reg.request().clone()),
        state_at_snapshot: state,
        original: Box::new(original),
        directory: origin.view().units.clone(),
        page_hashes: Vec::new(),
        label_eligibility: Vec::new(),
        models: BTreeMap::new(),
        publications: crate::application::validation_comparison_publications::ValidationComparisonPublications::empty(),
    };
    for expected in reg.header().plan().input_pages() {
        let bytes = size(&result, maximum)?;
        let _result = meter.retain(space(&[bytes, bytes, bytes])?)?;
        let page = snapshot
            .comparison_input_page_reserved(reg, expected.ordinal, meter.reserved())
            .await?;
        let before = meter.totals()?.1;
        let mut visits = before;
        let accepted = accept_page(
            &mut result,
            &page,
            space(&[meter.reserved(), size(&page, maximum)?])?,
            &mut visits,
            check,
        );
        meter.charge(0, visits - before)?;
        accepted?;
    }
    if result.label_eligibility.len() != result.original.rows().len() {
        return Err(conflict("validation_model_history_complete_rows").into());
    }
    // The complete-set recovery verifies all original bodies using shared Train/statistics.
    // Partial publication directories still use their individually published model prefix.
    let complete = ResearchBaseline::ALL.iter().all(|baseline| origin.view().units.iter().any(
        |index| matches!(index.unit.work, ComparisonWorkKind::Model {baseline: actual, ..} if actual == *baseline)
    ));
    let models = if complete {
        let bytes = size(&result, maximum)?;
        let _result = meter.retain(space(&[bytes, bytes, bytes])?)?;
        Some(
            Box::pin(restore_comparison_models(
                snapshot,
                reg,
                meter.reserved(),
                check,
            ))
            .await?,
        )
    } else {
        None
    };
    let model_reservation = models
        .as_ref()
        .map(|value| meter.retain(size(value, maximum)?))
        .transpose()?;
    for baseline in ResearchBaseline::ALL {
        check()?;
        let planned = reg
            .header()
            .plan()
            .units()
            .iter()
            .find(|u| matches!(u.work,ComparisonWorkKind::Model {baseline:b,..} if b==baseline))
            .ok_or_else(|| conflict("validation_model_history_plan"))?;
        let bytes = size(&result, maximum)?;
        let _result = meter.retain(space(&[bytes, bytes, bytes])?)?;
        let evidence = if let Some(models) = &models {
            let before = meter.totals()?.1;
            let mut visits = before;
            let projected = project_restored_model(
                &result,
                &origin,
                models,
                baseline,
                meter.reserved(),
                &mut visits,
                check,
            );
            meter.charge(0, visits - before)?;
            projected?
        } else if origin.view().units.iter().any(|u| u.unit == *planned) {
            let model = Box::pin(read_comparison_model(
                snapshot,
                &origin.view().context,
                baseline,
                check,
            ))
            .await?;
            let before = meter.totals()?.1;
            let mut visits = before;
            let projected = project_model(
                &result,
                &model,
                baseline,
                meter.reserved(),
                &mut visits,
                check,
            );
            meter.charge(0, visits - before)?;
            projected?
        } else {
            ValidationPriorModel::Unpublished {
                planned_ordinal: planned.ordinal,
            }
        };
        let bytes = size(&evidence, maximum)?;
        space(&[meter.reserved(), bytes, bytes, bytes])?;
        result.models.insert(baseline, evidence);
    }
    drop(model_reservation);
    drop(models);
    let bytes = size(&result, maximum)?;
    let _result = meter.retain(space(&[bytes, bytes, bytes])?)?;
    result.publications = Box::pin(super::validation_comparison_publications::read(
        snapshot, &origin, check,
    ))
    .await?;
    check()?;
    Ok(result)
}
