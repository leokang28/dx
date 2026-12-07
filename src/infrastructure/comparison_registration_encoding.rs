//! Encode before write locks; charge temporarily coexisting typed and serialized bodies.
use crate::{
    application::{
        comparison_frozen_inputs::PreparedComparison, comparison_request::ComparisonRequest,
        comparison_samples::size, error::Result, history_inputs::capacity,
    },
    domain::state_inputs::conflict,
};
use serde::Serialize;

#[derive(Serialize)]
pub(super) struct EncodedPage {
    pub ordinal: usize,
    pub samples: usize,
    pub original_hash: String,
    pub hash: String,
    pub body: String,
}
#[derive(Serialize)]
pub(super) struct EncodedComparison {
    pub payload: String,
    pub header: String,
    pub header_hash: String,
    pub samples: usize,
    pub units: usize,
    pub pages: Vec<EncodedPage>,
    pub frozen_bytes: usize,
}
fn encode(value: &impl Serialize, held: usize, maximum: usize) -> Result<String> {
    let bytes = size(value, maximum)?;
    if held.checked_add(bytes + 3).is_none_or(|n| n > maximum) {
        return Err(capacity("comparison_registration_encoding").into());
    }
    serde_json::to_string(value).map_err(|_| conflict("comparison_encoding").into())
}
impl EncodedComparison {
    pub fn new(
        request: &ComparisonRequest,
        prepared: PreparedComparison,
        check: &dyn Fn() -> Result<()>,
    ) -> Result<Self> {
        let maximum = request.rules.maximum_frozen_bytes;
        let (header, pages) = prepared.into_parts();
        let mut pages = pages.into_iter();
        let mut result = Self {
            payload: String::new(),
            header: String::new(),
            header_hash: header.content_hash().into(),
            samples: header.plan().registered_samples(),
            units: header.plan().units().len(),
            pages: vec![],
            frozen_bytes: 0,
        };
        check()?;
        result.payload = encode(
            request,
            size(&(request, &header, pages.as_slice(), &result), maximum)?,
            maximum,
        )?;
        result.header = encode(
            &header,
            size(&(request, &header, pages.as_slice(), &result), maximum)?,
            maximum,
        )?;
        result.frozen_bytes = result.header.len();
        drop(header);
        while let Some(page) = pages.next() {
            check()?;
            let mut stored = EncodedPage {
                ordinal: page.ordinal,
                samples: page.features.len(),
                original_hash: page.original_page_hash.clone(),
                hash: page.content_hash.clone(),
                body: String::new(),
            };
            stored.body = encode(
                &page,
                size(
                    &(request, &result, pages.as_slice(), &page, &stored),
                    maximum,
                )?,
                maximum,
            )?;
            result.frozen_bytes += stored.body.len();
            drop(page);
            result.pages.push(stored);
        }
        // SQLx owns encoded bind buffers until a statement completes. Bound chunks
        // of eight pages keep those buffers in the same preparation allowance.
        let held = size(&(request, &result), maximum)?;
        let mut largest = result.header.len() + result.payload.len() + 4096;
        for chunk in result.pages.chunks(8) {
            largest = largest.max(chunk.iter().map(|p| p.body.len() + 512).sum());
        }
        if held.checked_add(largest).is_none_or(|n| n > maximum) {
            return Err(capacity("comparison_registration_bind_workspace").into());
        }
        check()?;
        Ok(result)
    }
}
