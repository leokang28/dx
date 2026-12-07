//! Bind every full stored page to the actual prepared scan, without retaining all pages.
use super::super::{
    comparison_samples::size,
    comparison_summary_preparation::budget,
    error::Result,
    validation_evaluation_pages::{extend_evaluation_chain, initial_evaluation_chain},
    validation_input_document::{InputDocumentKind, ValidationStoredInputPage, document_root},
    validation_input_publication::{PreparedValidationInputWrite, ValidationInputWriteKind},
    validation_preparation_document::{decode::decode_single_tree, number, string, tree_space},
    validation_registered_sources::RegistrationSourceCheck,
};
use crate::domain::{state_inputs::conflict, validation_rules::ValidationRules};
use serde_json::Value;
use uuid::Uuid;

pub(crate) struct ScanPages {
    protocol: Uuid,
    source: usize,
    comparison: Uuid,
    identity: Value,
    source_hash: String,
    expected: String,
    chain: String,
    pages: usize,
    rows: usize,
    next: usize,
    retained: usize,
}

#[cfg(test)]
#[path = "validation_input_scan_write_tests.rs"]
mod tests;
impl ScanPages {
    pub(crate) fn new(
        p: &PreparedValidationInputWrite,
        reserved: usize,
        check: RegistrationSourceCheck<'_>,
    ) -> Result<Self> {
        check()?;
        let ValidationInputWriteKind::CompleteScan {
            pages,
            registered_samples,
        } = p.kind()
        else {
            return Err(conflict("validation_input_scan_kind").into());
        };
        let maximum = ValidationRules::baseline().maximum_frozen_bytes;
        let source = decode_single_tree(p.source_text(), reserved, check)?;
        let source_space = tree_space(&source, check)?;
        let body = decode_single_tree(
            p.body_text(),
            budget(maximum, &[reserved, source_space])?,
            check,
        )?;
        let source_hash = string(&source["identity"]["source_hash"])?;
        let expected = string(&body["scan"]["page_chain_hash"])?;
        let retained = budget(maximum, &[size(&source["identity"], maximum)? * 6, 65536])?;
        budget(
            maximum,
            &[reserved, source_space, tree_space(&body, check)?, retained],
        )?;
        let identity = source["identity"].clone();
        let result = Self {
            protocol: p.protocol_id(),
            source: p.source_index(),
            comparison: serde_json::from_value(source["comparison_job_id"].clone())
                .map_err(|_| conflict("validation_input_scan_comparison"))?,
            identity,
            source_hash: source_hash.into(),
            expected: expected.into(),
            chain: initial_evaluation_chain(source_hash)?,
            pages: *pages,
            rows: *registered_samples,
            next: 0,
            retained,
        };
        check()?;
        Ok(result)
    }
    pub(crate) fn retained_bytes(&self) -> usize {
        self.retained
    }
    pub(crate) fn accept(
        &mut self,
        page: &ValidationStoredInputPage<'_>,
        reserved: usize,
        check: RegistrationSourceCheck<'_>,
    ) -> Result<usize> {
        check()?;
        page.body.check_source(self.protocol, self.source)?;
        if self.next >= self.pages
            || page.ordinal != self.next
            || page.comparison_job_id != self.comparison
            || page.first_sample != self.next * 128
            || page.sample_count != (self.rows - self.next * 128).min(128)
        {
            return Err(conflict("validation_input_scan_page_coordinates").into());
        }
        let max = ValidationRules::baseline().maximum_frozen_bytes;
        let base = budget(max, &[reserved, self.retained])?;
        let body = decode_single_tree(page.body.content, base, check)?;
        let peak = budget(
            max,
            &[
                base,
                page.body.content.capacity(),
                page.body.content.len() * 4,
                tree_space(&body, check)?,
                65536,
            ],
        )?;
        if body["identity"] != self.identity
            || number(&body["first_sample"])? != page.first_sample
            || number(&body["evaluation"]["ordinal"])? != self.next
            || body["evaluation"]["source_hash"] != self.source_hash
            || body["evaluation"]["rows"]
                .as_array()
                .is_none_or(|v| v.len() != page.sample_count)
            || size(&body, max)? != page.body.canonical_bytes
            || string(&body["content_hash"])? != page.body.content_hash
            || document_root(&body, InputDocumentKind::Page, check)? != page.body.content_hash
        {
            return Err(conflict("validation_input_scan_page_body").into());
        }
        let chain =
            extend_evaluation_chain(&self.chain, string(&body["evaluation"]["content_hash"])?)?;
        check()?;
        self.chain = chain;
        self.next += 1;
        Ok(peak)
    }
    pub(crate) fn finish(self, check: RegistrationSourceCheck<'_>) -> Result<()> {
        check()?;
        if self.next != self.pages || self.chain != self.expected {
            return Err(conflict("validation_input_scan_original_chain").into());
        }
        check()
    }
}
