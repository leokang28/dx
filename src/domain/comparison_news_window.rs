//! Complete original report news inventory; source adapters prove its immutable parent roots.
use super::{
    comparison_features::{
        ComparisonFeatureContext, ComparisonFeatureCoverage, ComparisonSourceReference,
        feature_conflict,
    },
    comparison_rules::ComparisonRules,
    episode_contract::{EpisodeObservation, EpisodeRules, digest},
    error::{DomainError, Result},
    news_input::{NewsKey, NewsReadRequest},
    news_result::{ArticleEvidence, StoredCandidate},
    policy::content_hash,
    research_capabilities::ResearchFeatureFamily,
    research_rules::ResearchRules,
    state_inputs::bounded_encoding,
    theme_news::NewsEvidenceProjection,
    time::validate_timestamp,
};
use chrono::{DateTime, Duration, Utc};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};
use uuid::Uuid;

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ComparisonNewsScan {
    pub unit_id: Uuid,
    pub request: NewsReadRequest,
    pub scanned: usize,
    pub accepted: usize,
    pub rejected: usize,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ComparisonNewsWindowCandidate {
    pub candidate: StoredCandidate,
    pub projection: NewsEvidenceProjection,
    pub article_ids: Vec<Uuid>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ComparisonNewsWindow {
    pub report_id: Uuid,
    pub news_run_id: Uuid,
    pub as_of: DateTime<Utc>,
    pub from: DateTime<Utc>,
    pub to: DateTime<Utc>,
    pub complete_scan: bool,
    pub scans: Vec<ComparisonNewsScan>,
    pub expected_articles: usize,
    pub expected_candidates: usize,
    pub articles: Vec<ArticleEvidence>,
    pub candidates: Vec<ComparisonNewsWindowCandidate>,
    pub similarity_status: String,
    pub source: String,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ComparisonNewsInput {
    pub context: ComparisonFeatureContext,
    pub report_id: Uuid,
    pub observation: EpisodeObservation,
    pub window: Option<ComparisonNewsWindow>,
}

#[derive(Serialize)]
pub(super) struct ValidatedWindow<'a> {
    pub source: &'a ComparisonSourceReference,
    pub coverage: ComparisonFeatureCoverage,
    pub scanned: usize,
    pub rejected: usize,
    pub missing: Option<&'static str>,
    pub groups: Vec<String>,
    pub first_publications: Vec<DateTime<Utc>>,
}

fn capacity() -> DomainError {
    DomainError::new(
        "capacity_exceeded",
        "comparison_news_window",
        "registered news inventory, reference or projection work budget exceeded",
    )
}
fn add(total: &mut usize, n: usize) -> Result<()> {
    *total = total.checked_add(n).ok_or_else(capacity)?;
    Ok(())
}

impl ComparisonNewsInput {
    pub(super) fn validate_context(&self, rules: &ComparisonRules) -> Result<()> {
        NewsInputView::from(self).validate_context(rules)
    }
}

/// Serialization is identical to the public owned input; the window stays borrowed.
#[derive(Clone, Copy, Serialize)]
pub(super) struct NewsInputView<'a> {
    pub context: &'a ComparisonFeatureContext,
    pub report_id: Uuid,
    pub observation: &'a EpisodeObservation,
    pub window: Option<&'a ComparisonNewsWindow>,
}
impl<'a> From<&'a ComparisonNewsInput> for NewsInputView<'a> {
    fn from(input: &'a ComparisonNewsInput) -> Self {
        Self {
            context: &input.context,
            report_id: input.report_id,
            observation: &input.observation,
            window: input.window.as_ref(),
        }
    }
}
impl NewsInputView<'_> {
    pub(super) fn validate_context(&self, rules: &ComparisonRules) -> Result<()> {
        rules.validate()?;
        self.context.validate()?;
        self.observation.validate(&EpisodeRules::baseline())?;
        bounded_encoding(self, rules.maximum_batch_bytes)?;
        if self.report_id.is_nil() || self.observation.provenance != self.context.provenance {
            return Err(feature_conflict("comparison_news_original_context"));
        }
        Ok(())
    }
}

pub(super) fn validate_window<'a>(
    context: &ComparisonFeatureContext,
    report_id: Uuid,
    window: &ComparisonNewsWindow,
    inventory: &'a BTreeMap<String, ComparisonSourceReference>,
    rules: &ComparisonRules,
) -> Result<ValidatedWindow<'a>> {
    bounded_encoding(&inventory, rules.maximum_frozen_bytes)?;
    if window.expected_articles > 700000
        || window.articles.len() > 700000
        || window.expected_candidates > 10000
        || window.candidates.len() > 10000
        || window.scans.len() > 256
    {
        return Err(capacity());
    }
    for at in [window.as_of, window.from, window.to] {
        validate_timestamp(at, "comparison_news_window_time")?;
    }
    if window.report_id != report_id
        || window.news_run_id.is_nil()
        || window.as_of != context.trigger_at
        || window.from >= window.to
        || window.to > window.as_of
        || window.to - window.from > Duration::days(7)
        || window.articles.len() != window.expected_articles
        || window.candidates.len() != window.expected_candidates
        || !["complete", "comparison_budget_exceeded"].contains(&window.similarity_status.as_str())
    {
        return Err(feature_conflict("comparison_news_window_context"));
    }
    let source = inventory
        .get(&window.source)
        .ok_or_else(|| feature_conflict("comparison_news_window_reference"))?;
    source.validate_for(context)?;
    if source.fingerprint()? != window.source
        || source.family != ResearchFeatureFamily::News
        || source.source_as_of != window.as_of
    {
        return Err(feature_conflict("comparison_news_window_reference"));
    }
    let (mut scanned, mut accepted, mut rejected) = (0, 0, 0);
    let mut units = BTreeMap::new();
    let mut previous_to = window.from;
    let mut complete = window.complete_scan;
    for scan in &window.scans {
        scan.request.validate()?;
        if scan.unit_id.is_nil()
            || scan.request.as_of != window.as_of
            || scan.request.from < previous_to
            || scan.request.to > window.to
            || scan.accepted.checked_add(scan.rejected) != Some(scan.scanned)
            || units.insert(scan.unit_id, scan).is_some()
        {
            return Err(feature_conflict("comparison_news_scan_inventory"));
        }
        complete &= previous_to == scan.request.from;
        previous_to = scan.request.to;
        add(&mut scanned, scan.scanned)?;
        add(&mut accepted, scan.accepted)?;
        add(&mut rejected, scan.rejected)?;
    }
    complete &= previous_to == window.to;
    if accepted != window.expected_articles
        || window.articles.windows(2).any(|p| p[0].id >= p[1].id)
    {
        return Err(feature_conflict("comparison_news_article_inventory"));
    }
    let mut article_by_id = BTreeMap::new();
    let mut source_keys = BTreeSet::new();
    let mut input_keys = BTreeSet::new();
    let mut unit_articles = BTreeMap::<Uuid, usize>::new();
    for article in &window.articles {
        (NewsKey {
            published_at: article.published_at,
            public_id: article.public_id.clone(),
        })
        .validate()?;
        validate_timestamp(article.first_read_at, "comparison_news_received_at")?;
        let scan = units
            .get(&article.input_unit_id)
            .ok_or_else(|| feature_conflict("comparison_news_article_unit"))?;
        if article.id.is_nil()
            || article.source.trim().is_empty()
            || article.source.len() > 64
            || !digest(&article.source_content_hash)
            || article.title_excerpt.chars().count() > 512
            || article.member_ordinal >= scan.scanned
            || article.published_at < scan.request.from
            || article.published_at >= scan.request.to
            || article.first_read_at > source.received_at
            || source
                .known_at
                .at()
                .is_some_and(|at| at < article.published_at)
            || !source_keys.insert((&article.source, &article.public_id))
            || !input_keys.insert((article.input_unit_id, article.member_ordinal))
        {
            return Err(feature_conflict("comparison_news_article_evidence"));
        }
        article_by_id.insert(article.id, article);
        *unit_articles.entry(article.input_unit_id).or_default() += 1;
    }
    if window
        .scans
        .iter()
        .any(|s| unit_articles.get(&s.unit_id).copied().unwrap_or(0) != s.accepted)
    {
        return Err(feature_conflict("comparison_news_article_unit_count"));
    }
    let mut groups = Vec::with_capacity(window.candidates.len());
    let mut first_publications = Vec::with_capacity(window.candidates.len());
    let mut group_by_article = BTreeMap::new();
    let (mut references, mut projection_pairs) = (0, 0);
    for (ordinal, row) in window.candidates.iter().enumerate() {
        let candidate = &row.candidate;
        add(&mut references, row.article_ids.len())?;
        add(
            &mut projection_pairs,
            candidate
                .content
                .entities
                .len()
                .checked_mul(candidate.content.facts.len())
                .ok_or_else(capacity)?,
        )?;
        if references > ResearchRules::baseline().maximum_member_references
            || projection_pairs > EpisodeRules::baseline().max_match_operations
        {
            return Err(capacity());
        }
        if candidate.ordinal != ordinal
            || !digest(&candidate.event_id)
            || candidate.member_count == 0
            || candidate.member_count != row.article_ids.len()
            || row.article_ids.windows(2).any(|p| p[0] >= p[1])
            || row.article_ids.binary_search(&candidate.anchor.id).is_err()
        {
            return Err(feature_conflict("comparison_news_candidate_inventory"));
        }
        let anchor = article_by_id
            .get(&candidate.anchor.id)
            .ok_or_else(|| feature_conflict("comparison_news_anchor"))?;
        if content_hash(&candidate.anchor)? != content_hash(anchor)? {
            return Err(feature_conflict("comparison_news_anchor"));
        }
        let group = content_hash(&row.article_ids)?;
        let mut earliest = candidate.anchor.published_at;
        let mut latest = earliest;
        for id in &row.article_ids {
            let article = article_by_id
                .get(id)
                .ok_or_else(|| feature_conflict("comparison_news_candidate_article"))?;
            if group_by_article
                .insert(*id, group.clone())
                .is_some_and(|prior| prior != group)
            {
                return Err(feature_conflict("comparison_news_duplicate_group"));
            }
            earliest = earliest.min(article.published_at);
            latest = latest.max(article.published_at);
        }
        if latest - earliest >= Duration::days(7) {
            return Err(feature_conflict("comparison_news_duplicate_window"));
        }
        groups.push(group);
        first_publications.push(earliest);
    }
    if group_by_article.len() != window.articles.len() {
        return Err(feature_conflict("comparison_news_orphan_article"));
    }
    let missing = if !complete {
        Some("news_scan_incomplete")
    } else if source.known_at.at().is_none() {
        Some("news_source_time_unknown")
    } else if rejected > 0 {
        Some("news_source_rows_rejected")
    } else {
        None
    };
    Ok(ValidatedWindow {
        source,
        coverage: ComparisonFeatureCoverage {
            covered: accepted,
            expected: complete.then_some(scanned),
        },
        scanned,
        rejected,
        missing,
        groups,
        first_publications,
    })
}
