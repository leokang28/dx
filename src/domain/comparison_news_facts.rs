//! Recheck original M2 mapping and interpret bounded original facts without changing M1/M2 output.
use super::{
    comparison_features::{ComparisonFeatureContext, ComparisonSourceReference, feature_conflict},
    comparison_news_direction::{self as direction, Interpretation},
    comparison_rules::ComparisonRules,
    error::Result,
    news_result::StoredCandidate,
    news_text::TextSpan,
    policy::content_hash,
    record::Provenance,
    research_capabilities::ResearchFeatureFamily,
    state_inputs::bounded_encoding,
    theme_evidence::{EvidenceQuality, ThemeEvidenceRef},
    theme_news::{NewsEvidenceProjection, project_news_candidate},
    time::validate_timestamp,
};
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};
use uuid::Uuid;

pub const NEWS_DIRECTION_VERSION: &str = "m4-news-fact-direction-v1";

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ComparisonNewsDirection {
    Positive,
    Negative,
    Mixed,
    Unknown,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ComparisonNewsRuleMatch {
    pub rule: String,
    pub direction: ComparisonNewsDirection,
    pub numeric_mention: Option<usize>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ComparisonNewsFactAssessment {
    pub fact_index: usize,
    pub quote_span: TextSpan,
    pub quote: String,
    pub concrete_reported_fact: bool,
    pub direction: ComparisonNewsDirection,
    pub rule_matches: Vec<ComparisonNewsRuleMatch>,
    pub reasons: Vec<String>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ComparisonNewsSecurityFacts {
    pub security_id: String,
    pub concrete_reported_fact: bool,
    pub direction: ComparisonNewsDirection,
    pub facts: Vec<ComparisonNewsFactAssessment>,
    pub reasons: Vec<String>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ComparisonNewsInterpretation {
    pub rule_version: String,
    pub report_id: Uuid,
    pub candidate_ordinal: usize,
    pub event_id: String,
    pub candidate_hash: String,
    pub projection_hash: String,
    pub published_at: DateTime<Utc>,
    pub source: String,
    pub securities: Vec<ComparisonNewsSecurityFacts>,
    /// Ambiguous mappings are retained separately; these are not established associations.
    pub ambiguous_security_ids: Vec<String>,
    pub unmapped_facts: usize,
    pub content_hash: String,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ComparisonNewsFactInput {
    pub context: ComparisonFeatureContext,
    pub report_id: Uuid,
    pub report_as_of: DateTime<Utc>,
    pub candidate: StoredCandidate,
    pub projection: NewsEvidenceProjection,
    pub source: ComparisonSourceReference,
}

/// The actual immutable report/body/root existence is checked by the source adapter.
pub fn interpret_news_facts(
    input: &ComparisonNewsFactInput,
    rules: &ComparisonRules,
) -> Result<ComparisonNewsInterpretation> {
    rules.validate()?;
    input.context.validate()?;
    bounded_encoding(input, rules.maximum_batch_bytes)?;
    bounded_encoding(&input.candidate, rules.maximum_sample_bytes)?;
    validate_timestamp(input.report_as_of, "comparison_news_report_as_of")?;
    input.source.validate_for(&input.context)?;
    if input.source.family != ResearchFeatureFamily::News
        || input.source.source_as_of != input.report_as_of
        || input.report_as_of > input.context.trigger_at
        || input.source.received_at < input.candidate.anchor.first_read_at
        || input
            .source
            .known_at
            .at()
            .is_some_and(|at| at < input.candidate.anchor.published_at)
    {
        return Err(feature_conflict("comparison_news_source_context"));
    }
    let projected = project_news_candidate(
        input.report_id,
        input.report_as_of,
        input.context.mode,
        &input.candidate,
    )?;
    let projection_hash = content_hash(&projected)?;
    if projection_hash != content_hash(&input.projection)? {
        return Err(feature_conflict("comparison_news_original_projection"));
    }
    let security_id = |code: &str| {
        if input.context.provenance == Provenance::Synthetic {
            format!("TEST.{code}")
        } else {
            code.into()
        }
    };
    let mut mapped = BTreeMap::<&str, BTreeMap<usize, (bool, bool)>>::new();
    let mut mentions = BTreeSet::new();
    let mut assigned = BTreeSet::new();
    for link in &projected.links {
        let ThemeEvidenceRef::News { fact_index, .. } = &link.evidence else {
            return Err(feature_conflict("comparison_news_original_projection"));
        };
        let entry = mapped.entry(&link.security_id).or_default();
        if let Some(index) = fact_index {
            assigned.insert(*index);
            let flags = entry.entry(*index).or_default();
            flags.0 |= matches!(
                link.quality,
                EvidenceQuality::ExplicitSecurityCode | EvidenceQuality::VerifiedHistoricalName
            );
            flags.1 |= link
                .limitations
                .iter()
                .any(|r| r == "multiple_companies_in_fact");
        } else {
            mentions.insert(link.security_id.as_str());
        }
    }
    let mut interpretations = BTreeMap::new();
    for index in &assigned {
        interpretations.insert(
            *index,
            direction::interpret(
                &input.candidate.content.facts[*index],
                input.candidate.content.title_only,
            )?,
        );
    }
    let mut securities = Vec::with_capacity(mapped.len());
    for (code, fact_map) in mapped {
        let mut facts = Vec::with_capacity(fact_map.len());
        let mut reasons = vec![
            "reported_statement_not_verified_business_fact".into(),
            "direction_is_not_price_effect".into(),
        ];
        if mentions.contains(code) {
            reasons.push("article_mention_without_bound_fact".into());
        }
        for (index, (qualified, multiple)) in fact_map {
            let restriction = if input.source.known_at.at().is_none() {
                Some("news_source_time_unknown")
            } else if !qualified {
                Some("current_or_unverified_security_mapping")
            } else if multiple {
                Some("multiple_companies_in_fact")
            } else {
                None
            };
            let restricted;
            let result = if let Some(reason) = restriction {
                restricted = Interpretation::unknown(reason);
                &restricted
            } else {
                &interpretations[&index]
            };
            let original = &input.candidate.content.facts[index];
            facts.push(ComparisonNewsFactAssessment {
                fact_index: index,
                quote_span: original.quote_span.clone(),
                quote: original.quote.clone(),
                concrete_reported_fact: result.concrete,
                direction: result.direction,
                rule_matches: result.matches.clone(),
                reasons: result.reasons.clone(),
            });
        }
        let direction = direction::combine(
            facts.iter().map(|f| f.direction).chain(
                mentions
                    .contains(code)
                    .then_some(ComparisonNewsDirection::Unknown),
            ),
        );
        if direction == ComparisonNewsDirection::Unknown {
            reasons.push("candidate_direction_unknown".into());
        }
        securities.push(ComparisonNewsSecurityFacts {
            security_id: security_id(code),
            concrete_reported_fact: facts.iter().any(|f| f.concrete_reported_fact),
            direction,
            facts,
            reasons,
        });
    }
    let ambiguous_security_ids = input
        .candidate
        .content
        .entities
        .iter()
        .filter(|e| e.status == "ambiguous")
        .flat_map(|e| e.securities.iter().map(|s| security_id(s)))
        .collect::<BTreeSet<_>>()
        .into_iter()
        .collect();
    let mut result = ComparisonNewsInterpretation {
        rule_version: NEWS_DIRECTION_VERSION.into(),
        report_id: input.report_id,
        candidate_ordinal: input.candidate.ordinal,
        event_id: input.candidate.event_id.clone(),
        candidate_hash: content_hash(&input.candidate)?,
        projection_hash,
        published_at: input.candidate.anchor.published_at,
        source: input.source.fingerprint()?,
        securities,
        ambiguous_security_ids,
        unmapped_facts: input.candidate.content.facts.len() - assigned.len(),
        content_hash: String::new(),
    };
    bounded_encoding(&result, rules.maximum_sample_bytes)?;
    result.content_hash = content_hash(&(NEWS_DIRECTION_VERSION, &result))?;
    bounded_encoding(&result, rules.maximum_sample_bytes)?;
    Ok(result)
}

#[cfg(test)]
#[path = "comparison_news_facts_tests.rs"]
mod tests;
