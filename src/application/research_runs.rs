//! Immutable experimental registration. Batch execution is a separate fenced port.
use super::{error::Result, research_samples::PreparedResearchSamples};
use crate::domain::{m1_job::M1Job, research_request::ResearchRunRequest};
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use uuid::Uuid;

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ResearchRegistration {
    pub job_id: Uuid,
    /// Actual database registration clock, never backdated to a historical trigger.
    pub registered_at: DateTime<Utc>,
    pub business_hash: String,
    pub request: ResearchRunRequest,
    pub prepared: PreparedResearchSamples,
}

pub trait ResearchRepository {
    fn create_research_job(
        &self,
        request: &ResearchRunRequest,
    ) -> impl Future<Output = Result<M1Job>> + Send;
    /// Fully validates frozen configuration, preparation and relational source inventory.
    fn research_registration(
        &self,
        id: Uuid,
    ) -> impl Future<Output = Result<ResearchRegistration>> + Send;
}
