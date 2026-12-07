//! Delay interpretation of complete immutable original detection pages.
use super::{
    comparison_detection::{ComparisonDetectionLedger, ComparisonDetectionPage},
    comparison_samples::size,
    error::Result,
};
use crate::domain::{
    comparison_delay::{ComparisonDelayBuilder, ComparisonDelayInput, ComparisonDelaySummary},
    comparison_rules::ComparisonRules,
    policy::content_hash,
    state_inputs::conflict,
};
use serde::Serialize;

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct ComparisonDelayLedger {
    version: String,
    original_detection_hash: String,
    summary: ComparisonDelaySummary,
    content_hash: String,
}
impl ComparisonDelayLedger {
    pub fn summary(&self) -> &ComparisonDelaySummary {
        &self.summary
    }
    pub fn original_detection_hash(&self) -> &str {
        &self.original_detection_hash
    }
    pub fn content_hash(&self) -> &str {
        &self.content_hash
    }
}
pub struct ComparisonDelayLedgerBuilder<'a> {
    original: &'a ComparisonDetectionLedger,
    next: usize,
    inner: ComparisonDelayBuilder<'a>,
}
impl<'a> ComparisonDelayLedgerBuilder<'a> {
    pub fn new(original: &'a ComparisonDetectionLedger) -> Self {
        Self {
            original,
            next: 0,
            inner: ComparisonDelayBuilder::new(original.detection()),
        }
    }
    pub fn accept(&mut self, page: &ComparisonDetectionPage) -> Result<()> {
        page.validate_for_delay(self.original, self.next)?;
        let inputs: Vec<_> = page
            .samples()
            .iter()
            .map(|row| ComparisonDelayInput {
                episode_id: &row.episode_id,
                snapshot_id: &row.snapshot_id,
                rows: &row.triggers,
            })
            .collect();
        self.inner.accept(&inputs)?;
        self.next += 1;
        Ok(())
    }
    pub fn finish(self) -> Result<ComparisonDelayLedger> {
        if self.next != self.original.page_hashes().len() {
            return Err(conflict("comparison_delay_complete_pages").into());
        }
        let mut ledger = ComparisonDelayLedger {
            version: "comparison-original-delay-v1".into(),
            original_detection_hash: self.original.content_hash().into(),
            summary: self.inner.finish()?,
            content_hash: String::new(),
        };
        let maximum = ComparisonRules::baseline().maximum_frozen_bytes;
        size(&ledger, maximum)?;
        ledger.content_hash = content_hash(&("comparison-original-delay-v1", &ledger))?;
        size(&ledger, maximum)?;
        Ok(ledger)
    }
}
