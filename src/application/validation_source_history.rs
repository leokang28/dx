//! Research, comparison and recorded reservation evidence from one physical snapshot.
//! Complete current-use classification and historical-gap assessment still follow.
use super::{
    error::Result, validation_comparison_model_history::ValidationComparisonModelHistory,
    validation_registered_sources::RegistrationSourceCheck,
    validation_registration_scope::ValidationRegistrationScopes,
    validation_research_input_history::ValidationResearchInputHistory,
};
use serde::Serialize;

pub struct ValidationSourceHistoryQuery<'a> {
    pub scopes: &'a ValidationRegistrationScopes,
    /// Other live values, excluding the borrowed scopes.
    pub reserved_bytes: usize,
    pub previous_source_bytes: usize,
    pub previous_visits: usize,
    pub timeout_seconds: u32,
}
pub trait ValidationSourceHistoryRepository {
    fn validation_source_history(
        &self,
        query: ValidationSourceHistoryQuery<'_>,
        check: RegistrationSourceCheck<'_>,
    ) -> impl Future<Output = Result<ValidationSourceHistory>> + Send;
}

/// Actual source evidence, including every original state and publication. The adapter
/// creates every section within the same transaction and anchor; callers cannot assemble
/// independent reads into this value. This is not the complete use/reservation history.
/// ```compile_fail
/// let _: dx::application::validation_source_history::ValidationSourceHistory = serde_json::from_str("{}").unwrap();
/// ```
/// ```compile_fail
/// fn alter(h: &mut dx::application::validation_source_history::ValidationSourceHistory) { h.comparisons().sources().clear(); }
/// ```
#[derive(Debug, Serialize)]
pub struct ValidationSourceHistory {
    pub(crate) version: &'static str,
    pub(crate) prior_scans: Vec<super::validation_first_record::ValidationPriorScan>,
    pub(crate) reservations: Box<super::validation_reservation_scopes::ValidationReservationScopes>,
    pub(crate) research: Box<ValidationResearchInputHistory>,
    pub(crate) comparisons: Box<ValidationComparisonModelHistory>,
    pub(crate) catalog: Vec<super::validation_history_catalog::ValidationHistoryCatalogSource>,
    pub(crate) content_hash: String,
    #[serde(skip)]
    pub(crate) retained: usize,
    #[serde(skip)]
    pub(crate) source_bytes: usize,
    #[serde(skip)]
    pub(crate) visits: usize,
}
impl ValidationSourceHistory {
    pub fn prior_scans(&self) -> &[super::validation_first_record::ValidationPriorScan] {
        &self.prior_scans
    }
    pub fn catalog(&self) -> &[super::validation_history_catalog::ValidationHistoryCatalogSource] {
        &self.catalog
    }
    pub fn reservations(
        &self,
    ) -> &super::validation_reservation_scopes::ValidationReservationScopes {
        &self.reservations
    }
    pub fn research(&self) -> &ValidationResearchInputHistory {
        &self.research
    }
    pub fn comparisons(&self) -> &ValidationComparisonModelHistory {
        &self.comparisons
    }
    pub fn content_hash(&self) -> &str {
        &self.content_hash
    }
    pub fn retained_bytes(&self) -> usize {
        self.retained
    }
    pub fn source_bytes_used(&self) -> usize {
        self.source_bytes
    }
    pub fn reference_visits(&self) -> usize {
        self.visits
    }
}
