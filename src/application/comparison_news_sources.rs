//! B4 facts from the current original report, with its complete frozen scan and duplicate groups.
use super::{
    comparison_price_sources,
    comparison_request::ComparisonRequest,
    comparison_samples::{ComparisonFeatureInput, size},
    error::Result,
    history_inputs::HistoryDaySource,
    research_news::ResearchNewsEvidence,
    research_queries::{ResearchReadContext, ResearchView},
    research_runs::ResearchRegistration,
};
use crate::domain::{
    comparison_features::{ComparisonFeatureContext, ComparisonSourceReference},
    comparison_news_features::{
        ComparisonNewsFeatures, ComparisonNewsInput, ComparisonNewsWindow, news_features,
    },
    comparison_rules::ComparisonRules,
    episode_contract::EpisodeObservation,
    policy::content_hash,
    research_capabilities::ResearchFeatureFamily,
    state_inputs::conflict,
    time::TimeEvidence,
};
use serde::Serialize;
use std::collections::BTreeMap;

pub trait ComparisonNewsRepository {
    fn comparison_news_day(
        &self,
        request: &ComparisonRequest,
        ordinal: usize,
    ) -> impl Future<Output = Result<ComparisonNewsDay>> + Send;
}

#[derive(Debug, Serialize)]
pub struct ComparisonNewsCandidate {
    pub sample_id: String,
    pub snapshot_id: String,
    pub population_member: bool,
    pub observation: EpisodeObservation,
}

#[derive(Serialize)]
pub(crate) struct NewsSelection {
    pub original: ResearchReadContext,
    pub ordinal: usize,
    pub candidate_day_hash: String,
    pub context: ComparisonFeatureContext,
    pub source: HistoryDaySource,
    pub candidates: Vec<ComparisonNewsCandidate>,
    pub expected_evidence_hash: String,
}

pub(crate) fn selection(
    view: &ResearchView,
    registration: &ResearchRegistration,
    ordinal: usize,
) -> Result<NewsSelection> {
    let base = comparison_price_sources::selection(view, registration, ordinal)?;
    let source = &registration.prepared.source;
    let snapshots: BTreeMap<_, _> = source
        .lineage
        .snapshots
        .iter()
        .map(|s| (s.snapshot_id.as_str(), s))
        .collect();
    let candidates = base
        .candidates
        .into_iter()
        .map(|c| {
            let snapshot = snapshots
                .get(c.snapshot_id.as_str())
                .ok_or_else(|| conflict("comparison_news_original_snapshot"))?;
            Ok(ComparisonNewsCandidate {
                sample_id: c.sample_id,
                snapshot_id: c.snapshot_id,
                population_member: c.population_member,
                observation: snapshot.observation.clone(),
            })
        })
        .collect::<Result<Vec<_>>>()?;
    let plan = NewsSelection {
        original: base.original,
        ordinal,
        candidate_day_hash: base.candidate_day_hash,
        context: base.context,
        source: source.day_sources[ordinal].clone(),
        candidates,
        expected_evidence_hash: source.capabilities.days[ordinal]
            .evidence_hashes
            .get(&ResearchFeatureFamily::News)
            .ok_or_else(|| conflict("comparison_news_original_evidence"))?
            .clone(),
    };
    size(&plan, ComparisonRules::baseline().maximum_frozen_bytes)?;
    Ok(plan)
}

/// A verified source token; serialization does not let a caller construct one.
#[derive(Debug, Serialize)]
pub struct ComparisonNewsDay {
    version: String,
    original: ResearchReadContext,
    ordinal: usize,
    candidate_day_hash: String,
    context: ComparisonFeatureContext,
    candidates: Vec<ComparisonNewsCandidate>,
    evidence: ResearchNewsEvidence,
    window: ComparisonNewsWindow,
    sources: BTreeMap<String, ComparisonSourceReference>,
    content_hash: String,
}
impl ComparisonNewsDay {
    pub fn context(&self) -> &ComparisonFeatureContext {
        &self.context
    }
    pub fn original(&self) -> &ResearchReadContext {
        &self.original
    }
    pub fn ordinal(&self) -> usize {
        self.ordinal
    }
    pub fn candidate_day_hash(&self) -> &str {
        &self.candidate_day_hash
    }
    pub fn candidates(&self) -> &[ComparisonNewsCandidate] {
        &self.candidates
    }
    pub fn evidence(&self) -> &ResearchNewsEvidence {
        &self.evidence
    }
    pub fn window(&self) -> &ComparisonNewsWindow {
        &self.window
    }
    pub fn sources(&self) -> &BTreeMap<String, ComparisonSourceReference> {
        &self.sources
    }
    pub fn content_hash(&self) -> &str {
        &self.content_hash
    }

    pub(crate) fn from_verified(
        plan: NewsSelection,
        evidence: ResearchNewsEvidence,
        mut window: ComparisonNewsWindow,
        retained: usize,
    ) -> Result<Self> {
        if evidence.content_hash != plan.expected_evidence_hash
            || evidence.report_id != plan.source.report_id
            || evidence.report_hash != plan.source.report_hash
            || evidence.source_day_hash != content_hash(&plan.source)?
            || evidence.input_manifest_hash != plan.source.input_manifest_hash
            || window.report_id != evidence.report_id
            || window.news_run_id != evidence.news_run_id
            || window.as_of != plan.source.as_of
            || window.expected_articles != evidence.accepted_articles
            || window.expected_candidates != evidence.candidates.len()
            || window.articles.len() != window.expected_articles
            || window.candidates.len() != window.expected_candidates
            || !window.source.is_empty()
        {
            return Err(conflict("comparison_news_original_evidence").into());
        }
        let reference = ComparisonSourceReference {
            family: ResearchFeatureFamily::News,
            source_key: format!("news_window:{}", evidence.news_run_id),
            root_hash: evidence.news_hash.clone(),
            content_hash: content_hash(&(&evidence, &window))?,
            source_as_of: plan.source.as_of,
            known_at: TimeEvidence::Unverified {
                at: plan.source.as_of,
                reason: "sealed_news_derivation; article_publication_times_verified_separately"
                    .into(),
            },
            received_at: evidence.latest_received_at,
            provenance: plan.context.provenance,
        };
        reference.validate_for(&plan.context)?;
        let id = reference.fingerprint()?;
        size(&(&id, &id, &reference), retained)?;
        window.source = id.clone();
        let mut result = Self {
            version: "comparison-original-news-day-v1".into(),
            original: plan.original,
            ordinal: plan.ordinal,
            candidate_day_hash: plan.candidate_day_hash,
            context: plan.context,
            candidates: plan.candidates,
            evidence,
            window,
            sources: BTreeMap::from([(id, reference)]),
            content_hash: String::new(),
        };
        result.content_hash = content_hash(&result)?;
        size(&result, ComparisonRules::baseline().maximum_frozen_bytes)?;
        Ok(result)
    }

    pub fn news_input(&self, sample_id: &str) -> Result<ComparisonNewsInput> {
        let candidate = self
            .candidates
            .iter()
            .find(|c| c.sample_id == sample_id)
            .ok_or_else(|| conflict("comparison_news_candidate"))?;
        // Reject before duplicating the potentially large shared report body.
        size(
            &(self, &self.window, &candidate.observation),
            ComparisonRules::baseline().maximum_frozen_bytes,
        )?;
        Ok(ComparisonNewsInput {
            context: self.context.clone(),
            report_id: self.window.report_id,
            observation: candidate.observation.clone(),
            window: Some(self.window.clone()),
        })
    }

    pub fn features(&self, sample_id: &str) -> Result<ComparisonNewsFeatures> {
        Ok(news_features(
            &self.news_input(sample_id)?,
            &self.sources,
            &ComparisonRules::baseline(),
        )?)
    }

    pub fn feature_input(&self, sample_id: &str) -> Result<ComparisonFeatureInput> {
        let result = ComparisonFeatureInput {
            sample_id: sample_id.into(),
            cells: self.features(sample_id)?.cells,
        };
        size(&result, ComparisonRules::baseline().maximum_sample_bytes)?;
        Ok(result)
    }
}
