//! Saved data claims are checked against the complete actual preparation, never granted authority.
use super::{
    comparison_samples::size,
    comparison_summary_preparation::budget,
    error::Result,
    validation_evaluation_pages::VALIDATION_PAGE_VERSION,
    validation_input_preparation::{PAGE_VERSION, SCAN_VERSION},
    validation_preparation_document::{
        decode::decode_single_tree, hash, keys, number, string, tree_space,
    },
    validation_registered_sources::RegistrationSourceCheck,
};
use crate::domain::{state_inputs::conflict, validation_rules::ValidationRules};
use serde::Serialize;
use uuid::Uuid;

/// Physical row claims. A repository must separately establish their actual origin and clock.
pub struct ValidationStoredInputBody<'a> {
    pub protocol_id: Uuid,
    pub source_index: usize,
    pub content_hash: &'a str,
    pub canonical_bytes: usize,
    pub content: &'a String,
}

pub struct ValidationStoredInputPage<'a> {
    pub body: ValidationStoredInputBody<'a>,
    pub comparison_job_id: Uuid,
    pub ordinal: usize,
    pub first_sample: usize,
    pub sample_count: usize,
}

impl ValidationStoredInputBody<'_> {
    pub(crate) fn check_source(&self, protocol: Uuid, source: usize) -> Result<()> {
        if self.protocol_id != protocol || self.source_index != source {
            return Err(conflict("validation_saved_input_source").into());
        }
        Ok(())
    }
}

#[derive(Clone, Copy)]
pub(crate) enum InputDocumentKind {
    Page,
    Scan,
}

/// `reserved` excludes both the actual prepared value and the borrowed saved text.
/// The page root binds every full row/publication value; recompute it before the outer root.
/// Only sorted decoded JSON values enter the streaming canonical hasher.
pub(crate) fn verify(
    saved: &ValidationStoredInputBody<'_>,
    actual: &impl Serialize,
    actual_hash: &str,
    actual_retained: usize,
    reserved: usize,
    kind: InputDocumentKind,
    check: RegistrationSourceCheck<'_>,
) -> Result<()> {
    check()?;
    let maximum = ValidationRules::baseline().maximum_frozen_bytes;
    let canonical = size(actual, maximum)?;
    let base = budget(maximum, &[reserved, actual_retained, 32768])?;
    if saved.content_hash != actual_hash || saved.canonical_bytes != canonical {
        return Err(conflict("validation_saved_input_identity").into());
    }
    let content = decode_single_tree(saved.content, base, check)?;
    budget(
        maximum,
        &[base, saved.content.capacity(), tree_space(&content, check)?],
    )?;
    if size(&content, maximum)? != canonical || string(&content["content_hash"])? != actual_hash {
        return Err(conflict("validation_saved_input_body").into());
    }
    let root = document_root(&content, kind, check)?;
    if root != actual_hash {
        return Err(conflict("validation_saved_input_body").into());
    }
    check()?;
    Ok(())
}

/// Recompute the complete inner and outer roots; callers must bind the result to actual input.
pub(crate) fn document_root(
    content: &serde_json::Value,
    kind: InputDocumentKind,
    check: RegistrationSourceCheck<'_>,
) -> Result<String> {
    let root = match kind {
        InputDocumentKind::Page => {
            keys(
                content,
                &[
                    "version",
                    "identity",
                    "first_sample",
                    "evaluation",
                    "content_hash",
                ],
            )?;
            let e = &content["evaluation"];
            keys(
                e,
                &[
                    "version",
                    "source_hash",
                    "ordinal",
                    "input_page_hash",
                    "prediction_hash",
                    "prediction_publication",
                    "rows",
                    "content_hash",
                ],
            )?;
            if content["version"] != PAGE_VERSION || e["version"] != VALIDATION_PAGE_VERSION {
                return Err(conflict("validation_saved_input_version").into());
            }
            // Full rows include all nested fields, unknowns, policies and all model components.
            let evaluation = hash(
                &(
                    VALIDATION_PAGE_VERSION,
                    string(&e["source_hash"])?,
                    number(&e["ordinal"])?,
                    string(&e["input_page_hash"])?,
                    string(&e["prediction_hash"])?,
                    &e["prediction_publication"],
                    &e["rows"],
                ),
                check,
            )?;
            if string(&e["content_hash"])? != evaluation {
                return Err(conflict("validation_saved_input_evaluation_root").into());
            }
            hash(
                &(
                    PAGE_VERSION,
                    &content["identity"],
                    number(&content["first_sample"])?,
                    evaluation,
                ),
                check,
            )?
        }
        InputDocumentKind::Scan => {
            keys(content, &["version", "identity", "scan", "content_hash"])?;
            if content["version"] != SCAN_VERSION {
                return Err(conflict("validation_saved_input_version").into());
            }
            hash(
                &(SCAN_VERSION, &content["identity"], &content["scan"]),
                check,
            )?
        }
    };
    check()?;
    Ok(root)
}

#[cfg(test)]
#[path = "validation_input_document_tests.rs"]
mod tests;
