//! Immutable query prefixes. Read availability never replaces frozen training clocks.
use super::{
    error::Result,
    research_persistence::ResearchResult,
    research_runs::ResearchRegistration,
    research_samples::{ResearchSampleBatchPlan, ResearchSampleCounts},
};
use crate::domain::{
    episode_contract::digest,
    policy::content_hash,
    research_capabilities::ResearchCapabilities,
    research_dependencies::ResearchDependencyCounts,
    research_request::ResearchRunRequest,
    research_rules::ResearchRules,
    state_inputs::{bounded_encoding, conflict},
    time::validate_timestamp,
};
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use uuid::Uuid;

fn include_result() -> bool {
    true
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ResearchViewRequest {
    pub job_id: Uuid,
    pub read_as_of: DateTime<Utc>,
    /// Count, not last ordinal. None selects the currently visible complete prefix once.
    pub through_batches: Option<usize>,
    #[serde(default = "include_result")]
    pub include_result: bool,
}
impl ResearchViewRequest {
    pub fn validate(&self) -> Result<()> {
        validate_timestamp(self.read_as_of, "research_read_as_of")?;
        if self.job_id.is_nil() || self.through_batches.is_some_and(|n| n > 512) {
            return Err(conflict("research_view_request").into());
        }
        Ok(())
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ResearchReadContext {
    pub job_id: Uuid,
    pub read_as_of: DateTime<Utc>,
    pub registered_at: DateTime<Utc>,
    pub build_fingerprint: String,
    pub business_hash: String,
    pub preparation_hash: String,
    pub source_index_hash: String,
    pub rule_version: String,
    pub rule_hash: String,
    pub target_hash: String,
    pub partitions_hash: String,
    pub through_batches: usize,
    pub result_hash: Option<String>,
    pub view_hash: String,
}
impl ResearchReadContext {
    pub fn validate(&self) -> Result<()> {
        validate_timestamp(self.read_as_of, "research_read_as_of")?;
        validate_timestamp(self.registered_at, "research_registered_at")?;
        if self.job_id.is_nil()
            || self.registered_at > self.read_as_of
            || self.through_batches > 512
            || self.rule_version != ResearchRules::baseline().version
            || [
                &self.build_fingerprint,
                &self.business_hash,
                &self.preparation_hash,
                &self.source_index_hash,
                &self.rule_hash,
                &self.target_hash,
                &self.partitions_hash,
                &self.view_hash,
            ]
            .iter()
            .any(|h| !digest(h))
            || self.result_hash.as_ref().is_some_and(|h| !digest(h))
        {
            return Err(conflict("research_read_context").into());
        }
        Ok(())
    }
    pub fn request(&self) -> Result<ResearchViewRequest> {
        self.validate()?;
        Ok(ResearchViewRequest {
            job_id: self.job_id,
            read_as_of: self.read_as_of,
            through_batches: Some(self.through_batches),
            include_result: self.result_hash.is_some(),
        })
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ResearchBatchIndex {
    pub plan: ResearchSampleBatchPlan,
    pub available_at: DateTime<Utc>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ResearchVisibleResult {
    pub available_at: DateTime<Utc>,
    pub content: ResearchResult,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ResearchView {
    pub context: ResearchReadContext,
    pub registration_kind: String,
    pub configuration: ResearchRunRequest,
    pub counts: ResearchSampleCounts,
    pub dependencies: ResearchDependencyCounts,
    pub capabilities: ResearchCapabilities,
    pub expected_batches: usize,
    pub committed_samples: usize,
    /// True until a complete result is included in this particular frozen view.
    pub partial: bool,
    pub batches: Vec<ResearchBatchIndex>,
    pub result: Option<ResearchVisibleResult>,
}
impl ResearchView {
    /// The repository has validated registration and physical publication inventory.
    pub fn from_registration(
        registration: &ResearchRegistration,
        read_as_of: DateTime<Utc>,
        batches: Vec<ResearchBatchIndex>,
        result: Option<ResearchVisibleResult>,
    ) -> Result<Self> {
        if let Some(result) = &result
            && result.content != ResearchResult::from_registration(registration)?
        {
            return Err(conflict("research_view_result").into());
        }
        let prepared = &registration.prepared;
        for (ordinal, index) in batches.iter().enumerate() {
            if prepared.preparation.batches.get(ordinal) != Some(&index.plan) {
                return Err(conflict("research_view_batch").into());
            }
        }
        let configuration = registration.request.clone();
        let mut view = Self {
            context: ResearchReadContext {
                job_id: registration.job_id,
                read_as_of,
                registered_at: registration.registered_at,
                build_fingerprint: prepared.build_fingerprint.clone(),
                business_hash: registration.business_hash.clone(),
                preparation_hash: prepared.content_hash.clone(),
                source_index_hash: prepared.source.content_hash.clone(),
                rule_version: configuration.rules.version.clone(),
                rule_hash: configuration.rules.content_hash()?,
                target_hash: content_hash(&configuration.target)?,
                partitions_hash: content_hash(&configuration.partitions)?,
                through_batches: batches.len(),
                result_hash: result.as_ref().map(|r| r.content.content_hash.clone()),
                view_hash: "0".repeat(64),
            },
            registration_kind: "historical_simulation".into(),
            configuration,
            counts: prepared.preparation.counts.clone(),
            dependencies: prepared.preparation.dependencies.counts.clone(),
            capabilities: prepared.source.capabilities.matrix.clone(),
            expected_batches: prepared.preparation.batches.len(),
            committed_samples: batches.iter().map(|b| b.plan.samples).sum(),
            partial: result.is_none(),
            batches,
            result,
        };
        view.context.view_hash = view.fingerprint()?;
        view.validate()?;
        Ok(view)
    }

    pub fn fingerprint(&self) -> Result<String> {
        bounded_encoding(self, ResearchRules::baseline().maximum_frozen_bytes)?;
        let mut value = self.clone();
        value.context.view_hash.clear();
        Ok(content_hash(&("research-view-v1", value))?)
    }
    pub fn validate(&self) -> Result<()> {
        self.context.validate()?;
        self.configuration.validate()?;
        let c = &self.context;
        let rules = &self.configuration.rules;
        if self.registration_kind != "historical_simulation"
            || c.business_hash != self.configuration.business_hash(&c.build_fingerprint)?
            || c.rule_hash != rules.content_hash()?
            || c.rule_version != rules.version
            || c.target_hash != content_hash(&self.configuration.target)?
            || c.partitions_hash != content_hash(&self.configuration.partitions)?
            || self.counts.registered > rules.maximum_samples
            || self.expected_batches != self.counts.registered.div_ceil(rules.batch_size)
            || c.through_batches != self.batches.len()
            || self.batches.len() > self.expected_batches
            || self.committed_samples != self.batches.iter().map(|b| b.plan.samples).sum::<usize>()
            || self.partial != self.result.is_none()
            || c.result_hash != self.result.as_ref().map(|r| r.content.content_hash.clone())
            || c.view_hash != self.fingerprint()?
        {
            return Err(conflict("research_view").into());
        }
        let mut previous = c.registered_at;
        for (ordinal, index) in self.batches.iter().enumerate() {
            validate_timestamp(index.available_at, "research_batch_available_at")?;
            let expected =
                (self.counts.registered - ordinal * rules.batch_size).min(rules.batch_size);
            if index.plan.ordinal != ordinal
                || index.plan.first_sample != ordinal * rules.batch_size
                || index.plan.samples != expected
                || !digest(&index.plan.content_hash)
                || index.available_at < previous
                || index.available_at > c.read_as_of
            {
                return Err(conflict("research_view_batch").into());
            }
            previous = index.available_at;
        }
        if let Some(result) = &self.result {
            validate_timestamp(result.available_at, "research_result_available_at")?;
            let r = &result.content;
            if self.batches.len() != self.expected_batches
                || result.available_at < previous
                || result.available_at > c.read_as_of
                || r.job_id != c.job_id
                || r.registered_at != c.registered_at
                || r.registration_kind != self.registration_kind
                || r.business_hash != c.business_hash
                || r.preparation_hash != c.preparation_hash
                || r.source_index_hash != c.source_index_hash
                || r.build_fingerprint != c.build_fingerprint
                || r.rule_hash != c.rule_hash
                || r.rule_version != c.rule_version
                || r.target != self.configuration.target
                || r.track != self.configuration.track
                || r.population != self.configuration.population
                || r.counts != self.counts
                || r.dependencies != self.dependencies
                || r.capabilities != self.capabilities
                || r.batches != self.expected_batches
                || r.content_hash != r.fingerprint(rules)?
                || r.model_fitted
                || r.research_eligible
            {
                return Err(conflict("research_view_result").into());
            }
        }
        Ok(())
    }
}

pub trait ResearchQueryRepository {
    fn research_view(
        &self,
        request: &ResearchViewRequest,
    ) -> impl Future<Output = Result<ResearchView>> + Send;
    fn research_fixed_view(
        &self,
        context: &ResearchReadContext,
    ) -> impl Future<Output = Result<ResearchView>> + Send;
}
