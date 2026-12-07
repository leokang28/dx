//! Restore immutable preparation facts. Neither saved facts nor a complete scan grant ownership.
use super::{
    comparison_queries::ComparisonReadContext,
    comparison_samples::size,
    comparison_summary_preparation::budget,
    error::Result,
    validation_dependencies::ValidationDependencySource,
    validation_evaluation_source::ValidationEvaluationSource,
    validation_input_document::{ValidationStoredInputBody, ValidationStoredInputPage},
    validation_input_preparation::{
        Identity, PreparedValidationInputPage, PreparedValidationInputScan,
        ValidationInputContinuation, ValidationInputPreparation,
    },
    validation_input_reads::{
        ValidationInputUsage, VerifiedValidationInputPage, VerifiedValidationInputs,
    },
    validation_preparation_document::decode,
    validation_registered_sources::RegistrationSourceCheck,
};
use crate::domain::{state_inputs::conflict, validation_rules::ValidationRules};
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use uuid::Uuid;

pub struct ValidationSavedInputQuery {
    pub protocol_id: Uuid,
    pub source_index: usize,
    pub reserved_bytes: usize,
    pub previous_source_bytes: usize,
    pub previous_visits: usize,
    pub timeout_seconds: u32,
}
pub trait ValidationSavedInputRepository: Sync {
    type Reader<'a>: ValidationSavedInputReader + Send + Sync
    where
        Self: 'a;
    fn saved_validation_inputs<'a>(
        &'a self,
        query: ValidationSavedInputQuery,
        check: RegistrationSourceCheck<'a>,
    ) -> impl Future<Output = Result<Self::Reader<'a>>> + Send;
}
pub trait ValidationSavedInputReader {
    fn inputs(&self) -> &VerifiedValidationInputs;
    fn saved(&self) -> &ValidationSavedInputSource;
    fn usage(&self) -> Result<ValidationInputUsage>;
    fn check(&self) -> Result<()>;
    fn page(
        &self,
        ordinal: usize,
        reserved: usize,
    ) -> impl Future<Output = Result<ValidationSavedInputPage>> + Send;
    fn scan(
        &self,
        reserved: usize,
    ) -> impl Future<Output = Result<Option<ValidationSavedInputScan>>> + Send;
    fn close(self) -> impl Future<Output = Result<ValidationInputUsage>> + Send;
}

#[derive(Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct StoredInputHeader {
    pub job_id: Uuid,
    pub source_ordinal: usize,
    pub scenario_id: String,
    pub comparison_job_id: Uuid,
    identity: Identity,
    pub comparison_context: ComparisonReadContext,
    pub registered_samples: usize,
    pub expected_pages: usize,
    pub recorded_at: DateTime<Utc>,
}
#[derive(Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct StoredInputBodyIndex {
    pub content_hash: String,
    pub canonical_bytes: usize,
    pub text_bytes: usize,
    pub recorded_at: DateTime<Utc>,
}
#[derive(Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct StoredInputPageIndex {
    pub comparison_job_id: Uuid,
    pub ordinal: usize,
    pub first_sample: usize,
    pub sample_count: usize,
    pub body: StoredInputBodyIndex,
}
#[derive(Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct StoredInputInventory {
    pub header: StoredInputHeader,
    pub pages: Vec<StoredInputPageIndex>,
    pub scan: Option<StoredInputBodyIndex>,
    #[serde(skip)]
    retained: usize,
}
impl StoredInputBodyIndex {
    fn validate(&self, earliest: DateTime<Utc>, read_at: DateTime<Utc>) -> Result<()> {
        if self.content_hash.len() != 64
            || !self
                .content_hash
                .bytes()
                .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
            || !(1..=134217728).contains(&self.canonical_bytes)
            || !(1..=268435456).contains(&self.text_bytes)
            || self.recorded_at < earliest
            || self.recorded_at > read_at
        {
            return Err(conflict("validation_saved_input_index").into());
        }
        Ok(())
    }
}
impl StoredInputInventory {
    pub(crate) fn decode(
        text: &String,
        protocol_id: Uuid,
        source_index: usize,
        read_at: DateTime<Utc>,
        reserved: usize,
        check: RegistrationSourceCheck<'_>,
    ) -> Result<Self> {
        // This small directory is admitted before decoding; no page body is collected here.
        let value = decode::decode(text, reserved, check)?;
        let mut result: Self = serde_json::from_value(value)
            .map_err(|_| conflict("validation_saved_input_inventory"))?;
        result.validate(protocol_id, source_index, read_at, check)?;
        let maximum = ValidationRules::baseline().maximum_frozen_bytes;
        let bytes = size(&result, maximum)?;
        result.retained = budget(maximum, &[bytes, bytes, bytes, bytes, 16384])?;
        budget(maximum, &[reserved, text.capacity(), result.retained])?;
        check()?;
        Ok(result)
    }
    fn validate(
        &self,
        protocol_id: Uuid,
        source_index: usize,
        read_at: DateTime<Utc>,
        check: RegistrationSourceCheck<'_>,
    ) -> Result<()> {
        check()?;
        let h = &self.header;
        h.comparison_context.validate()?;
        if h.job_id != protocol_id
            || h.source_ordinal != source_index
            || source_index >= 16
            || h.comparison_job_id != h.comparison_context.job_id
            || h.registered_samples > 65536
            || h.expected_pages != h.registered_samples.div_ceil(128)
            || self.pages.len() > h.expected_pages
            || h.recorded_at < h.comparison_context.read_as_of
            || h.recorded_at > read_at
        {
            return Err(conflict("validation_saved_input_header").into());
        }
        let mut earliest = h.recorded_at;
        for (ordinal, page) in self.pages.iter().enumerate() {
            check()?;
            if page.ordinal != ordinal
                || page.comparison_job_id != h.comparison_job_id
                || page.first_sample != ordinal * 128
                || page.sample_count != (h.registered_samples - ordinal * 128).min(128)
            {
                return Err(conflict("validation_saved_input_prefix").into());
            }
            page.body.validate(earliest, read_at)?;
            earliest = page.body.recorded_at;
        }
        if let Some(scan) = &self.scan {
            scan.validate(earliest, read_at)?;
            if self.pages.len() != h.expected_pages {
                return Err(conflict("validation_saved_input_complete_prefix").into());
            }
        }
        check()
    }
    pub(crate) fn retained_bytes(&self) -> usize {
        self.retained
    }
    pub(crate) fn bind(
        self,
        inputs: &VerifiedValidationInputs,
        read_at: DateTime<Utc>,
    ) -> Result<ValidationSavedInputSource> {
        let h = &self.header;
        let original = inputs.original().origin().view();
        if h.identity != Identity::from_inputs(inputs)?
            || h.job_id != inputs.registration().job().id
            || h.source_ordinal != inputs.source_index()
            || h.scenario_id != inputs.scenario_id()
            || h.comparison_context != original.context
            || h.registered_samples != original.original.counts.registered
            || h.expected_pages != original.plan.input_pages().len()
            || h.recorded_at < inputs.registration().registered_at()
            || h.recorded_at < inputs.registration().prepared_at()
        {
            return Err(conflict("validation_saved_input_original").into());
        }
        Ok(ValidationSavedInputSource {
            inventory: self,
            read_at,
            session: Uuid::new_v4(),
        })
    }
}

/// A physical directory from one read-only snapshot, including an explicit partial prefix.
#[derive(Debug)]
pub struct ValidationSavedInputSource {
    pub(crate) inventory: StoredInputInventory,
    read_at: DateTime<Utc>,
    session: Uuid,
}
impl ValidationSavedInputSource {
    pub(crate) fn session(&self) -> Uuid {
        self.session
    }
    pub fn read_at(&self) -> DateTime<Utc> {
        self.read_at
    }
    pub fn recorded_at(&self) -> DateTime<Utc> {
        self.inventory.header.recorded_at
    }
    pub fn saved_pages(&self) -> usize {
        self.inventory.pages.len()
    }
    pub fn expected_pages(&self) -> usize {
        self.inventory.header.expected_pages
    }
    pub fn has_saved_scan(&self) -> bool {
        self.inventory.scan.is_some()
    }
    pub fn retained_bytes(&self) -> usize {
        self.inventory.retained_bytes()
    }
    pub(crate) fn page(
        &self,
        original: VerifiedValidationInputPage,
        ordinal: usize,
        content: String,
    ) -> Result<ValidationSavedInputPage> {
        let index = self
            .inventory
            .pages
            .get(ordinal)
            .ok_or_else(|| conflict("validation_saved_input_page"))?;
        if content.len() != index.body.text_bytes {
            return Err(conflict("validation_saved_input_bytes").into());
        }
        Ok(ValidationSavedInputPage {
            session: self.session,
            ordinal,
            original,
            content,
        })
    }
    pub(crate) fn scan(&self, content: String) -> Result<ValidationSavedInputScan> {
        if self
            .inventory
            .scan
            .as_ref()
            .is_none_or(|index| content.len() != index.text_bytes)
        {
            return Err(conflict("validation_saved_input_scan").into());
        }
        Ok(ValidationSavedInputScan {
            session: self.session,
            content,
        })
    }
}

/// Physical input awaiting full body verification by `ValidationInputRestoration`.
/// ```compile_fail
/// let _: dx::application::validation_input_restoration::ValidationSavedInputPage = serde_json::from_str("{}").unwrap();
/// ```
#[derive(Debug)]
pub struct ValidationSavedInputPage {
    session: Uuid,
    ordinal: usize,
    original: VerifiedValidationInputPage,
    content: String,
}
impl ValidationSavedInputPage {
    pub fn retained_bytes(&self) -> usize {
        self.original.retained_bytes() + self.content.capacity()
    }
}
#[derive(Debug)]
pub struct ValidationSavedInputScan {
    session: Uuid,
    content: String,
}

pub enum RestoredValidationInputPrefix {
    Partial {
        saved_pages: usize,
        expected_pages: usize,
    },
    Complete {
        scan: Box<PreparedValidationInputScan>,
        recorded_at: DateTime<Utc>,
    },
}
/// The original atomic page progress also guards recovery; errors never certify a prefix.
/// Reservations passed here are additional to those already inherited by `source`.
/// The saved directory and current saved text are admitted by this wrapper.
pub struct ValidationInputRestoration<'s, 'a> {
    saved: &'s ValidationSavedInputSource,
    preparation: ValidationInputPreparation<'s, 'a>,
    dependencies: &'s ValidationDependencySource<'a>,
}
impl<'s, 'a> ValidationInputRestoration<'s, 'a> {
    pub(super) fn working_bytes(&self) -> Result<usize> {
        budget(
            ValidationRules::baseline().maximum_frozen_bytes,
            &[
                self.dependencies.working_bytes()?,
                self.preparation.retained_bytes(),
            ],
        )
    }
    pub(super) fn into_continuation(
        self,
        reserved: usize,
        check: RegistrationSourceCheck<'_>,
    ) -> Result<ValidationInputContinuation> {
        let held = budget(
            ValidationRules::baseline().maximum_frozen_bytes,
            &[reserved, self.saved.retained_bytes()],
        )?;
        self.preparation.into_continuation(held, check)
    }
    pub(super) fn resume(
        continuation: ValidationInputContinuation,
        inputs: &VerifiedValidationInputs,
        saved: &'s ValidationSavedInputSource,
        source: &'s ValidationEvaluationSource<'a>,
        dependencies: &'s ValidationDependencySource<'a>,
        reserved: usize,
        check: RegistrationSourceCheck<'_>,
    ) -> Result<Self> {
        check()?;
        if saved.inventory.header.identity != Identity::from_inputs(inputs)? {
            return Err(conflict("validation_saved_input_original").into());
        }
        let held = budget(
            ValidationRules::baseline().maximum_frozen_bytes,
            &[reserved, saved.retained_bytes()],
        )?;
        let preparation = continuation.resume(inputs, source, dependencies, held, check)?;
        check()?;
        Ok(Self {
            saved,
            preparation,
            dependencies,
        })
    }
    pub fn new(
        inputs: &VerifiedValidationInputs,
        saved: &'s ValidationSavedInputSource,
        source: &'s ValidationEvaluationSource<'a>,
        dependencies: &'s ValidationDependencySource<'a>,
        reserved: usize,
        check: RegistrationSourceCheck<'_>,
    ) -> Result<Self> {
        check()?;
        if saved.inventory.header.identity != Identity::from_inputs(inputs)? {
            return Err(conflict("validation_saved_input_original").into());
        }
        let held = budget(
            ValidationRules::baseline().maximum_frozen_bytes,
            &[reserved, saved.retained_bytes()],
        )?;
        Ok(Self {
            saved,
            preparation: ValidationInputPreparation::new(
                inputs,
                source,
                dependencies,
                held,
                check,
            )?,
            dependencies,
        })
    }
    pub fn accepted_pages(&self) -> usize {
        self.preparation.accepted_pages()
    }
    pub fn retained_bytes(&self) -> usize {
        self.preparation.retained_bytes()
    }
    pub fn accept(
        &mut self,
        page: &ValidationSavedInputPage,
        reserved: usize,
        check: RegistrationSourceCheck<'_>,
    ) -> Result<PreparedValidationInputPage> {
        check()?;
        if page.session != self.saved.session || page.ordinal != self.accepted_pages() {
            return Err(conflict("validation_saved_input_session").into());
        }
        let index = &self.saved.inventory.pages[page.ordinal];
        let body = self.body(&index.body, &page.content);
        let stored = ValidationStoredInputPage {
            body,
            comparison_job_id: index.comparison_job_id,
            ordinal: index.ordinal,
            first_sample: index.first_sample,
            sample_count: index.sample_count,
        };
        let held = budget(
            ValidationRules::baseline().maximum_frozen_bytes,
            &[reserved, self.saved.retained_bytes()],
        )?;
        self.preparation
            .accept_saved(&page.original, &stored, held, check)
    }
    fn body<'b>(
        &self,
        index: &'b StoredInputBodyIndex,
        content: &'b String,
    ) -> ValidationStoredInputBody<'b> {
        ValidationStoredInputBody {
            protocol_id: self.saved.inventory.header.job_id,
            source_index: self.saved.inventory.header.source_ordinal,
            content_hash: &index.content_hash,
            canonical_bytes: index.canonical_bytes,
            content,
        }
    }
    pub fn finish(
        self,
        scan: Option<&ValidationSavedInputScan>,
        reserved: usize,
        check: RegistrationSourceCheck<'_>,
    ) -> Result<RestoredValidationInputPrefix> {
        check()?;
        budget(
            ValidationRules::baseline().maximum_frozen_bytes,
            &[
                reserved,
                self.saved.retained_bytes(),
                self.preparation.retained_bytes(),
                self.dependencies.working_bytes()?,
            ],
        )?;
        if self.accepted_pages() != self.saved.saved_pages() {
            return Err(conflict("validation_saved_input_unread_prefix").into());
        }
        let Some(index) = &self.saved.inventory.scan else {
            if scan.is_some() {
                return Err(conflict("validation_saved_input_scan").into());
            }
            check()?;
            return Ok(RestoredValidationInputPrefix::Partial {
                saved_pages: self.saved.saved_pages(),
                expected_pages: self.saved.expected_pages(),
            });
        };
        let actual = scan
            .filter(|s| s.session == self.saved.session)
            .ok_or_else(|| conflict("validation_saved_input_session"))?;
        let held = budget(
            ValidationRules::baseline().maximum_frozen_bytes,
            &[
                reserved,
                self.saved.retained_bytes(),
                actual.content.capacity(),
            ],
        )?;
        let body = self.body(index, &actual.content);
        let complete = self.preparation.finish(held, check)?;
        let verification = budget(
            ValidationRules::baseline().maximum_frozen_bytes,
            &[
                held - actual.content.capacity(),
                self.dependencies.working_bytes()?,
            ],
        )?;
        complete.verify_saved(&body, verification, check)?;
        check()?;
        Ok(RestoredValidationInputPrefix::Complete {
            scan: Box::new(complete),
            recorded_at: index.recorded_at,
        })
    }
}

#[cfg(test)]
#[path = "validation_input_restoration_tests.rs"]
mod tests;
