//! Original member facts share the caller's snapshot, source budget and retained-byte limit.
use super::{
    research_business::{SelectedRelations, business_material},
    research_candidates::charge,
    research_market::{report_header, report_root, retain},
    research_member_fact_rows::{self, SelectedRows},
    research_news_material::{NewsMaterialInputs, SelectedCandidates, news_material},
    research_receipts::receipts,
    research_theme_source::{ThemeSourceContext, original_request, raw_observations},
    state_sources::SourceBudget,
    theme_evidence,
};
use crate::{
    application::{
        error::Result,
        history_inputs::conflict,
        research_member_facts::{ResearchMemberFactInputs, ResearchMemberFactSource},
        research_members::{ResearchMemberInventory, ResearchMemberRun},
    },
    domain::{
        daily_report::ReportReadContext,
        policy::content_hash,
        record::Provenance,
        research_rules::ResearchRules,
        theme_evidence::{ThemeEvidenceRef, ThemeOrigin},
        theme_result::{ThemeBusinessSummary, ThemeLinkRow, ThemeObservation, ThemeObservationRow},
    },
};
use sqlx::{Postgres, Transaction};
use std::collections::{BTreeMap, BTreeSet};
use uuid::Uuid;

struct Selection {
    hash: String,
    context: ReportReadContext,
    rows: SelectedRows,
}

fn selections(runs: &[ResearchMemberRun]) -> Result<BTreeMap<Uuid, Selection>> {
    let mut wanted = BTreeMap::<Uuid, Selection>::new();
    for item in runs {
        let context = &item.run.frozen_context;
        let value = wanted
            .entry(item.run.evidence_run_id)
            .or_insert_with(|| Selection {
                hash: context.evidence_content_hash.clone(),
                context: context.evidence_context.clone(),
                rows: SelectedRows {
                    themes: BTreeSet::new(),
                    observations: BTreeMap::new(),
                    links: BTreeMap::new(),
                },
            });
        if value.hash != context.evidence_content_hash
            || content_hash(&value.context)? != content_hash(&context.evidence_context)?
        {
            return Err(conflict("research_member_fact_selection").into());
        }
        value.rows.themes.insert(item.run.theme_id.clone());
        for row in &item.rows.observations {
            if let Some(old) = value
                .rows
                .observations
                .insert(row.observation_id.clone(), row.clone())
                && content_hash(&old)? != content_hash(row)?
            {
                return Err(conflict("research_member_fact_selection").into());
            }
        }
        for row in &item.rows.links {
            if let Some(old) = value.rows.links.insert(row.link_id.clone(), row.clone())
                && content_hash(&old)? != content_hash(row)?
            {
                return Err(conflict("research_member_fact_selection").into());
            }
        }
    }
    Ok(wanted)
}

async fn read_source(
    tx: &mut Transaction<'_, Postgres>,
    id: Uuid,
    selected: Selection,
    provenance: Provenance,
    rules: &ResearchRules,
    remaining: &mut usize,
    retained: &mut usize,
) -> Result<ResearchMemberFactSource> {
    let size: i64 = sqlx::query_scalar("SELECT octet_length(to_jsonb(r)::text)::bigint FROM theme_evidence_run r WHERE id=$1 AND sealed")
        .bind(id).fetch_optional(&mut **tx).await?.ok_or_else(|| conflict("research_member_fact_source"))?;
    charge(remaining, size, 1024 * 1024)?;
    let evidence = theme_evidence::run(
        sqlx::query("SELECT * FROM theme_evidence_run WHERE id=$1 AND sealed")
            .bind(id)
            .fetch_one(&mut **tx)
            .await?,
    )?;
    evidence.validate_read(&selected.context)?;
    if evidence.id != id || evidence.content_hash.as_ref() != Some(&selected.hash) {
        return Err(conflict("research_member_fact_source").into());
    }
    let business_hash: String = sqlx::query_scalar("SELECT CASE WHEN octet_length(business_hash)=64 THEN business_hash END FROM theme_evidence_intent WHERE job_id=$1")
        .bind(id).fetch_optional(&mut **tx).await?.flatten().ok_or_else(|| conflict("research_member_fact_request"))?;
    let mut budget = SourceBudget::with_remaining(*remaining);
    let (report, report_request) = report_header(tx, evidence.report_id, &mut budget).await?;
    report_root(tx, &report, &mut budget).await?;
    *remaining = budget.remaining();
    let context = ThemeSourceContext {
        evidence_run_id: id,
        evidence_hash: &selected.hash,
        evidence_business_hash: &business_hash,
        report_id: report.id,
        report_hash: &report.content_hash,
        input_manifest_id: report.input_manifest_id,
        input_manifest_hash: &report.summary.input_content_hash,
        as_of: report.as_of,
        session_date: report.session_date,
        mode: report.mode,
        observations: evidence.expected_observations,
        links: evidence.expected_links,
    };
    let (request, build) = original_request(tx, &context, remaining).await?;
    let raw = raw_observations(tx, &context, remaining).await?;
    let observations =
        research_member_fact_rows::observations(tx, &evidence, &selected.rows, remaining, retained)
            .await?;
    let links = research_member_fact_rows::links(
        tx,
        &evidence,
        &request,
        &selected.rows,
        &observations,
        (remaining, retained),
    )
    .await?;
    let receipts = receipts(
        tx,
        report.input_manifest_id,
        &report.summary.input_content_hash,
        remaining,
    )
    .await?;
    if receipts.plan.as_of != report.as_of || receipts.plan.mode != report.mode {
        return Err(conflict("research_member_fact_manifest").into());
    }
    let ordinals = observations
        .iter()
        .filter_map(|o| match &o.content {
            ThemeObservation::News { observation, .. } => Some(observation.candidate_ordinal),
            _ => None,
        })
        .collect();
    let mut news_rows = SelectedCandidates {
        ordinals: &ordinals,
        rows: BTreeMap::new(),
        remaining: retained,
    };
    let news = news_material(
        tx,
        NewsMaterialInputs {
            report: &report,
            request: &report_request,
            receipts: &receipts,
            observations: raw
                .iter()
                .filter(|o| matches!(o.origin, ThemeOrigin::NewsEvent { .. }))
                .map(|o| (o.id.clone(), o.content_hash.clone()))
                .collect(),
        },
        rules,
        remaining,
        Some(&mut news_rows),
    )
    .await?;
    let news_records = news_rows.rows;
    let revisions = links
        .iter()
        .filter_map(|l| match l.evidence.evidence {
            ThemeEvidenceRef::BusinessFact { revision_id, .. } => Some(revision_id),
            _ => None,
        })
        .collect();
    let mut business_rows = SelectedRelations {
        ids: &revisions,
        rows: BTreeMap::new(),
        remaining: retained,
    };
    let business = business_material(
        tx,
        request.business_context.clone(),
        &request.context,
        provenance,
        remaining,
        Some(&mut business_rows),
    )
    .await?;
    let business_records = business_rows.rows;
    let business_summary = ThemeBusinessSummary {
        status: business.status,
        dataset_hash: business.dataset_hash,
        provenance: business.provenance,
        non_business_relations: business.non_business_relations,
        excluded_relations: business.excluded_relations,
        retracted_relations: business.retracted_relations,
        unavailable_evidence_relations: business.unavailable_evidence_relations,
        source_selection_conflicts: business.source_selection_conflicts,
        limitations: business.limitations,
    };
    if request.dataset_id() != evidence.dataset_id
        || content_hash(&business_summary)?
            != content_hash(
                &evidence
                    .summary
                    .as_ref()
                    .ok_or_else(|| conflict("research_member_fact_summary"))?
                    .business,
            )?
    {
        return Err(conflict("research_member_fact_summary").into());
    }
    let mut business_observations: BTreeMap<_, _> = raw
        .iter()
        .filter(|o| matches!(o.origin, ThemeOrigin::BusinessTarget { .. }))
        .map(|o| (o.id.as_str(), o.content_hash.as_str()))
        .collect();
    let mut projected: BTreeMap<_, _> = news.links.into_iter().map(|l| (l.id.clone(), l)).collect();
    for link in business.links {
        let observation =
            ThemeObservationRow::new(ThemeObservation::Business { link: link.clone() })?;
        if business_observations.remove(observation.id.as_str())
            != Some(content_hash(&observation.content)?.as_str())
        {
            return Err(conflict("research_member_business_projection").into());
        }
        let link = ThemeLinkRow::new(&observation, link)?;
        projected.insert(link.id.clone(), link);
    }
    if !business_observations.is_empty() {
        return Err(conflict("research_member_business_projection").into());
    }
    for link in &links {
        if !matches!(link.evidence.evidence, ThemeEvidenceRef::Group { .. }) {
            let original = projected
                .get(&link.id)
                .ok_or_else(|| conflict("research_member_fact_projection"))?;
            if content_hash(original)? != content_hash(link)? {
                return Err(conflict("research_member_fact_projection").into());
            }
        }
    }
    let news_material_hash = content_hash(&(
        &report.summary.news_content_hash,
        &news.article_inventory_hash,
        &news.candidates,
    ))?;
    let latest_received_at = links
        .iter()
        .map(|l| l.evidence.observed_at)
        .chain(
            business_records
                .values()
                .map(|r| r.record.times.ingested_at),
        )
        .fold(news.latest_received_at, std::cmp::max);
    let limitations = vec![
        "original_structured_news_facts_and_excerpts; not_full_article_archive".into(),
        "trading_discovery_links_bound_to_sealed_m2; group_statistics_not_recomputed_here".into(),
        "fact_source_presence_does_not_prove_independent_member_ancestry".into(),
    ];
    // Selected bodies spent the same retained allowance before insertion.
    retain(
        &(
            &evidence,
            &request,
            &build,
            &business_hash,
            &report,
            &news_material_hash,
            latest_received_at,
            &limitations,
        ),
        retained,
    )?;
    Ok(ResearchMemberFactSource {
        evidence,
        request,
        build_fingerprint: build,
        business_hash,
        report,
        observations,
        links,
        news: news_records,
        business: business_records,
        news_material_hash,
        latest_received_at,
        limitations,
    })
}

pub(super) async fn member_fact_inputs(
    tx: &mut Transaction<'_, Postgres>,
    inventory: ResearchMemberInventory,
    provenance: Provenance,
    rules: &ResearchRules,
    remaining: &mut usize,
) -> Result<ResearchMemberFactInputs> {
    if inventory.content_hash != inventory.fingerprint(rules)? {
        return Err(conflict("research_member_fact_inventory").into());
    }
    let mut retained = rules.maximum_frozen_bytes;
    retain(&inventory, &mut retained)?;
    let sources = member_fact_sources(
        tx,
        &inventory.runs,
        provenance,
        rules,
        remaining,
        &mut retained,
    )
    .await?;
    let mut result = ResearchMemberFactInputs {
        inventory,
        sources,
        content_hash: String::new(),
    };
    result.content_hash = result.fingerprint(rules)?;
    Ok(result)
}

/// Same fact reader for combined proof; no additional inventory copy or fresh byte allowance.
pub(super) async fn member_fact_sources(
    tx: &mut Transaction<'_, Postgres>,
    runs: &[ResearchMemberRun],
    provenance: Provenance,
    rules: &ResearchRules,
    remaining: &mut usize,
    retained: &mut usize,
) -> Result<Vec<ResearchMemberFactSource>> {
    let mut sources = Vec::new();
    for (id, selected) in selections(runs)? {
        sources.push(read_source(tx, id, selected, provenance, rules, remaining, retained).await?);
        tokio::task::yield_now().await;
    }
    Ok(sources)
}
