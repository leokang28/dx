//! Complete frozen news inventory; raw article bodies and mutable global events are not read.
use super::{
    research_candidates::raw_observations,
    research_market::report,
    research_news_material::{NewsMaterial, NewsMaterialInputs, news_material},
    research_receipts::receipts,
    state_sources::SourceBudget,
};
use crate::{
    application::{
        error::Result,
        history_inputs::{HistoryDaySource, conflict},
        research_news::ResearchNewsEvidence,
    },
    domain::{
        daily_report::{CandidateReport, DailyReportRequest},
        policy::content_hash,
        research_capabilities::ResearchCapabilityEvidence,
        research_rules::ResearchRules,
        theme_evidence::ThemeOrigin,
        theme_result::{ThemeLinkRow, theme_rule_hash},
        time::TimeEvidence,
    },
};
use sqlx::{Postgres, Transaction};
use std::collections::BTreeMap;

pub(super) async fn news_evidence(
    tx: &mut Transaction<'_, Postgres>,
    source: &HistoryDaySource,
    rules: &ResearchRules,
    remaining: &mut usize,
) -> Result<ResearchNewsEvidence> {
    Ok(news_evidence_with_links(tx, source, rules, remaining)
        .await?
        .0)
}

pub(super) async fn news_evidence_with_links(
    tx: &mut Transaction<'_, Postgres>,
    source: &HistoryDaySource,
    rules: &ResearchRules,
    remaining: &mut usize,
) -> Result<(ResearchNewsEvidence, Vec<ThemeLinkRow>)> {
    let receipts = receipts(
        tx,
        source.input_manifest_id,
        &source.input_manifest_hash,
        remaining,
    )
    .await?;
    if receipts.plan.as_of != source.as_of || receipts.plan.mode != source.mode {
        return Err(conflict("research_news_manifest").into());
    }
    let mut budget = SourceBudget::with_remaining(*remaining);
    let (report, request) = report(tx, source, &mut budget).await?;
    *remaining = budget.remaining();
    let raw = raw_observations(tx, source, remaining).await?;
    let observations = raw
        .into_iter()
        .filter(|o| matches!(o.origin, ThemeOrigin::NewsEvent { .. }))
        .map(|o| (o.id, o.content_hash))
        .collect::<BTreeMap<_, _>>();
    let material = news_material(
        tx,
        NewsMaterialInputs {
            report: &report,
            request: &request,
            receipts: &receipts,
            observations,
        },
        rules,
        remaining,
        None,
    )
    .await?;
    evidence_from_material(source, &report, &request, rules, material)
}

/// Preserve the exact original news evidence identity for both readers.
pub(super) fn evidence_from_material(
    source: &HistoryDaySource,
    report: &CandidateReport,
    request: &DailyReportRequest,
    rules: &ResearchRules,
    material: NewsMaterial,
) -> Result<(ResearchNewsEvidence, Vec<ThemeLinkRow>)> {
    let NewsMaterial {
        candidates,
        links,
        article_inventory_hash,
        latest_received_at,
        latest_published_at,
        scanned,
        accepted,
        rejected,
        similarity_status,
    } = material;
    let source_hash = content_hash(&(
        &source.input_manifest_hash,
        &source.evidence_hash,
        &report.summary.news_content_hash,
        &article_inventory_hash,
        &candidates,
    ))?;
    let mut limitations = vec![
        "stable_final_news; retained_structured_facts_and_excerpts_not_full_article_archive".into(),
        "historical_name_hints_and_unclassified_or_unmapped_candidates_remain_explicit".into(),
        "source_coverage_does_not_prove_no_news_outside_declared_windows".into(),
    ];
    if rejected > 0 {
        limitations.push(format!(
            "rejected_source_news_rows:{rejected}; missing_rows_are_not_zero_features"
        ));
    }
    if similarity_status != "complete" {
        limitations.push(similarity_status.clone());
    }
    let capability = if accepted == 0 && rejected > 0 {
        ResearchCapabilityEvidence::Missing {
            reason: "no_valid_news_observations; rejected_source_rows".into(),
        }
    } else {
        ResearchCapabilityEvidence::Available {
            source_ref_hash: source_hash,
            rule_hash: content_hash(&(
                request.news_rules.fingerprint()?,
                request.dictionary.fingerprint()?,
                theme_rule_hash()?,
            ))?,
            known_at: TimeEvidence::Unverified {
                at: source.as_of,
                reason: "sealed_news_derivation; article_publication_times_verified_separately"
                    .into(),
            },
            received_at: latest_received_at,
            limitations,
        }
    };
    let mut evidence = ResearchNewsEvidence {
        source_day_hash: content_hash(source)?,
        report_id: source.report_id,
        report_hash: source.report_hash.clone(),
        news_run_id: report.news_run_id,
        news_hash: report.summary.news_content_hash.clone(),
        input_manifest_hash: source.input_manifest_hash.clone(),
        article_inventory_hash,
        latest_received_at,
        latest_published_at,
        scanned_articles: scanned,
        accepted_articles: accepted,
        rejected_articles: rejected,
        candidates,
        capability,
        content_hash: String::new(),
    };
    evidence.content_hash = evidence.fingerprint(rules)?;
    Ok((evidence, links))
}
