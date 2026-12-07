//! Original publication references and historical budget merge shared by actual source preparations.
use super::{
    comparison_queries::ComparisonReadContext, error::Result,
    validation_input_preparation::Identity, validation_input_reads::ValidationInputUsage,
    validation_statistics_registration::ValidationStatisticsUsage,
};
use crate::domain::state_inputs::conflict;
use chrono::{DateTime, Utc};
use serde::Serialize;

#[derive(Clone, Debug, Serialize)]
pub struct ValidationPublishedPageReference {
    pub(crate) page_ordinal: usize,
    pub(crate) unit_ordinal: usize,
    pub(crate) unit_hash: String,
    pub(crate) content_hash: String,
    pub(crate) generation: i64,
    pub(crate) recorded_at: DateTime<Utc>,
}
#[derive(Debug, Serialize)]
pub struct ValidationPublishedInputReference {
    pub(super) identity: Identity,
    pub(super) comparison: ComparisonReadContext,
    pub(super) source_recorded_at: DateTime<Utc>,
    pub(super) pages: Vec<ValidationPublishedPageReference>,
    pub(super) scan_hash: String,
    pub(super) scan_generation: i64,
    pub(super) scan_recorded_at: DateTime<Utc>,
}
impl ValidationPublishedInputReference {
    pub fn pages(&self) -> &[ValidationPublishedPageReference] {
        &self.pages
    }
    pub fn scan_hash(&self) -> &str {
        &self.scan_hash
    }
}
pub(super) fn preparation_usage_floor(
    previous: ValidationStatisticsUsage,
    durable: ValidationStatisticsUsage,
    current: ValidationInputUsage,
) -> Result<ValidationInputUsage> {
    let floor = previous.merge(durable)?;
    if current.source_bytes < previous.source_bytes
        || current.reference_visits < previous.reference_visits
    {
        return Err(conflict("validation_calibration_read_budget_reset").into());
    }
    Ok(ValidationInputUsage {
        // Current already includes reads since opening. Raising the historical prefix must
        // preserve those independent costs rather than absorb them into the old floor.
        source_bytes: floor.source_bytes.saturating_sub(previous.source_bytes),
        reference_visits: floor
            .reference_visits
            .saturating_sub(previous.reference_visits),
    })
}
