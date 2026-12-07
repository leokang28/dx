//! Actual parent job identities and complete physical receipt directories for saving history.
use super::error::Result;
use crate::domain::{
    episode_contract::digest, state_inputs::conflict, validation_rules::ValidationRules,
};
use chrono::{DateTime, Utc};
use serde::Serialize;
use uuid::Uuid;

#[derive(Debug, Serialize)]
pub struct ValidationHistoryCatalogReceipt {
    pub(crate) ordinal: usize,
    pub(crate) generation: i64,
    pub(crate) committed_at: DateTime<Utc>,
}
impl ValidationHistoryCatalogReceipt {
    pub fn ordinal(&self) -> usize {
        self.ordinal
    }
    pub fn generation(&self) -> i64 {
        self.generation
    }
    pub fn committed_at(&self) -> DateTime<Utc> {
        self.committed_at
    }
}

/// Constructed inside the original history snapshot, including sources with zero receipts.
/// This is a physical directory, not a declaration of first-use or a complete result seal.
/// ```compile_fail
/// let _: dx::application::validation_history_catalog::ValidationHistoryCatalogSource = serde_json::from_str("{}").unwrap();
/// ```
/// ```compile_fail
/// fn omit(s: &mut dx::application::validation_history_catalog::ValidationHistoryCatalogSource) { s.publications().clear(); }
/// ```
#[derive(Debug, Serialize)]
pub struct ValidationHistoryCatalogSource {
    pub(crate) source_index: usize,
    pub(crate) job_id: Uuid,
    pub(crate) job_kind: String,
    pub(crate) request_hash: String,
    pub(crate) build_fingerprint: String,
    pub(crate) registered_at: DateTime<Utc>,
    pub(crate) publications: Vec<ValidationHistoryCatalogReceipt>,
}
impl ValidationHistoryCatalogSource {
    pub fn source_index(&self) -> usize {
        self.source_index
    }
    pub fn job_id(&self) -> Uuid {
        self.job_id
    }
    pub fn job_kind(&self) -> &str {
        &self.job_kind
    }
    pub fn request_hash(&self) -> &str {
        &self.request_hash
    }
    pub fn build_fingerprint(&self) -> &str {
        &self.build_fingerprint
    }
    pub fn registered_at(&self) -> DateTime<Utc> {
        self.registered_at
    }
    pub fn publications(&self) -> &[ValidationHistoryCatalogReceipt] {
        &self.publications
    }

    pub(crate) fn check_header(
        &self,
        checkpoint: i32,
        total_units: i32,
        at: DateTime<Utc>,
    ) -> Result<usize> {
        let rules = ValidationRules::baseline();
        if self.source_index >= rules.maximum_total_samples
            || self.job_id.is_nil()
            || !matches!(
                self.job_kind.as_str(),
                "research_experiment" | "research_comparison" | "research_validation"
            )
            || !digest(&self.request_hash)
            || !digest(&self.build_fingerprint)
            || self.registered_at > at
            || checkpoint < 0
            || total_units < 1
            || checkpoint > total_units
            || total_units as usize > rules.maximum_work_units
            || !self.publications.is_empty()
        {
            return Err(conflict("validation_history_catalog_header").into());
        }
        Ok(checkpoint as usize)
    }

    /// Caller admits the incoming receipt and vector growth in the shared workspace first.
    pub(crate) fn append(
        &mut self,
        receipt: ValidationHistoryCatalogReceipt,
        checkpoint: usize,
        at: DateTime<Utc>,
    ) -> Result<()> {
        let previous = self
            .publications
            .last()
            .map_or(self.registered_at, |r| r.committed_at);
        if checkpoint > ValidationRules::baseline().maximum_work_units
            || self.publications.len() >= checkpoint
            || receipt.ordinal != self.publications.len()
            || receipt.generation < 1
            || receipt.committed_at < previous
            || receipt.committed_at > at
        {
            return Err(conflict("validation_history_catalog_receipt").into());
        }
        self.publications.push(receipt);
        Ok(())
    }
    pub(crate) fn finish(&self, checkpoint: usize) -> Result<()> {
        if self.publications.len() != checkpoint {
            return Err(conflict("validation_history_catalog_incomplete").into());
        }
        Ok(())
    }
}

#[cfg(test)]
#[path = "validation_history_catalog_tests.rs"]
mod tests;
