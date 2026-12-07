//! Read projections shared by HTTP and operational clients; ownership tokens stay private.
use super::error::Result;
use crate::domain::{policy::ReadContext, quality::QualityState};
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use uuid::Uuid;
#[derive(Serialize, Deserialize)]
pub struct RunQualitySummary {
    pub ticks: u32,
    pub quality: BTreeMap<QualityState, u32>,
    pub observation_count: u64,
    pub research_blocked_ticks: u32,
}
#[derive(Serialize)]
pub struct AttemptView {
    pub attempt: u32,
    pub started_at: DateTime<Utc>,
    pub ended_at: Option<DateTime<Utc>>,
    pub outcome: String,
    pub error_code: Option<String>,
}
#[derive(Serialize)]
pub struct JobStatus {
    pub run_id: Uuid,
    pub state: String,
    pub checkpoint: u32,
    pub tick_count: u32,
    pub attempt_count: u32,
    pub created_at: DateTime<Utc>,
    pub deadline_at: DateTime<Utc>,
    pub last_error: Option<String>,
    pub empty_result: Option<bool>,
    pub quality_summary: Option<RunQualitySummary>,
    pub context: ReadContext,
    pub range_start: DateTime<Utc>,
    pub range_end: DateTime<Utc>,
    pub build_fingerprint: String,
    pub attempts: Vec<AttemptView>,
}
pub trait QueryRepository: Send + Sync {
    fn job_status(&self, id: Uuid) -> impl Future<Output = Result<JobStatus>> + Send;
    fn quality(&self, query: QualityQuery) -> impl Future<Output = Result<QualityView>> + Send;
    fn snapshots(
        &self,
        id: Uuid,
        query: SnapshotsQuery,
    ) -> impl Future<Output = Result<SnapshotPage>> + Send;
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct QualityQuery {
    pub run_id: Uuid,
    pub as_of: DateTime<Utc>,
    pub data_version: Uuid,
}
#[derive(Serialize)]
pub struct QualityView {
    pub run_id: Uuid,
    pub content_hash: String,
    pub context: ReadContext,
    pub report: crate::domain::quality::QualityReport,
}

#[derive(Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SnapshotsQuery {
    pub as_of: DateTime<Utc>,
    pub data_version: Option<Uuid>,
    #[serde(default = "default_limit")]
    pub limit: u16,
    pub cursor: Option<String>,
}
fn default_limit() -> u16 {
    20
}
#[derive(Serialize, Deserialize)]
pub struct SnapshotView {
    pub as_of: DateTime<Utc>,
    pub content_hash: String,
    pub input: crate::domain::snapshot::SnapshotContent,
}
#[derive(Serialize, Deserialize)]
pub struct SnapshotPage {
    pub run_id: Uuid,
    pub as_of: DateTime<Utc>,
    pub data_version: Uuid,
    pub visible_through: Option<DateTime<Utc>>,
    pub items: Vec<SnapshotView>,
    pub next_cursor: Option<String>,
}
#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct SnapshotCursor {
    pub run_id: Uuid,
    pub as_of: DateTime<Utc>,
    pub data_version: Uuid,
    pub visible_through: DateTime<Utc>,
    pub after: DateTime<Utc>,
}
impl SnapshotCursor {
    pub fn decode(text: &str) -> Result<Self> {
        let invalid = || {
            crate::domain::error::DomainError::invalid("cursor", "invalid bounded snapshot cursor")
        };
        if text.len() > 2048 {
            return Err(invalid().into());
        }
        serde_json::from_slice(&hex::decode(text).map_err(|_| invalid())?)
            .map_err(|_| invalid().into())
    }
    pub fn encode(&self) -> String {
        hex::encode(serde_json::to_vec(self).expect("cursor serializable"))
    }
}
