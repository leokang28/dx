use super::{
    daily_report::ReportReadContext,
    error::Result,
    explanation_inputs::{ExplanationInputs, capacity},
    explanation_overlap::{ExplanationOverlap, overlaps},
    explanation_request::{ExplanationRequest, ExplanationRules},
    explanation_score::{ThemeExplanation, score_themes},
    policy::content_hash,
    theme_business::BusinessProjectionStatus,
};
use serde::{Deserialize, Serialize};
use uuid::Uuid;
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct ExplanationSourceRef {
    pub run_id: Uuid,
    pub report_id: Uuid,
    pub context: ReportReadContext,
    pub content_hash: String,
    pub rule_hash: String,
    pub business_status: BusinessProjectionStatus,
}
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct ExplanationMemberRef {
    pub run_id: Uuid,
    pub evidence_run_id: Uuid,
    pub theme_id: String,
    pub content_hash: String,
    pub rule_hash: String,
}
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct ExplanationMarket {
    pub source_status: String,
    pub activity_status: String,
    pub activity_anomaly: Option<bool>,
    pub amount_cny: Option<String>,
    pub amount_ratio: Option<String>,
    pub return_status: String,
    pub adjusted_change: Option<String>,
    pub residual_status: String,
    pub residual_z: Option<String>,
    pub feature_hash: Option<String>,
}
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct ExplanationCounts {
    pub themes: usize,
    pub evidence_links: usize,
    pub supported: usize,
    pub overlaps: usize,
}
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct ExplanationResult {
    pub request: ExplanationRequest,
    pub report_hash: String,
    pub input_hash: String,
    pub rule_hash: String,
    pub build_fingerprint: String,
    pub content_hash: String,
    pub status: String,
    pub causal_status: String,
    pub reasons: Vec<String>,
    pub counts: ExplanationCounts,
    pub limitations: Vec<String>,
    pub market: ExplanationMarket,
    pub evidence_sources: Vec<ExplanationSourceRef>,
    pub member_sources: Vec<ExplanationMemberRef>,
    pub explanations: Vec<ThemeExplanation>,
    pub overlaps: Vec<ExplanationOverlap>,
}
impl ExplanationResult {
    pub fn fingerprint(&self) -> Result<String> {
        let mut row = self.clone();
        row.content_hash.clear();
        content_hash(&row)
    }
}
pub fn explain(
    request: &ExplanationRequest,
    input: &ExplanationInputs,
    build_fingerprint: &str,
) -> Result<ExplanationResult> {
    let request = request.normalized()?;
    let input_hash = input.canonical_hash(&request)?;
    let explanations = score_themes(&request, input)?;
    let themes = explanations
        .iter()
        .map(|r| &r.theme_id)
        .collect::<std::collections::BTreeSet<_>>();
    let discovery = input
        .sources
        .iter()
        .flat_map(|s| s.discovery.iter())
        .filter(|(id, _)| themes.contains(id))
        .map(|(id, peers)| (id.clone(), peers.clone()))
        .collect();
    let overlap = overlaps(&request.security_id, &discovery)?;
    let supported = explanations
        .iter()
        .filter(|r| r.supported_candidate)
        .map(|r| &r.theme_id)
        .collect::<std::collections::BTreeSet<_>>();
    let high_overlap = overlap.iter().any(|p| {
        p.status == "high_overlap"
            && supported.contains(&p.left_theme_id)
            && supported.contains(&p.right_theme_id)
    });
    let status = if supported.is_empty() {
        "unknown"
    } else if high_overlap {
        "unresolved_overlap"
    } else if supported.len() == 1 {
        "single_candidate"
    } else {
        "multiple_candidates"
    };
    let mut reasons = Vec::new();
    if explanations.is_empty() {
        reasons.push("no_links_or_selected_member_evidence".into());
    } else if supported.is_empty() {
        reasons.push("only_hints_or_discovery_without_independent_support".into());
    }
    if explanations
        .iter()
        .any(|r| r.member_status == "not_assessed")
    {
        reasons.push("membership_not_assessed_for_some_sources".into());
    }
    if high_overlap {
        reasons.push("overlapping_supported_sources_cannot_be_separated".into());
    }
    if explanations
        .iter()
        .any(|r| r.business.conflicted || r.news.conflicted || r.trading.conflicted)
    {
        reasons.push("conflicting_source_statements".into());
    }
    let market = match &input.feature {
        Some(f) => {
            let residual = f
                .residuals
                .last()
                .filter(|r| r.date == input.report.session_date);
            ExplanationMarket {
                source_status: f.source_status.clone(),
                activity_status: f.activity.status.clone(),
                activity_anomaly: Some(f.activity.anomaly),
                amount_cny: f.activity.current_amount.clone(),
                amount_ratio: f.activity.ratio.clone(),
                return_status: f.price_return.status.clone(),
                adjusted_change: f.price_return.adjusted_change.clone(),
                residual_status: residual
                    .map(|r| r.status.clone())
                    .unwrap_or_else(|| "unavailable".into()),
                residual_z: residual.and_then(|r| r.z.clone()),
                feature_hash: Some(content_hash(f)?),
            }
        }
        None => {
            reasons.push("security_not_in_report_observed_scope".into());
            ExplanationMarket {
                source_status: "missing".into(),
                activity_status: "unavailable".into(),
                activity_anomaly: None,
                amount_cny: None,
                amount_ratio: None,
                return_status: "unavailable".into(),
                adjusted_change: None,
                residual_status: "unavailable".into(),
                residual_z: None,
                feature_hash: None,
            }
        }
    };
    if market.activity_anomaly == Some(true) && explanations.is_empty() {
        reasons.push("market_anomaly_without_selected_theme_evidence".into());
    }
    if explanations
        .iter()
        .any(|r| r.news.score == 2 && r.trading.score < 2)
    {
        reasons.push("independent_news_without_confirmed_response".into());
    }
    let mut sources = input
        .sources
        .iter()
        .map(|s| ExplanationSourceRef {
            run_id: s.run.id,
            report_id: s.run.report_id,
            context: s.run.context.clone(),
            content_hash: s.run.content_hash.clone().expect("sealed source"),
            rule_hash: s.run.rule_hash.clone(),
            business_status: s
                .run
                .summary
                .as_ref()
                .expect("sealed summary")
                .business
                .status
                .clone(),
        })
        .collect::<Vec<_>>();
    sources.sort_by_key(|r| r.run_id);
    let mut members = input
        .members
        .iter()
        .map(|m| ExplanationMemberRef {
            run_id: m.run_id,
            evidence_run_id: m.evidence_run_id,
            theme_id: m.theme_id.clone(),
            content_hash: m.content_hash.clone().expect("sealed member source"),
            rule_hash: m.rule_hash.clone(),
        })
        .collect::<Vec<_>>();
    members.sort_by_key(|r| r.run_id);
    let rules = ExplanationRules::baseline();
    let mut result = ExplanationResult {
        request,
        report_hash: input.report.content_hash.clone(),
        input_hash,
        rule_hash: rules.content_hash()?,
        build_fingerprint: build_fingerprint.into(),
        content_hash: String::new(),
        status: status.into(),
        causal_status: "unidentified".into(),
        reasons,
        counts: ExplanationCounts {
            themes: explanations.len(),
            evidence_links: explanations.iter().map(|t| t.evidence.len()).sum(),
            supported: explanations
                .iter()
                .filter(|t| t.supported_candidate)
                .count(),
            overlaps: overlap.len(),
        },
        limitations: vec![
            "selected_runs_are_not_exhaustive".into(),
            "ordinal_evidence_scores_not_probabilities".into(),
            "market_only_no_industry_or_style_controls".into(),
            "no_matched_control_or_causal_identification".into(),
            "discovery_overlap_not_factor_correlation".into(),
            "no_attention_or_money_allocation".into(),
            "exploratory_source".into(),
        ],
        market,
        evidence_sources: sources,
        member_sources: members,
        explanations,
        overlaps: overlap,
    };
    result.content_hash = result.fingerprint()?;
    if serde_json::to_vec(&result)
        .map_err(|_| super::explanation_inputs::conflict("output_encoding"))?
        .len()
        > rules.max_output_bytes
    {
        return Err(capacity("output_bytes"));
    }
    Ok(result)
}
#[cfg(test)]
#[path = "explanation_result_tests.rs"]
mod tests;
