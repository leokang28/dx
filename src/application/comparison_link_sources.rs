//! Original typed associations bound to the complete, immutable research publication.
use super::{
    comparison_price_sources,
    comparison_request::ComparisonRequest,
    comparison_samples::{ComparisonFeatureInput, size},
    error::Result,
    history_inputs::HistoryDaySource,
    research_links::ResearchLinkEvidence,
    research_queries::{ResearchReadContext, ResearchView},
    research_runs::ResearchRegistration,
};
use crate::domain::{
    comparison_features::{ComparisonFeatureContext, ComparisonSourceReference},
    comparison_link_features::{
        ComparisonLinkFeatures, ComparisonLinkInput, ComparisonLinkWindow, link_features,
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

pub trait ComparisonLinkRepository {
    fn comparison_link_day(
        &self,
        request: &ComparisonRequest,
        ordinal: usize,
    ) -> impl Future<Output = Result<ComparisonLinkDay>> + Send;
}

#[derive(Debug, Serialize)]
pub struct ComparisonLinkCandidate {
    pub sample_id: String,
    pub snapshot_id: String,
    pub population_member: bool,
    pub observation: EpisodeObservation,
}

#[derive(Serialize)]
pub(crate) struct LinkSelection {
    pub original: ResearchReadContext,
    pub ordinal: usize,
    pub candidate_day_hash: String,
    pub context: ComparisonFeatureContext,
    pub source: HistoryDaySource,
    pub candidates: Vec<ComparisonLinkCandidate>,
    pub expected_market_hash: String,
    pub expected_news_hash: String,
    pub expected_group_hash: String,
    pub expected_link_hash: String,
}

pub(crate) fn selection(
    view: &ResearchView,
    registration: &ResearchRegistration,
    ordinal: usize,
) -> Result<LinkSelection> {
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
                .ok_or_else(|| conflict("comparison_link_original_snapshot"))?;
            Ok(ComparisonLinkCandidate {
                sample_id: c.sample_id,
                snapshot_id: c.snapshot_id,
                population_member: c.population_member,
                observation: snapshot.observation.clone(),
            })
        })
        .collect::<Result<Vec<_>>>()?;
    let expected = |family| {
        source.capabilities.days[ordinal]
            .evidence_hashes
            .get(&family)
            .cloned()
            .ok_or_else(|| conflict("comparison_link_original_evidence"))
    };
    let plan = LinkSelection {
        original: base.original,
        ordinal,
        candidate_day_hash: base.candidate_day_hash,
        context: base.context,
        source: source.day_sources[ordinal].clone(),
        candidates,
        expected_market_hash: expected(ResearchFeatureFamily::PriceHistory)?,
        expected_news_hash: expected(ResearchFeatureFamily::News)?,
        expected_group_hash: expected(ResearchFeatureFamily::AbnormalGroups)?,
        expected_link_hash: expected(ResearchFeatureFamily::DynamicLinks)?,
    };
    size(&plan, ComparisonRules::baseline().maximum_frozen_bytes)?;
    Ok(plan)
}

/// Verified original material: no public constructor or deserialization grants this proof.
#[derive(Debug, Serialize)]
pub struct ComparisonLinkDay {
    version: String,
    original: ResearchReadContext,
    ordinal: usize,
    candidate_day_hash: String,
    context: ComparisonFeatureContext,
    candidates: Vec<ComparisonLinkCandidate>,
    evidence: ResearchLinkEvidence,
    window: ComparisonLinkWindow,
    sources: BTreeMap<String, ComparisonSourceReference>,
    content_hash: String,
}
impl ComparisonLinkDay {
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
    pub fn candidates(&self) -> &[ComparisonLinkCandidate] {
        &self.candidates
    }
    pub fn evidence(&self) -> &ResearchLinkEvidence {
        &self.evidence
    }
    pub fn window(&self) -> &ComparisonLinkWindow {
        &self.window
    }
    pub fn sources(&self) -> &BTreeMap<String, ComparisonSourceReference> {
        &self.sources
    }
    pub fn content_hash(&self) -> &str {
        &self.content_hash
    }

    pub(crate) fn from_verified(
        plan: LinkSelection,
        evidence: ResearchLinkEvidence,
        mut window: ComparisonLinkWindow,
        retained: usize,
    ) -> Result<Self> {
        if evidence.content_hash != plan.expected_link_hash
            || evidence.news_evidence_hash != plan.expected_news_hash
            || evidence.group_evidence_hash != plan.expected_group_hash
            || evidence.report_id != plan.source.report_id
            || evidence.report_hash != plan.source.report_hash
            || evidence.source_day_hash != content_hash(&plan.source)?
            || evidence.evidence_run_id != plan.source.evidence_run_id
            || evidence.evidence_hash != plan.source.evidence_hash
            || window.run.id != evidence.evidence_run_id
            || window.run.report_id != evidence.report_id
            || window.run.content_hash.as_deref() != Some(evidence.evidence_hash.as_str())
            || window.run.context.as_of != plan.source.as_of
            || window.run.dataset_id != evidence.business_dataset_id
            || window.business_hash != plan.source.evidence_business_hash
            || window.run.expected_links != evidence.links.len()
            || content_hash(&window.links)? != content_hash(&evidence.links)?
            || window.run.expected_observations != window.observations.len()
            || !window.source.is_empty()
        {
            return Err(conflict("comparison_link_original_evidence").into());
        }
        let reference = ComparisonSourceReference {
            family: ResearchFeatureFamily::DynamicLinks,
            source_key: format!("link_window:{}", evidence.evidence_run_id),
            root_hash: evidence.evidence_hash.clone(),
            content_hash: window.material_hash()?,
            source_as_of: plan.source.as_of,
            known_at: TimeEvidence::Unverified {
                at: plan.source.as_of,
                reason: "sealed_association_derivation; per_link_time_and_quality_preserved".into(),
            },
            received_at: evidence.latest_received_at,
            provenance: plan.context.provenance,
        };
        reference.validate_for(&plan.context)?;
        let id = reference.fingerprint()?;
        size(&(&id, &id, &reference), retained)?;
        window.source = id.clone();
        let mut result = Self {
            version: "comparison-original-link-day-v1".into(),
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

    pub fn link_input(&self, sample_id: &str) -> Result<ComparisonLinkInput> {
        let candidate = self
            .candidates
            .iter()
            .find(|c| c.sample_id == sample_id)
            .ok_or_else(|| conflict("comparison_link_candidate"))?;
        size(
            &(self, &self.window, &candidate.observation),
            ComparisonRules::baseline().maximum_frozen_bytes,
        )?;
        Ok(ComparisonLinkInput {
            context: self.context.clone(),
            report_id: self.window.run.report_id,
            observation: candidate.observation.clone(),
            window: Some(self.window.clone()),
        })
    }

    pub fn features(&self, sample_id: &str) -> Result<ComparisonLinkFeatures> {
        Ok(link_features(
            &self.link_input(sample_id)?,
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
