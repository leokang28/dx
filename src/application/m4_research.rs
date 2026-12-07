//! M4 Lightweight Out-of-Sample Research Repository Port.
use super::error::Result;
use crate::domain::{
    m4_validation::{
        ExperimentRunRequest, ExperimentStatus, ReleaseGateStatus, ResearchExperimentArtifact,
    },
    time::Mode,
};
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use uuid::Uuid;

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct ExperimentListItem {
    pub id: Uuid,
    pub intent_key: String,
    pub name: String,
    pub mode: Mode,
    pub rule_version: String,
    pub status: ExperimentStatus,
    pub release_gate_status: ReleaseGateStatus,
    pub summary: serde_json::Value,
    pub content_hash: Option<String>,
    pub sealed: bool,
    pub created_at: DateTime<Utc>,
    pub finished_at: Option<DateTime<Utc>>,
}

pub trait M4Repository {
    fn run_research_experiment(
        &self,
        req: &ExperimentRunRequest,
    ) -> impl Future<Output = Result<ResearchExperimentArtifact>> + Send;

    fn list_research_experiments(
        &self,
        limit: usize,
    ) -> impl Future<Output = Result<Vec<ExperimentListItem>>> + Send;

    fn get_research_experiment(
        &self,
        id: Uuid,
    ) -> impl Future<Output = Result<ResearchExperimentArtifact>> + Send;

    fn holdout_exposure_count(
        &self,
        target_key: &str,
        observation_keys: &[String],
    ) -> impl Future<Output = Result<usize>> + Send;
}
