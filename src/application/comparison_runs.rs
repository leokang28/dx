//! Persisted comparison input, independent of later fenced model execution.
use super::{
    comparison_frozen_inputs::{ComparisonFrozenHeader, ComparisonFrozenPage},
    comparison_request::ComparisonRequest,
    error::Result,
    research_pages::ResearchSamplePage,
};
use crate::domain::m1_job::M1Job;
use chrono::{DateTime, Utc};
use serde::Serialize;
use uuid::Uuid;

/// Only a repository's physically bound restoration can produce this value.
/// ```compile_fail
/// let _: dx::application::comparison_runs::ComparisonRegistration =
///     serde_json::from_str("{}").unwrap();
/// ```
#[derive(Debug, Serialize)]
pub struct ComparisonRegistration {
    pub(crate) job_id: Uuid,
    pub(crate) registered_at: DateTime<Utc>,
    pub(crate) request: ComparisonRequest,
    pub(crate) header: ComparisonFrozenHeader,
}
impl ComparisonRegistration {
    pub fn job_id(&self) -> Uuid {
        self.job_id
    }
    pub fn registered_at(&self) -> DateTime<Utc> {
        self.registered_at
    }
    pub fn request(&self) -> &ComparisonRequest {
        &self.request
    }
    pub fn header(&self) -> &ComparisonFrozenHeader {
        &self.header
    }
}

#[derive(Debug, Serialize)]
pub struct ComparisonInputPage {
    pub(crate) frozen: ComparisonFrozenPage,
    pub(crate) original: ResearchSamplePage,
}
impl ComparisonInputPage {
    pub fn frozen(&self) -> &ComparisonFrozenPage {
        &self.frozen
    }
    pub fn original(&self) -> &ResearchSamplePage {
        &self.original
    }
}

pub trait ComparisonRepository {
    fn create_comparison_job(
        &self,
        request: &ComparisonRequest,
    ) -> impl Future<Output = Result<M1Job>> + Send;
    /// Validates physical origin, complete page inventory and immutable header; page bodies are read separately.
    fn comparison_registration(
        &self,
        id: Uuid,
    ) -> impl Future<Output = Result<ComparisonRegistration>> + Send;
    fn comparison_input_page(
        &self,
        registration: &ComparisonRegistration,
        ordinal: usize,
    ) -> impl Future<Output = Result<ComparisonInputPage>> + Send;
    /// Reserve still-live caller state before reading or decoding either page body.
    fn comparison_input_page_reserved(
        &self,
        registration: &ComparisonRegistration,
        ordinal: usize,
        reserved_bytes: usize,
    ) -> impl Future<Output = Result<ComparisonInputPage>> + Send;
}
