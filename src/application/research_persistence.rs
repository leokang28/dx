//! Fenced experimental batches and an immutable preparation result, without model claims.
use super::{
    error::Result,
    research_runs::ResearchRegistration,
    research_samples::{ResearchSampleBatch, ResearchSampleCounts},
};
use crate::domain::{
    m1_job::{M1Job, M1Lease},
    policy::content_hash,
    research_capabilities::ResearchCapabilities,
    research_dependencies::ResearchDependencyCounts,
    research_partitions::ResearchStage,
    research_request::{ResearchPopulation, ResearchTarget, ResearchTrack},
    state_inputs::{bounded_encoding, conflict},
};
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use uuid::Uuid;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ResearchPreparationStatus {
    Prepared,
    InsufficientData,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ResearchResult {
    pub job_id: Uuid,
    pub registered_at: DateTime<Utc>,
    pub registration_kind: String,
    pub business_hash: String,
    pub preparation_hash: String,
    pub source_index_hash: String,
    pub build_fingerprint: String,
    pub rule_version: String,
    pub rule_hash: String,
    pub track: ResearchTrack,
    pub population: ResearchPopulation,
    pub target: ResearchTarget,
    pub batches: usize,
    pub counts: ResearchSampleCounts,
    pub dependencies: ResearchDependencyCounts,
    pub capabilities: ResearchCapabilities,
    pub status: ResearchPreparationStatus,
    pub empty_eligible_stages: Vec<ResearchStage>,
    pub model_fitted: bool,
    pub research_eligible: bool,
    pub content_hash: String,
}

impl ResearchResult {
    /// The caller has verified the complete immutable registration, not only its root string.
    pub fn from_registration(registration: &ResearchRegistration) -> Result<Self> {
        let prepared = &registration.prepared;
        let request = &registration.request;
        let mut empty = Vec::new();
        for stage in ResearchStage::ALL {
            if prepared
                .preparation
                .counts
                .stages
                .get(&stage)
                .ok_or_else(|| conflict("research_result_stages"))?
                .partition_eligible
                == 0
            {
                empty.push(stage);
            }
        }
        let mut result = Self {
            job_id: registration.job_id,
            registered_at: registration.registered_at,
            registration_kind: "historical_simulation".into(),
            business_hash: registration.business_hash.clone(),
            preparation_hash: prepared.content_hash.clone(),
            source_index_hash: prepared.source.content_hash.clone(),
            build_fingerprint: prepared.build_fingerprint.clone(),
            rule_version: request.rules.version.clone(),
            rule_hash: request.rules.content_hash()?,
            track: request.track,
            population: request.population,
            target: request.target.clone(),
            batches: prepared.preparation.batches.len(),
            counts: prepared.preparation.counts.clone(),
            dependencies: prepared.preparation.dependencies.counts.clone(),
            capabilities: prepared.source.capabilities.matrix.clone(),
            status: if empty.is_empty() {
                ResearchPreparationStatus::Prepared
            } else {
                ResearchPreparationStatus::InsufficientData
            },
            empty_eligible_stages: empty,
            model_fitted: false,
            research_eligible: false,
            content_hash: "0".repeat(64),
        };
        result.content_hash = result.fingerprint(&request.rules)?;
        Ok(result)
    }

    pub fn fingerprint(
        &self,
        rules: &crate::domain::research_rules::ResearchRules,
    ) -> Result<String> {
        rules.validate()?;
        bounded_encoding(self, rules.maximum_batch_bytes)?;
        let mut body =
            serde_json::to_value(self).map_err(|_| conflict("research_result_encoding"))?;
        body.as_object_mut()
            .ok_or_else(|| conflict("research_result_encoding"))?
            .remove("content_hash");
        Ok(content_hash(&("research-result-v1", body))?)
    }
}

pub trait ResearchPersistenceRepository {
    fn commit_research_batch(
        &self,
        lease: &M1Lease,
        batch: &ResearchSampleBatch,
    ) -> impl Future<Output = Result<M1Job>> + Send;
    fn research_batch(
        &self,
        id: Uuid,
        ordinal: usize,
    ) -> impl Future<Output = Result<ResearchSampleBatch>> + Send;
    fn seal_research(&self, lease: &M1Lease) -> impl Future<Output = Result<M1Job>> + Send;
    fn research_result(&self, id: Uuid) -> impl Future<Output = Result<ResearchResult>> + Send;
}
