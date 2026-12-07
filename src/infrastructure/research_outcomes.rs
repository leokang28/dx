//! Fixed history references and explicit additions, followed backwards only.
use super::{history_queries::day_detail, history_runs::typed, research_candidates::charge};
use crate::{
    application::{
        error::{AppError, Result},
        history_queries::HistoryView,
        outcome_inputs::PreparedOutcomeInput,
        research_calendar::{ResearchOutcomeCalendarSource, ResearchOutcomeCalendars},
        research_inputs::ResearchHistoryIndex,
        research_outcomes::{
            ResearchOutcomeInventory, ResearchOutcomeLabel, ResearchOutcomeSource, conflict,
            grouped_versions,
        },
    },
    domain::{
        error::DomainError,
        outcome_request::OutcomeRunRequest,
        outcome_result::OutcomeResult,
        outcome_rules::OutcomeRules,
        policy::content_hash,
        research_label_versions::{ResearchOutcomeVersion, select_label_version},
        research_labels::project_label,
        research_request::ResearchRunRequest,
        research_rules::ResearchRules,
        state_inputs::bounded_encoding,
    },
};
use chrono::{DateTime, Utc};
use sqlx::{Postgres, Row, Transaction};
use std::collections::{BTreeMap, BTreeSet};
use uuid::Uuid;

fn capacity() -> AppError {
    DomainError::new(
        "capacity_exceeded",
        "research_outcome_versions",
        "complete outcome closure exceeds registered capacity",
    )
    .into()
}

fn retain(
    value: &impl serde::Serialize,
    remaining: &mut usize,
    rules: &ResearchRules,
) -> Result<()> {
    bounded_encoding(value, rules.maximum_sample_bytes)?;
    let bytes = serde_json::to_vec(value)
        .map_err(|_| conflict("research_outcome_encoding"))?
        .len();
    *remaining = remaining.checked_sub(bytes).ok_or_else(capacity)?;
    Ok(())
}

struct Anchor {
    result_hash: String,
    plan_hash: String,
    episode_run_id: Uuid,
    episode_id: String,
    snapshot_id: String,
    trigger_at: DateTime<Utc>,
    evaluation_as_of: DateTime<Utc>,
}

/// Read and bind the complete frozen request/input/result, without re-executing
/// the outcome calculator or claiming that hashes restore deleted source bodies.
async fn source(
    tx: &mut Transaction<'_, Postgres>,
    id: Uuid,
    remaining: &mut usize,
    retained_limit: usize,
) -> Result<ResearchOutcomeSource> {
    let rules = OutcomeRules::baseline();
    let row = sqlx::query("SELECT r.plan_hash,r.episode_id,r.mode,r.provenance,r.source_as_of,r.evaluation_as_of,r.visible_from,r.correction_floor,r.previous_run_id,r.revision_kind,r.build_fingerprint,r.rule_version,r.rule_hash,r.input_hash,r.frozen_input_hash,r.prepared_hash,r.content_hash,r.expected_windows,i.business_hash,i.input_hash AS intent_input_hash,i.plan_hash AS intent_plan_hash,i.previous_run_id AS intent_previous,i.expected_sources,octet_length(i.payload::text)::bigint AS request_bytes,octet_length(i.frozen_input::text)::bigint AS input_bytes,octet_length(r.result::text)::bigint AS result_bytes,p.content IS NOT DISTINCT FROM (i.frozen_input#>'{data,input,plan}') AS same_plan,p.episode_run_id,p.episode_id AS plan_episode,p.snapshot_id,p.trigger_as_of FROM theme_outcome_run r JOIN theme_outcome_intent i ON i.job_id=r.id JOIN theme_outcome_plan p ON p.plan_hash=r.plan_hash WHERE r.id=$1 AND r.sealed")
        .bind(id).fetch_optional(&mut **tx).await?.ok_or_else(|| conflict("research_outcome_source_missing"))?;
    let mut working = retained_limit;
    for (column, limit) in [
        ("request_bytes", rules.maximum_input_bytes * 2),
        ("input_bytes", rules.maximum_input_bytes * 2),
        ("result_bytes", rules.maximum_output_bytes * 2),
    ] {
        charge(
            &mut working,
            row.try_get::<Option<i64>, _>(column)?
                .ok_or_else(|| conflict("research_outcome_source_missing"))?,
            limit,
        )?;
        charge(
            remaining,
            row.try_get::<Option<i64>, _>(column)?
                .ok_or_else(|| conflict("research_outcome_source_missing"))?,
            limit,
        )?;
    }
    let bodies = sqlx::query("SELECT i.payload,i.frozen_input,r.result FROM theme_outcome_run r JOIN theme_outcome_intent i ON i.job_id=r.id WHERE r.id=$1 AND r.sealed")
        .bind(id).fetch_one(&mut **tx).await?;
    let request: OutcomeRunRequest = typed(bodies.try_get("payload")?)?;
    let input: PreparedOutcomeInput = typed(bodies.try_get("frozen_input")?)?;
    let result: OutcomeResult = typed(bodies.try_get("result")?)?;
    bounded_encoding(&request, rules.maximum_input_bytes)?;
    let frozen_hash = input.content_hash(&request)?;
    let reference = ResearchOutcomeVersion::from_result(id, &result)?;
    let business_hash = request.business_hash(&input.build_fingerprint)?;
    // content_hash above has already validated this exact immutable input (including
    // data and version). Hash it without running the complete nested validation again.
    let input_hash = content_hash(&input.data)?;
    let coordinate = &reference.coordinate;
    let previous = reference.version.previous.as_ref().map(|p| p.run_id);
    let mode: crate::domain::time::Mode = typed(serde_json::Value::String(row.try_get("mode")?))?;
    let provenance: crate::domain::record::Provenance =
        typed(serde_json::Value::String(row.try_get("provenance")?))?;
    let kind: crate::domain::outcome_version::OutcomeRevisionKind =
        typed(serde_json::Value::String(row.try_get("revision_kind")?))?;
    if frozen_hash != row.try_get::<String, _>("frozen_input_hash")?
        || frozen_hash != row.try_get::<String, _>("intent_input_hash")?
        || business_hash != row.try_get::<String, _>("business_hash")?
        || input_hash != row.try_get::<String, _>("input_hash")?
        || input_hash != result.input_hash
        || input.build_fingerprint != row.try_get::<String, _>("build_fingerprint")?
        || input.source_as_of != row.try_get::<DateTime<Utc>, _>("source_as_of")?
        || input.data.input.evaluation_as_of != result.evaluation_as_of
        || content_hash(&input.data.input.plan)? != content_hash(&result.plan)?
        || input.version != result.version
        || !row.try_get::<bool, _>("same_plan")?
        || coordinate.plan_hash != row.try_get::<String, _>("plan_hash")?
        || coordinate.plan_hash != row.try_get::<String, _>("intent_plan_hash")?
        || coordinate.episode_id != row.try_get::<String, _>("episode_id")?
        || coordinate.episode_id != row.try_get::<String, _>("plan_episode")?
        || coordinate.episode_run_id != row.try_get::<Uuid, _>("episode_run_id")?
        || coordinate.snapshot_id != row.try_get::<String, _>("snapshot_id")?
        || coordinate.trigger_at != row.try_get::<DateTime<Utc>, _>("trigger_as_of")?
        || mode != input.data.input.plan.candidate.mode
        || provenance != input.data.input.plan.candidate.provenance
        || kind != reference.version.kind
        || result.rule_version != row.try_get::<String, _>("rule_version")?
        || result.rule_hash != row.try_get::<String, _>("rule_hash")?
        || result.evaluation_as_of != row.try_get::<DateTime<Utc>, _>("evaluation_as_of")?
        || result.version.visible_from != row.try_get::<DateTime<Utc>, _>("visible_from")?
        || result.version.knowledge_floor()
            != row.try_get::<Option<DateTime<Utc>>, _>("correction_floor")?
        || previous != row.try_get::<Option<Uuid>, _>("previous_run_id")?
        || previous != row.try_get::<Option<Uuid>, _>("intent_previous")?
        || result.content_hash != row.try_get::<String, _>("content_hash")?
        || result.content_hash != row.try_get::<String, _>("prepared_hash")?
        || result.returns.windows.len() != rules.horizons.len()
        || row.try_get::<i32, _>("expected_windows")? != rules.horizons.len() as i32
        || usize::try_from(row.try_get::<i32, _>("expected_sources")?).ok()
            != Some(input.sources.len())
    {
        return Err(conflict("research_outcome_source_binding").into());
    }
    let links = sqlx::query("SELECT ordinal,report_id,report_hash,as_of,episode_run_id,member_run_id,state_run_id FROM theme_outcome_source WHERE job_id=$1 ORDER BY ordinal LIMIT 13")
        .bind(id).fetch_all(&mut **tx).await?;
    if links.len() != input.sources.len() {
        return Err(conflict("research_outcome_source_inventory").into());
    }
    for (ordinal, (row, source)) in links.iter().zip(&input.sources).enumerate() {
        if row.try_get::<i32, _>("ordinal")? != ordinal as i32
            || row.try_get::<Uuid, _>("report_id")? != source.report_id
            || row.try_get::<String, _>("report_hash")? != source.report_hash
            || row.try_get::<DateTime<Utc>, _>("as_of")? != source.as_of
            || row.try_get::<Option<Uuid>, _>("episode_run_id")? != source.episode_run_id
            || row.try_get::<Option<Uuid>, _>("member_run_id")? != source.member_run_id
            || row.try_get::<Option<Uuid>, _>("state_run_id")? != source.state_run_id
        {
            return Err(conflict("research_outcome_source_inventory").into());
        }
    }
    Ok(ResearchOutcomeSource {
        reference,
        business_hash,
        frozen_input_hash: frozen_hash,
        input_hash,
        build_fingerprint: input.build_fingerprint,
    })
}

async fn selected_result(
    tx: &mut Transaction<'_, Postgres>,
    reference: &ResearchOutcomeVersion,
    remaining: &mut usize,
    retained_limit: usize,
) -> Result<OutcomeResult> {
    let size: Option<i64> = sqlx::query_scalar(
        "SELECT octet_length(result::text)::bigint FROM theme_outcome_run WHERE id=$1 AND sealed",
    )
    .bind(reference.run_id)
    .fetch_optional(&mut **tx)
    .await?
    .ok_or_else(|| conflict("research_outcome_source_missing"))?;
    let mut working = retained_limit;
    charge(
        &mut working,
        size.ok_or_else(|| conflict("research_outcome_source_missing"))?,
        OutcomeRules::baseline().maximum_output_bytes * 2,
    )?;
    charge(
        remaining,
        size.ok_or_else(|| conflict("research_outcome_source_missing"))?,
        OutcomeRules::baseline().maximum_output_bytes * 2,
    )?;
    let result: OutcomeResult = typed(
        sqlx::query_scalar("SELECT result FROM theme_outcome_run WHERE id=$1 AND sealed")
            .bind(reference.run_id)
            .fetch_one(&mut **tx)
            .await?,
    )?;
    if ResearchOutcomeVersion::from_result(reference.run_id, &result)? != *reference {
        return Err(conflict("research_outcome_selected_result").into());
    }
    Ok(result)
}

pub(super) async fn inventory(
    tx: &mut Transaction<'_, Postgres>,
    request: &ResearchRunRequest,
    views: &[HistoryView],
    index: &ResearchHistoryIndex,
    remaining: &mut usize,
) -> Result<ResearchOutcomeInventory> {
    let mut retained = request.rules.maximum_frozen_bytes;
    inventory_with_budget(tx, request, views, index, remaining, &mut retained, None).await
}

pub(super) async fn inventory_with_budget(
    tx: &mut Transaction<'_, Postgres>,
    request: &ResearchRunRequest,
    views: &[HistoryView],
    index: &ResearchHistoryIndex,
    remaining: &mut usize,
    retained: &mut usize,
    calendars: Option<&mut ResearchOutcomeCalendars>,
) -> Result<ResearchOutcomeInventory> {
    inventory_with_budget_at_build(
        tx,
        (request, crate::BUILD_FINGERPRINT),
        views,
        index,
        remaining,
        retained,
        calendars,
    )
    .await
}

pub(super) async fn inventory_with_budget_at_build(
    tx: &mut Transaction<'_, Postgres>,
    original: (&ResearchRunRequest, &str),
    views: &[HistoryView],
    index: &ResearchHistoryIndex,
    remaining: &mut usize,
    retained: &mut usize,
    mut calendars: Option<&mut ResearchOutcomeCalendars>,
) -> Result<ResearchOutcomeInventory> {
    let (request, build) = original;
    let rules: &ResearchRules = &request.rules;
    let started = std::time::Instant::now();
    let mut anchors: BTreeMap<Uuid, Anchor> = BTreeMap::new();
    for view in views {
        // Trigger plans are compact; discard each day's result after extracting references.
        let mut triggers = Vec::new();
        for day in &view.days {
            let detail = day_detail(tx, view, day.day_index, remaining).await?;
            triggers.push((
                detail.plan.episode_run_id,
                detail.source.as_of,
                detail
                    .plan
                    .targets
                    .targets
                    .iter()
                    .filter(|target| target.candidate == Some(true))
                    .map(|target| (target.episode_id.clone(), target.snapshot_id.clone()))
                    .collect::<BTreeMap<_, _>>(),
            ));
            for reference in detail.result.outcomes {
                let trigger = triggers
                    .get(
                        reference
                            .trigger_day
                            .ok_or_else(|| conflict("research_outcome_trigger"))?,
                    )
                    .ok_or_else(|| conflict("research_outcome_trigger"))?;
                let episode_id = reference
                    .episode_id
                    .ok_or_else(|| conflict("research_outcome_trigger"))?;
                let snapshot_id = trigger
                    .2
                    .get(&episode_id)
                    .ok_or_else(|| conflict("research_outcome_trigger"))?
                    .clone();
                let anchor = Anchor {
                    result_hash: reference.receipt.result_hash,
                    plan_hash: reference
                        .receipt
                        .plan_hash
                        .ok_or_else(|| conflict("research_outcome_plan"))?,
                    episode_run_id: trigger.0,
                    episode_id,
                    snapshot_id,
                    trigger_at: trigger.1,
                    evaluation_as_of: day.as_of,
                };
                if anchors.insert(reference.receipt.child_id, anchor).is_some() {
                    return Err(conflict("research_outcome_duplicate_root").into());
                }
                if anchors.len() > rules.maximum_outcome_versions {
                    return Err(capacity());
                }
            }
        }
    }
    let roots: BTreeSet<_> = anchors
        .keys()
        .copied()
        .chain(request.outcome_version_ids.iter().copied())
        .collect();
    if roots.len() > rules.maximum_outcome_versions {
        return Err(capacity());
    }
    let mut pending = roots.clone();
    let mut verified: BTreeMap<Uuid, ResearchOutcomeSource> = BTreeMap::new();
    while let Some(id) = pending.pop_first() {
        if verified.contains_key(&id) {
            continue;
        }
        let source = source(tx, id, remaining, *retained).await?;
        if let Some(anchor) = anchors.get(&id) {
            let reference = &source.reference;
            let c = &reference.coordinate;
            if reference.result_hash != anchor.result_hash
                || c.plan_hash != anchor.plan_hash
                || c.episode_run_id != anchor.episode_run_id
                || c.episode_id != anchor.episode_id
                || c.snapshot_id != anchor.snapshot_id
                || c.trigger_at != anchor.trigger_at
                || reference.version.visible_from != anchor.evaluation_as_of
            {
                return Err(conflict("research_outcome_history_reference").into());
            }
        }
        if let Some(previous) = &source.reference.version.previous
            && !verified.contains_key(&previous.run_id)
        {
            pending.insert(previous.run_id);
        }
        if verified.len() + pending.len() + 1 > rules.maximum_outcome_versions {
            return Err(capacity());
        }
        retain(&source, retained, rules)?;
        verified.insert(id, source);
    }
    // Explicit additions must belong to an actual selected trigger/plan, never an unrelated run.
    let plans: BTreeSet<_> = anchors.values().map(|a| a.plan_hash.as_str()).collect();
    if verified
        .values()
        .any(|source| !plans.contains(source.reference.coordinate.plan_hash.as_str()))
    {
        return Err(conflict("research_outcome_unselected_plan").into());
    }
    let sources: Vec<_> = verified.into_values().collect();
    tracing::debug!(
        stage = "verified_versions",
        versions = sources.len(),
        elapsed_ms = started.elapsed().as_millis() as u64,
        source_bytes_remaining = *remaining,
        retained_bytes_remaining = *retained,
        "research outcome inventory progress"
    );
    let mut labels = Vec::new();
    for versions in grouped_versions(&sources).into_values() {
        let coordinate = versions[0].coordinate.clone();
        let stage = request.partitions.stage_at(coordinate.trigger_at)?;
        let cutoff = stage.map_or(coordinate.trigger_at, |stage| {
            request.partitions.partition(stage).label_read_as_of
        });
        let selection = select_label_version(&coordinate, &versions, cutoff, rules)?;
        let label = if stage.is_some() {
            let result = if let Some(selected) = &selection.selected {
                let result = selected_result(tx, selected, remaining, *retained).await?;
                if let Some(calendars) = calendars.as_deref_mut() {
                    let calendar_hash = content_hash(&result.plan.calendar)?;
                    let reference = ResearchOutcomeCalendarSource {
                        run_id: selected.run_id,
                        result_hash: selected.result_hash.clone(),
                        calendar_hash: calendar_hash.clone(),
                    };
                    retain(&reference, retained, rules)?;
                    calendars.sources.push(reference);
                    if let std::collections::btree_map::Entry::Vacant(entry) =
                        calendars.calendars.entry(calendar_hash)
                    {
                        retain(&result.plan.calendar, retained, rules)?;
                        entry.insert(result.plan.calendar.clone());
                    }
                }
                Some(result)
            } else {
                None
            };
            Some(project_label(&selection, result.as_ref(), &request.target)?)
        } else {
            None
        };
        let label = ResearchOutcomeLabel {
            coordinate,
            stage,
            label,
        };
        retain(&label, retained, rules)?;
        labels.push(label);
        if labels.len() > rules.maximum_samples {
            return Err(capacity());
        }
    }
    let mut inventory = ResearchOutcomeInventory {
        request_hash: index.request_hash.clone(),
        history_index_hash: index.content_hash.clone(),
        roots: roots.into_iter().collect(),
        sources,
        labels,
        content_hash: String::new(),
    };
    inventory.content_hash = inventory.fingerprint(request)?;
    inventory.validate(request, build)?;
    tracing::debug!(
        stage = "projected_labels",
        labels = inventory.labels.len(),
        elapsed_ms = started.elapsed().as_millis() as u64,
        source_bytes_remaining = *remaining,
        retained_bytes_remaining = *retained,
        "research outcome inventory progress"
    );
    if let Some(calendars) = calendars {
        calendars.sources.sort_by_key(|s| s.run_id);
        calendars.validate(&inventory, request)?;
    }
    Ok(inventory)
}
