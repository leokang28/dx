//! B5 from all original discovery groups, independently of member-validation eligibility.
use super::{
    comparison_price_sources,
    comparison_request::ComparisonRequest,
    comparison_samples::{ComparisonFeatureInput, size},
    error::Result,
    history_inputs::HistoryDaySource,
    research_groups::ResearchGroupEvidence,
    research_market::ResearchMarketEvidence,
    research_queries::{ResearchReadContext, ResearchView},
    research_runs::ResearchRegistration,
};
use crate::domain::{
    comparison_features::{ComparisonFeatureContext, ComparisonSourceReference},
    comparison_group_features::{
        ComparisonGroupFeatures, ComparisonGroupInput, ComparisonGroupWindow, group_features,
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

pub trait ComparisonGroupRepository {
    fn comparison_group_day(
        &self,
        request: &ComparisonRequest,
        ordinal: usize,
    ) -> impl Future<Output = Result<ComparisonGroupDay>> + Send;
}

#[derive(Debug, Serialize)]
pub struct ComparisonGroupCandidate {
    pub sample_id: String,
    pub snapshot_id: String,
    pub population_member: bool,
    pub observation: EpisodeObservation,
}

#[derive(Serialize)]
pub(crate) struct GroupSelection {
    pub original: ResearchReadContext,
    pub ordinal: usize,
    pub candidate_day_hash: String,
    pub context: ComparisonFeatureContext,
    pub source: HistoryDaySource,
    pub candidates: Vec<ComparisonGroupCandidate>,
    pub expected_market_hash: String,
    pub expected_group_hash: String,
}

pub(crate) fn selection(
    view: &ResearchView,
    registration: &ResearchRegistration,
    ordinal: usize,
) -> Result<GroupSelection> {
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
                .ok_or_else(|| conflict("comparison_group_original_snapshot"))?;
            Ok(ComparisonGroupCandidate {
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
            .ok_or_else(|| conflict("comparison_group_original_evidence"))
    };
    let plan = GroupSelection {
        original: base.original,
        ordinal,
        candidate_day_hash: base.candidate_day_hash,
        context: base.context,
        source: source.day_sources[ordinal].clone(),
        candidates,
        expected_market_hash: expected(ResearchFeatureFamily::PriceHistory)?,
        expected_group_hash: expected(ResearchFeatureFamily::AbnormalGroups)?,
    };
    size(&plan, ComparisonRules::baseline().maximum_frozen_bytes)?;
    Ok(plan)
}

/// Verified original sources; callers cannot deserialize or construct this proof.
#[derive(Debug, Serialize)]
pub struct ComparisonGroupDay {
    version: String,
    original: ResearchReadContext,
    ordinal: usize,
    candidate_day_hash: String,
    context: ComparisonFeatureContext,
    candidates: Vec<ComparisonGroupCandidate>,
    market: ResearchMarketEvidence,
    evidence: ResearchGroupEvidence,
    window: ComparisonGroupWindow,
    sources: BTreeMap<String, ComparisonSourceReference>,
    content_hash: String,
}
impl ComparisonGroupDay {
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
    pub fn candidates(&self) -> &[ComparisonGroupCandidate] {
        &self.candidates
    }
    pub fn market(&self) -> &ResearchMarketEvidence {
        &self.market
    }
    pub fn evidence(&self) -> &ResearchGroupEvidence {
        &self.evidence
    }
    pub fn window(&self) -> &ComparisonGroupWindow {
        &self.window
    }
    pub fn sources(&self) -> &BTreeMap<String, ComparisonSourceReference> {
        &self.sources
    }
    pub fn content_hash(&self) -> &str {
        &self.content_hash
    }

    pub(crate) fn from_verified(
        plan: GroupSelection,
        market: ResearchMarketEvidence,
        evidence: ResearchGroupEvidence,
        mut window: ComparisonGroupWindow,
        retained: usize,
    ) -> Result<Self> {
        if market.content_hash != plan.expected_market_hash
            || evidence.content_hash != plan.expected_group_hash
            || evidence.market_evidence_hash != market.content_hash
            || evidence.report_id != plan.source.report_id
            || evidence.report_hash != plan.source.report_hash
            || evidence.source_day_hash != content_hash(&plan.source)?
            || market.source_day_hash != evidence.source_day_hash
            || window.report_id != evidence.report_id
            || window.run.id != evidence.market_run_id
            || window.run.content_hash.as_deref() != Some(evidence.market_hash.as_str())
            || window.run.as_of != plan.source.as_of
            || window.expected_groups != evidence.groups.len()
            || window.groups.len() != window.expected_groups
            || !window.source.is_empty()
        {
            return Err(conflict("comparison_group_original_evidence").into());
        }
        let reference = ComparisonSourceReference {
            family: ResearchFeatureFamily::AbnormalGroups,
            source_key: format!("group_window:{}", evidence.market_run_id),
            root_hash: evidence.market_hash.clone(),
            content_hash: content_hash(&(&market, &evidence, &window))?,
            source_as_of: plan.source.as_of,
            known_at: TimeEvidence::Unverified {
                at: plan.source.as_of,
                reason: "sealed_daily_group_derivation_with_unverified_publication_time".into(),
            },
            received_at: evidence.latest_received_at,
            provenance: plan.context.provenance,
        };
        reference.validate_for(&plan.context)?;
        let id = reference.fingerprint()?;
        size(&(&id, &id, &reference), retained)?;
        window.source = id.clone();
        let mut result = Self {
            version: "comparison-original-group-day-v1".into(),
            original: plan.original,
            ordinal: plan.ordinal,
            candidate_day_hash: plan.candidate_day_hash,
            context: plan.context,
            candidates: plan.candidates,
            market,
            evidence,
            window,
            sources: BTreeMap::from([(id, reference)]),
            content_hash: String::new(),
        };
        result.content_hash = content_hash(&result)?;
        size(&result, ComparisonRules::baseline().maximum_frozen_bytes)?;
        Ok(result)
    }

    pub fn group_input(&self, sample_id: &str) -> Result<ComparisonGroupInput> {
        let candidate = self
            .candidates
            .iter()
            .find(|c| c.sample_id == sample_id)
            .ok_or_else(|| conflict("comparison_group_candidate"))?;
        size(
            &(self, &self.window, &candidate.observation),
            ComparisonRules::baseline().maximum_frozen_bytes,
        )?;
        Ok(ComparisonGroupInput {
            context: self.context.clone(),
            report_id: self.window.report_id,
            observation: candidate.observation.clone(),
            window: Some(self.window.clone()),
        })
    }

    pub fn features(&self, sample_id: &str) -> Result<ComparisonGroupFeatures> {
        Ok(group_features(
            &self.group_input(sample_id)?,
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
