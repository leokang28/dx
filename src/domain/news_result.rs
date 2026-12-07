//! Small evidence excerpts and immutable discovery-run contracts.
use super::{
    error::{DomainError, Result},
    news_entities::EntityDictionary,
    news_events::{EventFact, NewsCandidate},
    news_rules::{EventKind, NewsRules},
    news_similarity::{MappedCandidate, SimilarityResult},
    news_text::{ArticleObservation, TextSpan},
    policy::content_hash,
    time::Mode,
};
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use uuid::Uuid;

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct NewsRunRequest {
    pub intent_key: String,
    pub input_manifest_id: Uuid,
    pub as_of: DateTime<Utc>,
    pub mode: Mode,
    pub rules: NewsRules,
    pub dictionary: EntityDictionary,
}
impl NewsRunRequest {
    pub fn validate(&self) -> Result<()> {
        self.rules.validate()?;
        self.dictionary.validate()?;
        super::time::validate_timestamp(self.as_of, "as_of")?;
        if self.intent_key.is_empty() || self.intent_key.len() > 128 {
            return Err(DomainError::invalid(
                "intent_key",
                "bounded explicit run intent required",
            ));
        }
        Ok(())
    }
    pub fn identity_hash(&self) -> Result<String> {
        self.validate()?;
        content_hash(&(
            self.input_manifest_id,
            self.as_of,
            self.mode,
            self.rules.fingerprint()?,
            self.dictionary.fingerprint()?,
        ))
    }
}
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct NewsRun {
    pub id: Uuid,
    pub input_manifest_id: Uuid,
    pub as_of: DateTime<Utc>,
    pub mode: Mode,
    pub sealed: bool,
    pub article_count: usize,
    pub candidate_count: usize,
    pub content_hash: Option<String>,
}
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct FactEvidence {
    pub fact: EventFact,
    pub quote_span: TextSpan,
    pub quote: String,
}
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct CandidateContent {
    pub proposed_event_id: String,
    pub kind: Option<EventKind>,
    pub status: String,
    pub market_response_status: String,
    pub title_only: bool,
    pub business_signature: String,
    pub entities: Vec<super::news_entities::EntityMatch>,
    pub facts: Vec<FactEvidence>,
}
impl CandidateContent {
    pub fn from_candidate(mapped: &MappedCandidate, input: &[ArticleObservation]) -> Result<Self> {
        let candidate = &mapped.candidate;
        let a = &input
            .get(candidate.anchor)
            .ok_or_else(|| DomainError::invalid("anchor", "missing article"))?
            .article;
        let mut facts = Vec::new();
        for fact in &candidate.facts {
            let text = fact.evidence.text(a)?;
            let focus = fact
                .triggers
                .first()
                .map_or(fact.evidence.start, |s| s.start)
                - fact.evidence.start;
            let points = text
                .char_indices()
                .map(|(i, _)| i)
                .chain(std::iter::once(text.len()))
                .collect::<Vec<_>>();
            let focus_character = points.partition_point(|&p| p < focus);
            let start = focus_character.saturating_sub(64);
            let end = (start + 256).min(points.len() - 1);
            let quote_span = TextSpan {
                field: fact.evidence.field.clone(),
                start: fact.evidence.start + points[start],
                end: fact.evidence.start + points[end],
            };
            let quote = quote_span.text(a)?.to_owned();
            facts.push(FactEvidence {
                fact: fact.clone(),
                quote_span,
                quote,
            });
        }
        let content = Self {
            proposed_event_id: candidate.proposed_event_id.clone(),
            kind: candidate.kind,
            status: candidate.status.clone(),
            market_response_status: "not_evaluated".into(),
            title_only: candidate.title_only,
            business_signature: candidate.business_signature.clone(),
            entities: mapped.entities.clone(),
            facts,
        };
        if serde_json::to_vec(&content)
            .map_err(|_| DomainError::invalid("candidate", "cannot encode candidate"))?
            .len()
            > 1024 * 1024
        {
            return Err(DomainError::new(
                "capacity_exceeded",
                "candidate",
                "derived candidate exceeds 1 MiB",
            ));
        }
        Ok(content)
    }
}
pub fn kind_key(kind: Option<EventKind>) -> &'static str {
    match kind {
        Some(EventKind::Order) => "order",
        Some(EventKind::Earnings) => "earnings",
        Some(EventKind::CapacityProduct) => "capacity_product",
        Some(EventKind::PolicyRegulation) => "policy_regulation",
        Some(EventKind::ClarificationRisk) => "clarification_risk",
        None => "unclassified_article",
    }
}
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct StoredCandidate {
    pub ordinal: usize,
    pub event_id: String,
    pub member_count: usize,
    pub content: CandidateContent,
    pub anchor: ArticleEvidence,
}
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct ArticleEvidence {
    pub id: Uuid,
    pub input_unit_id: Uuid,
    pub member_ordinal: usize,
    pub source: String,
    pub public_id: String,
    pub source_content_hash: String,
    pub published_at: DateTime<Utc>,
    pub first_read_at: DateTime<Utc>,
    pub title_only: bool,
    pub title_excerpt: String,
    pub source_url: Option<String>,
}
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct NewsRunResult {
    pub run: NewsRun,
    pub candidates: Vec<StoredCandidate>,
    pub similarities: SimilarityResult,
}
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct EventRelationRequest {
    pub from_event: String,
    pub to_event: String,
    pub kind: String,
    pub evidence_id: Uuid,
    pub effective_at: DateTime<Utc>,
    pub known_at: DateTime<Utc>,
    pub reason: String,
}
impl EventRelationRequest {
    pub fn validate(&self) -> Result<()> {
        if self.from_event == self.to_event
            || !["merge", "split", "updates", "refutes"].contains(&self.kind.as_str())
            || self.reason.trim().is_empty()
            || self.reason.len() > 1024
        {
            return Err(DomainError::invalid(
                "relation",
                "invalid event relationship",
            ));
        }
        super::time::validate_timestamp(self.effective_at, "effective_at")?;
        super::time::validate_timestamp(self.known_at, "known_at")?;
        Ok(())
    }
}
#[derive(Clone, Debug)]
pub struct CandidateStage<'a> {
    pub ordinal: usize,
    pub candidate: &'a NewsCandidate,
    pub content: &'a CandidateContent,
    pub observations: &'a [ArticleObservation],
}
