//! Association evidence tiers. Prices never promote their own explanation.
use super::{
    error::Result,
    explanation_inputs::ExplanationInputs,
    explanation_request::{ExplanationRequest, ExplanationRules},
    member_pools::ConfirmationBasis,
    member_state::MemberState,
    record::Validity,
    theme_evidence::{EvidenceQuality, EvidenceSupport, LinkKind, ThemeEvidenceRef, ThemeOrigin},
    theme_result::ThemeObservation,
    time::TimeEvidence,
};
use chrono::{DateTime, TimeZone, Utc};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};
use uuid::Uuid;
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct ExplanationEvidence {
    pub link_id: String,
    pub observation_id: String,
    pub content_hash: String,
    pub link_kind: LinkKind,
    pub quality: EvidenceQuality,
    pub support: EvidenceSupport,
    pub reference: ThemeEvidenceRef,
    pub known_at: TimeEvidence,
    pub observed_at: DateTime<Utc>,
    pub validity: Validity,
    pub timing: String,
    pub active_at_evaluation: bool,
    pub before_session_close: bool,
    pub limitations: Vec<String>,
}
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct EvidenceChannel {
    pub status: String,
    pub score: u8,
    pub conflicted: bool,
    pub link_ids: Vec<String>,
}
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct ThemeExplanation {
    pub theme_id: String,
    pub origin: ThemeOrigin,
    pub label: String,
    pub label_kind: String,
    pub evidence_run_id: Uuid,
    pub member_run_id: Option<Uuid>,
    pub business: EvidenceChannel,
    pub news: EvidenceChannel,
    pub trading: EvidenceChannel,
    pub score: u8,
    pub supported_candidate: bool,
    pub rank: usize,
    pub member_status: String,
    pub member: Option<MemberState>,
    pub evidence: Vec<ExplanationEvidence>,
    pub limitations: Vec<String>,
}
fn channel(
    kind: LinkKind,
    rows: &[ExplanationEvidence],
    member: Option<&MemberState>,
    applicable: bool,
    selected: bool,
) -> EvidenceChannel {
    let rules = ExplanationRules::baseline();
    let links = rows
        .iter()
        .filter(|e| e.link_kind == kind)
        .collect::<Vec<_>>();
    let conflict = links
        .iter()
        .any(|e| e.active_at_evaluation && e.support == EvidenceSupport::Refutes);
    let supporting = links
        .iter()
        .filter(|e| {
            e.active_at_evaluation
                && e.before_session_close
                && e.support == EvidenceSupport::Supports
        })
        .copied()
        .collect::<Vec<_>>();
    let mut score = 0;
    let mut status = if applicable {
        "unsupported"
    } else {
        "not_applicable"
    };
    if kind == LinkKind::TradingLink && links.is_empty() {
        status = if selected {
            "not_confirmed"
        } else {
            "not_assessed"
        };
    }
    if !conflict {
        match kind {
            LinkKind::FundamentalLink => {
                if !supporting.is_empty() {
                    score = rules.independent_fact_points;
                    status = "source_fact";
                }
            }
            LinkKind::NewsLink => {
                let identified = supporting
                    .iter()
                    .filter(|e| {
                        matches!(
                            e.quality,
                            EvidenceQuality::ExplicitSecurityCode
                                | EvidenceQuality::VerifiedHistoricalName
                        )
                    })
                    .collect::<Vec<_>>();
                if !identified.is_empty() {
                    score = rules.identified_news_points;
                    status = "identified_mention";
                }
                if member.is_some_and(|m|m.confirmations.iter().any(|c|matches!(&c.basis,ConfirmationBasis::CoreNews{link_id,..} if identified.iter().any(|e| &e.link_id==link_id)))) {score=rules.independent_fact_points;status="confirmed_fact";}
            }
            LinkKind::TradingLink => {
                // Daily post-close statistical groups are evaluated at as_of >= close and
                // intentionally carry EvidenceSupport::Uncertain (not independent fact proof).
                if links.iter().any(|e| {
                    e.active_at_evaluation
                        && e.support != EvidenceSupport::Refutes
                        && e.quality == EvidenceQuality::PassedRegisteredNull
                }) {
                    score = rules.discovery_control_points;
                    status = "discovery_statistic";
                }
                if member.is_some_and(|m| {
                    m.confirmations
                        .iter()
                        .any(|c| matches!(c.basis, ConfirmationBasis::Responsive { .. }))
                }) {
                    score = rules.confirmed_response_points;
                    status = "confirmed_response";
                }
            }
        }
    } else {
        status = "conflicted";
    }
    EvidenceChannel {
        status: status.into(),
        score,
        conflicted: conflict,
        link_ids: links.iter().map(|e| e.link_id.clone()).collect(),
    }
}
pub fn score_themes(
    request: &ExplanationRequest,
    input: &ExplanationInputs,
) -> Result<Vec<ThemeExplanation>> {
    input.validate(request)?;
    let close = chrono_tz::Asia::Shanghai
        .from_local_datetime(
            &input
                .report
                .session_date
                .and_hms_opt(15, 0, 0)
                .expect("regular close"),
        )
        .single()
        .expect("modern Shanghai date")
        .with_timezone(&Utc)
        .min(request.context.as_of);
    let members = input
        .members
        .iter()
        .map(|m| (&m.theme_id, m))
        .collect::<BTreeMap<_, _>>();
    let mut output = Vec::new();
    for source in &input.sources {
        let themes = source
            .observations
            .iter()
            .map(|o| &o.theme_id)
            .collect::<BTreeSet<_>>();
        for theme in themes {
            let selected = members.get(theme).copied();
            let member = selected.and_then(|m| m.member.as_ref());
            let mut links = source
                .links
                .iter()
                .filter(|l| &l.theme_id == theme)
                .collect::<Vec<_>>();
            links.sort_by(|a, b| a.id.cmp(&b.id));
            if links.is_empty() && member.is_none() {
                continue;
            }
            let observation = source
                .observations
                .iter()
                .filter(|o| &o.theme_id == theme)
                .min_by(|a, b| a.id.cmp(&b.id))
                .expect("selected theme");
            let (label, label_kind) = match &observation.content {
                ThemeObservation::News { observation, .. } => {
                    (observation.description.clone(), "article_description")
                }
                ThemeObservation::Group { observation, .. } => (
                    observation
                        .name
                        .clone()
                        .unwrap_or_else(|| "未命名交易群体".into()),
                    "market_group",
                ),
                ThemeObservation::Business { link } => match &link.origin {
                    ThemeOrigin::BusinessTarget { namespace, target } => {
                        (format!("{namespace}:{target}"), "business_target")
                    }
                    _ => unreachable!("validated business observation"),
                },
            };
            let mut evidence = Vec::new();
            for link in links {
                let e = &link.evidence;
                let active = e.visible_at(request.context.as_of, request.context.mode)?;
                let before = e.visible_at(close, request.context.mode)?;
                let timing = if !active {
                    "expired_or_unavailable"
                } else if before {
                    "by_session_close"
                } else {
                    "after_session_close"
                };
                evidence.push(ExplanationEvidence {
                    link_id: link.id.clone(),
                    observation_id: link.observation_id.clone(),
                    content_hash: e.fingerprint()?,
                    link_kind: e.link_kind,
                    quality: e.quality,
                    support: e.support,
                    reference: e.evidence.clone(),
                    known_at: e.known_at.clone(),
                    observed_at: e.observed_at,
                    validity: e.validity.clone(),
                    timing: timing.into(),
                    active_at_evaluation: active,
                    before_session_close: before,
                    limitations: e.limitations.clone(),
                });
            }
            let origin = observation.content.origin().clone();
            let business = channel(
                LinkKind::FundamentalLink,
                &evidence,
                member,
                matches!(origin, ThemeOrigin::BusinessTarget { .. }),
                selected.is_some(),
            );
            let news = channel(
                LinkKind::NewsLink,
                &evidence,
                member,
                matches!(origin, ThemeOrigin::NewsEvent { .. }),
                selected.is_some(),
            );
            let trading = channel(
                LinkKind::TradingLink,
                &evidence,
                member,
                matches!(origin, ThemeOrigin::MarketGroup { .. }),
                selected.is_some(),
            );
            let score = business.score + news.score + trading.score;
            let supported_candidate = [business.score, news.score, trading.score].contains(&2);
            output.push(ThemeExplanation {
                theme_id: theme.clone(),
                origin,
                label,
                label_kind: label_kind.into(),
                evidence_run_id: source.run.id,
                member_run_id: selected.map(|m| m.run_id),
                business,
                news,
                trading,
                score,
                supported_candidate,
                rank: 0,
                member_status: if member.is_some() {
                    "assessed"
                } else if selected.is_some() {
                    "not_in_selected_run"
                } else {
                    "not_assessed"
                }
                .into(),
                member: member.cloned(),
                evidence,
                limitations: vec![
                    "ordinal_evidence_score_not_probability".into(),
                    "association_not_causation".into(),
                ],
            });
        }
    }
    output.sort_by(|a, b| b.score.cmp(&a.score).then(a.theme_id.cmp(&b.theme_id)));
    let mut previous = None;
    let mut rank = 0;
    for row in &mut output {
        if previous != Some(row.score) {
            rank += 1;
            previous = Some(row.score);
        }
        row.rank = rank;
    }
    Ok(output)
}
#[cfg(test)]
#[path = "explanation_score_tests.rs"]
pub(crate) mod tests;
