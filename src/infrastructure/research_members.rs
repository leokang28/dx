//! Explicit member roots and complete physical predecessor closure, without re-running statistics.
use super::{
    history_runs::typed,
    member_runs,
    research_member_rows::{self, Budget},
};
use crate::{
    application::{
        error::Result,
        history_inputs::{HistoryDaySource, HistoryMemberSource, conflict},
        research_members::{ResearchMemberInventory, ResearchMemberRun},
    },
    domain::{
        episode_contract::digest,
        member_request::MemberRunRequest,
        member_result::{MemberCounts, MemberOutputManifest},
        member_rules::MemberRules,
        policy::content_hash,
        research_rules::ResearchRules,
        time::{Mode, validate_timestamp},
    },
};
use sqlx::{Postgres, Row, Transaction};
use std::collections::{BTreeMap, BTreeSet, VecDeque};
use uuid::Uuid;

async fn read_run(
    tx: &mut Transaction<'_, Postgres>,
    id: Uuid,
    budget: &mut Budget<'_>,
) -> Result<ResearchMemberRun> {
    let meta=sqlx::query("SELECT octet_length(to_jsonb(r)::text)::bigint AS run_bytes,octet_length(i.payload::text)::bigint AS request_bytes FROM theme_member_run r JOIN theme_member_intent i ON i.job_id=r.id WHERE r.id=$1 AND r.sealed")
        .bind(id).fetch_optional(&mut **tx).await?.ok_or_else(||conflict("research_member_run"))?;
    budget.body(meta.try_get("run_bytes")?, 1024 * 1024, true)?;
    budget.body(meta.try_get("request_bytes")?, 65536, true)?;
    let run = member_runs::run(
        sqlx::query("SELECT * FROM theme_member_run WHERE id=$1 AND sealed")
            .bind(id)
            .fetch_one(&mut **tx)
            .await?,
    )?;
    run.validate_read(&run.context)?;
    let row=sqlx::query("SELECT i.*,j.build_fingerprint,j.request_hash,j.kind,j.manifest_id FROM theme_member_intent i JOIN m1_job j ON j.id=i.job_id WHERE i.job_id=$1")
        .bind(id).fetch_one(&mut **tx).await?;
    let request: MemberRunRequest = typed(row.try_get("payload")?)?;
    request.rules.validate()?;
    request.retry.validate()?;
    // A frozen read must retain the original numerical environment and build.
    // MemberRunRequest::validate is execution-only and requires this process ABI.
    validate_timestamp(request.evaluation_context.as_of, "research_member_as_of")?;
    run.frozen_context.origin.validate()?;
    let build: String = row.try_get("build_fingerprint")?;
    let business = content_hash(&(
        request.evidence_run_id,
        &request.theme_id,
        request.freeze_report_id,
        request.evaluation_report_id,
        &request.evaluation_context,
        request.previous_member_run_id,
        request.rules.content_hash()?,
        &request.numeric_environment,
        &build,
    ))?;
    let policy = MemberRules::baseline();
    if !digest(&build)
        || !digest(&request.numeric_environment)
        || request.intent_key.trim().is_empty()
        || request.intent_key.len() > 128
        || [
            run.id,
            run.evidence_run_id,
            run.freeze_report_id,
            run.evaluation_report_id,
            run.context.input_manifest_id,
        ]
        .iter()
        .any(Uuid::is_nil)
        || run.previous_member_run_id.is_some_and(|id| id.is_nil())
        || run.context.mode != Mode::Exploratory
        || request.evidence_run_id != run.evidence_run_id
        || request.theme_id != run.theme_id
        || request.freeze_report_id != run.freeze_report_id
        || request.evaluation_report_id != run.evaluation_report_id
        || request.previous_member_run_id != run.previous_member_run_id
        || content_hash(&request.evaluation_context)? != content_hash(&run.context)?
        || run.theme_id != run.frozen_context.origin.theme_id()?
        || run.rule_hash != policy.content_hash()?
        || run.rule_version != policy.version
        || run.expected_observations == 0
        || run.expected_observations > 21024
        || run.expected_links > 100000
        || run.expected_members > policy.max_candidates
        || run.content_hash.as_deref() != Some(run.prepared_hash.as_str())
        || row.try_get::<String, _>("business_hash")? != business
        || row.try_get::<String, _>("request_hash")? != content_hash(&(&business, &request.retry))?
        || row.try_get::<String, _>("kind")? != "theme_members"
        || row.try_get::<Uuid, _>("manifest_id")? != run.context.input_manifest_id
        || row.try_get::<Uuid, _>("evidence_run_id")? != run.evidence_run_id
        || row.try_get::<String, _>("theme_id")? != run.theme_id
        || row.try_get::<Uuid, _>("freeze_report_id")? != run.freeze_report_id
        || row.try_get::<Uuid, _>("evaluation_report_id")? != run.evaluation_report_id
        || row.try_get::<Option<Uuid>, _>("previous_member_run_id")? != run.previous_member_run_id
    {
        return Err(conflict("research_member_request").into());
    }
    // Verify the existing parent identities and clocks here. Their full market
    // bodies and independent validation coordinates belong to the next proof step.
    let source=sqlx::query("SELECT e.as_of AS evidence_as_of,e.mode AS evidence_mode,e.input_manifest_id AS evidence_input,e.content_hash AS evidence_hash,f.as_of AS freeze_as_of,f.mode AS freeze_mode,f.session_date AS freeze_date,f.input_manifest_id AS freeze_input,f.content_hash AS freeze_hash,v.as_of AS evaluation_as_of,v.mode AS evaluation_mode,v.session_date AS evaluation_date,v.input_manifest_id AS evaluation_input,v.content_hash AS evaluation_hash,CASE WHEN octet_length(fi.payload->>'numeric_environment')=64 THEN fi.payload->>'numeric_environment' END AS freeze_numeric,CASE WHEN octet_length(vi.payload->>'numeric_environment')=64 THEN vi.payload->>'numeric_environment' END AS evaluation_numeric FROM theme_evidence_run e JOIN candidate_report f ON f.id=$2 JOIN candidate_report v ON v.id=$3 JOIN candidate_report_intent fi ON fi.job_id=f.id JOIN candidate_report_intent vi ON vi.job_id=v.id WHERE e.id=$1 AND e.sealed AND f.sealed AND v.sealed")
        .bind(run.evidence_run_id).bind(run.freeze_report_id).bind(run.evaluation_report_id).fetch_optional(&mut **tx).await?.ok_or_else(||conflict("research_member_parent_context"))?;
    let c = &run.frozen_context;
    if c.evidence_context.as_of
        != source.try_get::<chrono::DateTime<chrono::Utc>, _>("evidence_as_of")?
        || c.evidence_context.input_manifest_id != source.try_get::<Uuid, _>("evidence_input")?
        || c.evidence_content_hash != source.try_get::<String, _>("evidence_hash")?
        || c.freeze_context.as_of
            != source.try_get::<chrono::DateTime<chrono::Utc>, _>("freeze_as_of")?
        || c.freeze_context.input_manifest_id != source.try_get::<Uuid, _>("freeze_input")?
        || c.freeze_report_hash != source.try_get::<String, _>("freeze_hash")?
        || c.window.freeze_date != source.try_get::<chrono::NaiveDate, _>("freeze_date")?
        || run.context.as_of
            != source.try_get::<chrono::DateTime<chrono::Utc>, _>("evaluation_as_of")?
        || run.context.input_manifest_id != source.try_get::<Uuid, _>("evaluation_input")?
        || c.evaluation_report_hash != source.try_get::<String, _>("evaluation_hash")?
        || c.window.evaluation_date != source.try_get::<chrono::NaiveDate, _>("evaluation_date")?
        || c.evidence_context.mode != run.context.mode
        || c.freeze_context.mode != run.context.mode
        || ["evidence_mode", "freeze_mode", "evaluation_mode"]
            .iter()
            .any(|key| source.try_get::<String, _>(*key).ok().as_deref() != Some("exploratory"))
        || source
            .try_get::<Option<String>, _>("freeze_numeric")?
            .as_deref()
            != Some(request.numeric_environment.as_str())
        || source
            .try_get::<Option<String>, _>("evaluation_numeric")?
            .as_deref()
            != Some(request.numeric_environment.as_str())
        || c.evidence_context.as_of > c.freeze_context.as_of
        || c.freeze_context.as_of > run.context.as_of
        || c.window.freeze_date > c.window.evaluation_date
        || run.previous_member_run_id.is_some() != c.previous_content_hash.is_some()
    {
        return Err(conflict("research_member_parent_context").into());
    }
    let rows = research_member_rows::rows(tx, &run, budget).await?;
    let summary = run
        .summary
        .clone()
        .ok_or_else(|| conflict("research_member_summary"))?;
    if summary.counts != MemberCounts::from_rows(&rows.members) {
        return Err(conflict("research_member_summary").into());
    }
    let output = MemberOutputManifest {
        business_hash: business.clone(),
        observation_hashes: rows
            .observations
            .iter()
            .map(|r| (r.observation_id.clone(), r.source_hash.clone()))
            .collect(),
        link_hashes: rows
            .links
            .iter()
            .map(|r| (r.link_id.clone(), r.source_hash.clone()))
            .collect(),
        pool_hashes: rows
            .frozen
            .iter()
            .map(|r| Ok((r.security_id.clone(), content_hash(r)?)))
            .collect::<crate::domain::error::Result<_>>()?,
        member_hashes: rows
            .members
            .iter()
            .map(|r| Ok((r.security_id.clone(), content_hash(r)?)))
            .collect::<crate::domain::error::Result<_>>()?,
        frozen_context: run.frozen_context.clone(),
        summary,
        content_hash: run.prepared_hash.clone(),
    };
    output.validate()?;
    Ok(ResearchMemberRun {
        run,
        request,
        business_hash: business,
        build_fingerprint: build,
        rows,
    })
}

fn selected(
    value: &ResearchMemberRun,
    source: &HistoryMemberSource,
    day: &HistoryDaySource,
) -> Result<()> {
    let run = &value.run;
    let c = &run.frozen_context;
    let hashes = value
        .rows
        .members
        .iter()
        .map(|r| Ok((r.security_id.as_str(), content_hash(r)?)))
        .collect::<crate::domain::error::Result<Vec<_>>>()?;
    if run.id != source.run_id
        || run.prepared_hash != source.content_hash
        || c.origin != source.origin
        || run.theme_id != source.theme_id
        || run.context.as_of != source.as_of
        || run.context.mode != source.mode
        || run.context.input_manifest_id != source.input_manifest_id
        || run.evidence_run_id != source.evidence_run_id
        || c.evidence_content_hash != source.evidence_hash
        || run.freeze_report_id != source.freeze_report_id
        || c.freeze_report_hash != source.freeze_report_hash
        || run.evaluation_report_id != source.evaluation_report_id
        || c.evaluation_report_hash != source.evaluation_report_hash
        || run.rule_version != source.rule_version
        || run.rule_hash != source.rule_hash
        || value.request.numeric_environment != source.numeric_environment
        || c.window.calendar_hash != source.calendar_hash
        || c.window.return_policy_hash != source.return_policy_hash
        || c.window.residual_contract_hash != source.residual_contract_hash
        || run.expected_members != source.member_count
        || content_hash(&hashes)? != source.rows_hash
        || run.context.as_of != day.as_of
        || run.context.mode != day.mode
        || run.evaluation_report_id != day.report_id
        || c.evaluation_report_hash != day.report_hash
        || source.input_manifest_id != day.input_manifest_id
        || source.input_manifest_hash != day.input_manifest_hash
        || source.numeric_environment != day.numeric_environment
        || source.policy_hash != day.policy_hash
    {
        return Err(conflict("research_member_selected_source").into());
    }
    Ok(())
}

/// Original member proof with a caller-owned allowance for larger source compositions.
pub(super) async fn member_evidence(
    tx: &mut Transaction<'_, Postgres>,
    source: &HistoryDaySource,
    rules: &ResearchRules,
    remaining: &mut usize,
    retained: &mut usize,
) -> Result<crate::application::research_member_evidence::ResearchMemberEvidence> {
    let inventory = member_inventory(tx, source, rules, remaining).await?;
    super::research_market::retain(&inventory, retained)?;
    let reports = super::research_member_market::member_market_reports(
        tx,
        &inventory.runs,
        remaining,
        retained,
    )
    .await?;
    let facts = super::research_member_facts::member_fact_sources(
        tx,
        &inventory.runs,
        source.provenance,
        rules,
        remaining,
        retained,
    )
    .await?;
    crate::application::research_member_evidence::derive_member_evidence(
        crate::application::research_member_evidence::MemberEvidenceInputs {
            source,
            inventory: &inventory,
            reports: &reports,
            facts: &facts,
            rules,
        },
        retained,
    )
    .await
}

pub(super) async fn member_inventory(
    tx: &mut Transaction<'_, Postgres>,
    source: &HistoryDaySource,
    rules: &ResearchRules,
    remaining: &mut usize,
) -> Result<ResearchMemberInventory> {
    let selected_runs: Vec<_> = source.members.iter().map(|m| m.run_id).collect();
    if selected_runs.windows(2).any(|p| p[0] >= p[1]) {
        return Err(conflict("research_member_selection").into());
    }
    let mut budget = Budget {
        source: remaining,
        retained: rules.maximum_frozen_bytes,
        references: rules.maximum_member_references,
    };
    let runs = member_closure(tx, &selected_runs, &mut budget).await?;
    let mut selected_pool_rows = 0;
    for root in &source.members {
        let value = runs
            .get(&root.run_id)
            .ok_or_else(|| conflict("research_member_selection"))?;
        selected(value, root, source)?;
        selected_pool_rows += value.rows.frozen.len();
    }
    let closure_pool_rows = runs.values().map(|r| r.rows.frozen.len()).sum();
    let mut result = ResearchMemberInventory {
        source_day_hash: content_hash(source)?,
        selected_runs,
        runs: runs.into_values().collect(),
        selected_pool_rows,
        closure_pool_rows,
        limitations: vec![
            "frozen_inventory_only; independent_source_and_capability_proof_is_separate".into(),
            "complete_original_roles_preserved; statistics_not_recomputed".into(),
        ],
        content_hash: String::new(),
    };
    if result.selected_runs.is_empty() {
        result
            .limitations
            .push("no_selected_member_validation_runs; not_a_verified_zero_member_result".into());
    }
    result.content_hash = result.fingerprint(rules)?;
    Ok(result)
}

/// Actual physical roots and predecessors; caller owns the cumulative source/retained budgets.
pub(super) async fn member_closure(
    tx: &mut Transaction<'_, Postgres>,
    roots: &[Uuid],
    budget: &mut Budget<'_>,
) -> Result<BTreeMap<Uuid, ResearchMemberRun>> {
    let mut todo = VecDeque::from(roots.to_vec());
    let mut seen = BTreeSet::new();
    let mut runs = BTreeMap::new();
    while let Some(id) = todo.pop_front() {
        if !seen.insert(id) {
            continue;
        }
        budget.references(1)?;
        let value = read_run(tx, id, budget).await?;
        if let Some(previous) = value.run.previous_member_run_id {
            todo.push_back(previous);
        }
        runs.insert(id, value);
        tokio::task::yield_now().await;
    }
    for value in runs.values() {
        if let Some(id) = value.run.previous_member_run_id {
            let previous = runs
                .get(&id)
                .ok_or_else(|| conflict("research_member_predecessor"))?;
            if value.run.frozen_context.previous_content_hash.as_deref()
                != Some(previous.run.prepared_hash.as_str())
                || previous.run.frozen_context.origin != value.run.frozen_context.origin
                || previous.run.context.mode != value.run.context.mode
                || previous.run.context.as_of >= value.run.frozen_context.freeze_context.as_of
            {
                return Err(conflict("research_member_predecessor").into());
            }
        }
    }
    Ok(runs)
}
