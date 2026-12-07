//! Independent fact qualification rechecks frozen M1/M0 references, never price response.
use super::{
    daily_report::CandidateReport,
    error::{DomainError, Result},
    market_rules::CalendarSnapshot,
    member_pools::{Confirmation, ConfirmationBasis, FrozenPools, confirmation_active},
    member_request::MemberRunRequest,
    news_result::StoredCandidate,
    selection::Revision,
    theme_business::project_business_relation,
    theme_evidence::{EvidenceQuality, EvidenceSupport, ThemeEvidenceRef},
    theme_news::project_news_candidate,
    theme_result::{ThemeLinkRow, ThemeRun},
};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};
use uuid::Uuid;

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct CoreLinkAssessment {
    pub link_id: String,
    pub eligible: bool,
    pub reasons: Vec<String>,
}
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct CoreAssessment {
    pub security_id: String,
    pub eligible: bool,
    pub conflict: bool,
    pub confirmations: Vec<Confirmation>,
    pub links: Vec<CoreLinkAssessment>,
}
pub struct CoreInputs<'a> {
    pub source: &'a ThemeRun,
    pub freeze: &'a CandidateReport,
    pub evaluation: &'a CandidateReport,
    pub calendar: &'a CalendarSnapshot,
    pub links: &'a [ThemeLinkRow],
    pub news: &'a BTreeMap<usize, StoredCandidate>,
    pub business: &'a BTreeMap<Uuid, Revision>,
}
fn conflict(field: &str) -> DomainError {
    DomainError::new(
        "context_conflict",
        field,
        "core qualification requires original frozen evidence",
    )
}
pub fn qualify_core(
    request: &MemberRunRequest,
    pools: &FrozenPools,
    input: CoreInputs<'_>,
) -> Result<Vec<CoreAssessment>> {
    request.validate()?;
    qualify_core_recorded(request, pools, input)
}

pub(crate) fn qualify_core_recorded(
    request: &MemberRunRequest,
    pools: &FrozenPools,
    input: CoreInputs<'_>,
) -> Result<Vec<CoreAssessment>> {
    request.validate_recorded()?;
    let CoreInputs {
        source,
        freeze,
        evaluation,
        calendar,
        links,
        news,
        business,
    } = input;
    source.validate_read(&source.context)?;
    request.evaluation_context.validate_report(evaluation)?;
    calendar.validate()?;
    if source.id != request.evidence_run_id
        || freeze.id != request.freeze_report_id
        || evaluation.id != request.evaluation_report_id
        || source.context.as_of > freeze.as_of
        || freeze.as_of > evaluation.as_of
        || source.content_hash.as_ref() != Some(&pools.evidence_content_hash)
        || freeze.content_hash != pools.freeze_report_hash
        || evaluation.content_hash != pools.evaluation_report_hash
        || pools.origin.theme_id()? != request.theme_id
        || news.len() > 10000
        || business.len() > 10000
    {
        return Err(conflict("core_sources"));
    }
    let by_id = links
        .iter()
        .map(|l| (l.id.clone(), l))
        .collect::<BTreeMap<_, _>>();
    if by_id.len() != links.len()
        || links.len()
            != pools
                .discovery
                .iter()
                .map(|m| m.link_ids.len())
                .sum::<usize>()
    {
        return Err(conflict("core_links"));
    }
    // Re-project once per article, retaining exact references and classifications.
    let mut news_fingerprints = BTreeMap::new();
    for (ordinal, candidate) in news {
        if *ordinal != candidate.ordinal {
            return Err(conflict("news_ordinal"));
        }
        let projected = project_news_candidate(
            source.report_id,
            source.context.as_of,
            source.context.mode,
            candidate,
        )?;
        news_fingerprints.insert(
            *ordinal,
            projected
                .links
                .iter()
                .map(|l| l.fingerprint())
                .collect::<Result<BTreeSet<_>>>()?,
        );
    }
    let mut output = Vec::new();
    for member in &pools.discovery {
        let rows = member
            .link_ids
            .iter()
            .map(|id| {
                by_id
                    .get(id)
                    .copied()
                    .ok_or_else(|| conflict("missing_core_link"))
            })
            .collect::<Result<Vec<_>>>()?;
        let has_conflict = rows
            .iter()
            .any(|l| l.evidence.support == EvidenceSupport::Refutes);
        let mut assessment = CoreAssessment {
            security_id: member.security_id.clone(),
            eligible: false,
            conflict: has_conflict,
            confirmations: vec![],
            links: vec![],
        };
        for row in rows {
            row.validate()?;
            let e = &row.evidence;
            e.validate_context(source.report_id, source.dataset_id)?;
            if e.security_id != member.security_id || e.origin != pools.origin {
                return Err(conflict("core_link"));
            }
            let mut reasons = Vec::new();
            let basis = match &e.evidence {
                ThemeEvidenceRef::News {
                    candidate_ordinal,
                    fact_index,
                    ..
                } => {
                    let fingerprint = e.fingerprint()?;
                    if !news_fingerprints
                        .get(candidate_ordinal)
                        .is_some_and(|set| set.contains(&fingerprint))
                    {
                        return Err(conflict("news_fact_reference"));
                    }
                    let candidate = &news[candidate_ordinal];
                    if candidate.content.title_only {
                        reasons.push("title_only".into());
                    }
                    if !matches!(
                        e.quality,
                        EvidenceQuality::ExplicitSecurityCode
                            | EvidenceQuality::VerifiedHistoricalName
                    ) {
                        reasons.push("entity_is_hint".into());
                    }
                    match fact_index.and_then(|i| candidate.content.facts.get(i)) {
                        Some(fact)
                            if request.rules.core_news_kinds.contains(&fact.fact.kind)
                                && fact.fact.status == "reported" =>
                        {
                            if fact.fact.evidence.field != super::news_text::TextField::Body {
                                reasons.push("body_fact_required".into());
                            }
                        }
                        _ => reasons.push("independent_reported_fact_required".into()),
                    }
                    Some(ConfirmationBasis::CoreNews {
                        link_id: row.id.clone(),
                        published_at: candidate.anchor.published_at,
                    })
                }
                ThemeEvidenceRef::BusinessFact {
                    dataset_id,
                    revision_id,
                } => {
                    let revision = business
                        .get(revision_id)
                        .ok_or_else(|| conflict("business_revision"))?;
                    if revision.id != *revision_id
                        || project_business_relation(
                            *dataset_id,
                            revision,
                            source.context.as_of,
                            source.context.mode,
                            e.source_delay_seconds,
                        )?
                        .as_ref()
                            != Some(e)
                    {
                        return Err(conflict("business_fact_reference"));
                    }
                    Some(ConfirmationBasis::CoreBusiness {
                        link_id: row.id.clone(),
                        validity: e.validity.clone(),
                    })
                }
                ThemeEvidenceRef::Group { .. } => {
                    reasons.push("trading_cooccurrence_only".into());
                    None
                }
            };
            if has_conflict {
                reasons.push("contradictory_source_statements".into());
            }
            if e.support != EvidenceSupport::Supports {
                reasons.push("support_not_established".into());
            }
            if e.known_at.trusted().is_none_or(|at| at > freeze.as_of) {
                reasons.push("publication_not_known_before_freeze".into());
            }
            if !e.validity.contains(freeze.as_of) || !e.validity.contains(evaluation.as_of) {
                reasons.push("fact_not_valid_at_both_cutoffs".into());
            }
            let confirmation = basis.map(|basis| Confirmation {
                confirmed_at: evaluation.as_of,
                basis,
            });
            if let Some(c) = &confirmation
                && let Err(reason) = confirmation_active(
                    c,
                    evaluation.as_of,
                    evaluation.session_date,
                    calendar,
                    request.rules.member_max_age_sessions,
                )?
            {
                reasons.push(reason);
            }
            let eligible = reasons.is_empty() && confirmation.is_some();
            if eligible {
                assessment
                    .confirmations
                    .push(confirmation.expect("checked qualification basis"));
            }
            assessment.links.push(CoreLinkAssessment {
                link_id: row.id.clone(),
                eligible,
                reasons,
            });
        }
        assessment.eligible = !assessment.confirmations.is_empty();
        output.push(assessment);
    }
    Ok(output)
}

#[cfg(test)]
#[path = "member_core_tests.rs"]
pub(crate) mod tests;
