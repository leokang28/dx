use super::error::Result;
use crate::domain::{policy::Policies, record::Provenance};
use serde::{Deserialize, Serialize};
use std::collections::BTreeSet;
use uuid::Uuid;

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SealRequest {
    pub policies: Policies,
    pub provenance: Provenance,
    /// Optional assertion, never permission to omit captured control versions.
    pub expected_members: Option<BTreeSet<Uuid>>,
}
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Dataset {
    pub id: Uuid,
    pub content_hash: String,
    pub member_count: u32,
    pub policies: Policies,
    pub capture_scope: serde_json::Value,
}
pub trait DatasetRepository: Send + Sync {
    fn seal(&self, request: SealRequest) -> impl Future<Output = Result<Dataset>> + Send;
    fn dataset(&self, id: Uuid) -> impl Future<Output = Result<Dataset>> + Send;
}
