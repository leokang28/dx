//! Restore typed publication from the same physical snapshot as all original saved bodies.
use super::{
    comparison_samples::size,
    comparison_summary_preparation::budget,
    error::Result,
    validation_dependencies::ValidationDependencySource,
    validation_evaluation_source::ValidationEvaluationSource,
    validation_input_preparation::{
        PreparedValidationInputPage, PreparedValidationInputScan, ValidationInputContinuation,
    },
    validation_input_reads::VerifiedValidationInputs,
    validation_input_restoration::{
        RestoredValidationInputPrefix, StoredInputInventory, ValidationInputRestoration,
        ValidationSavedInputPage, ValidationSavedInputReader, ValidationSavedInputScan,
        ValidationSavedInputSource,
    },
    validation_preparation_document::decode,
    validation_registered_sources::RegistrationSourceCheck,
    validation_statistics_registration::{
        ValidationStatisticsQuery, ValidationStatisticsRegistration,
    },
};
use crate::domain::{
    policy::content_hash, state_inputs::conflict, validation_rules::ValidationRules,
};
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use uuid::Uuid;

pub struct ValidationPublishedInputQuery<'a> {
    pub statistics: ValidationStatisticsQuery<'a>,
    pub source_index: usize,
}
pub trait ValidationPublishedInputRepository: Sync {
    type Reader<'a>: ValidationPublishedInputReader + Send + Sync
    where
        Self: 'a;
    fn published_validation_inputs<'a>(
        &'a self,
        query: ValidationPublishedInputQuery<'_>,
        check: RegistrationSourceCheck<'a>,
    ) -> impl Future<Output = Result<Self::Reader<'a>>> + Send;
}
/// The directory is not a proof that its full bodies have been restored.
pub trait ValidationPublishedInputReader: ValidationSavedInputReader {
    fn statistics(&self) -> &ValidationStatisticsRegistration;
    fn publication(&self) -> &ValidationInputPublicationSource;
    /// Add preparation work to the same cumulative meter used by physical reads.
    fn account_preparation(
        &self,
        additional: super::validation_input_reads::ValidationInputUsage,
    ) -> Result<()>;
    /// Read this original unit's complete Calibration in the same snapshot and meter as
    /// the source/pages/scan. A structural receipt without its full body is rejected.
    fn calibration(
        &self,
        unit_ordinal: usize,
        reserved: usize,
    ) -> impl Future<
        Output = Result<super::validation_calibration_restoration::StoredValidationCalibration>,
    > + Send;
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct PublicationPoint {
    pub generation: i64,
    pub recorded_at: DateTime<Utc>,
}
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct PublicationPage {
    pub ordinal: usize,
    pub unit_ordinal: usize,
    pub unit_hash: String,
    pub content_hash: String,
    pub point: PublicationPoint,
}
#[derive(Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct PublicationScan {
    pub content_hash: String,
    pub point: PublicationPoint,
}
#[derive(Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct StoredPublicationInventory {
    pub protocol_id: Uuid,
    pub source_index: usize,
    pub statistics_hash: String,
    pub plan_hash: String,
    pub source: Option<PublicationPoint>,
    pub pages: Vec<PublicationPage>,
    pub scan: Option<PublicationScan>,
    #[serde(skip)]
    retained: usize,
}
impl StoredPublicationInventory {
    pub(crate) fn decode(
        text: &String,
        reserved: usize,
        check: RegistrationSourceCheck<'_>,
    ) -> Result<Self> {
        let value = decode::decode(text, reserved, check)?;
        let mut result: Self = serde_json::from_value(value)
            .map_err(|_| conflict("validation_publication_directory"))?;
        if result.source_index >= 16 || result.pages.len() > 512 {
            return Err(conflict("validation_publication_directory_bound").into());
        }
        let maximum = ValidationRules::baseline().maximum_frozen_bytes;
        let bytes = size(&result, maximum)?;
        result.retained = budget(maximum, &[bytes, bytes, bytes, bytes, 16384])?;
        budget(maximum, &[reserved, text.capacity(), result.retained])?;
        check()?;
        Ok(result)
    }
    pub(crate) fn retained_bytes(&self) -> usize {
        self.retained
    }
    fn validate(
        &self,
        statistics: &ValidationStatisticsRegistration,
        raw: &StoredInputInventory,
        check: RegistrationSourceCheck<'_>,
    ) -> Result<()> {
        check()?;
        if self.protocol_id != statistics.protocol_id()
            || self.protocol_id != raw.header.job_id
            || self.source_index != raw.header.source_ordinal
            || self.source_index >= statistics.source_count()
            || self.statistics_hash != statistics.content_hash()
            || self.plan_hash != statistics.plan_hash()
            || self.pages.len() > raw.pages.len()
            || raw.header.recorded_at > statistics.read_at()
        {
            return Err(conflict("validation_publication_original").into());
        }
        let Some(source) = self.source else {
            if !self.pages.is_empty() || self.scan.is_some() {
                return Err(conflict("validation_publication_missing_source").into());
            }
            return check();
        };
        let mut prior = PublicationPoint {
            generation: statistics.generation(),
            recorded_at: statistics.recorded_at().max(raw.header.recorded_at),
        };
        let valid = |point: PublicationPoint, previous: PublicationPoint| -> Result<()> {
            if point.generation < previous.generation
                || point.recorded_at < previous.recorded_at
                || point.recorded_at > statistics.read_at()
            {
                return Err(conflict("validation_publication_clock").into());
            }
            Ok(())
        };
        valid(source, prior)?;
        prior = source;
        for (ordinal, page) in self.pages.iter().enumerate() {
            check()?;
            let body = &raw.pages[ordinal].body;
            let receipt = statistics
                .receipts()
                .get(page.unit_ordinal)
                .ok_or_else(|| conflict("validation_publication_receipt"))?;
            if page.ordinal != ordinal
                || page.content_hash != body.content_hash
                || page.unit_hash != receipt.unit_hash()
                || page.content_hash != receipt.result_hash()
                || page.point.generation != receipt.generation()
                || page.point.recorded_at < body.recorded_at
                || (ordinal > 0 && page.unit_ordinal <= self.pages[ordinal - 1].unit_ordinal)
            {
                return Err(conflict("validation_publication_page").into());
            }
            valid(page.point, prior)?;
            prior = page.point;
        }
        if let Some(scan) = &self.scan {
            let body = raw
                .scan
                .as_ref()
                .ok_or_else(|| conflict("validation_publication_scan"))?;
            if self.pages.len() != raw.header.expected_pages
                || scan.content_hash != body.content_hash
                || scan.point.recorded_at < body.recorded_at
            {
                return Err(conflict("validation_publication_scan").into());
            }
            valid(scan.point, prior)?;
        }
        check()
    }
    pub(crate) fn bind(
        self,
        statistics: &ValidationStatisticsRegistration,
        saved: &ValidationSavedInputSource,
        check: RegistrationSourceCheck<'_>,
    ) -> Result<ValidationInputPublicationSource> {
        self.validate(statistics, &saved.inventory, check)?;
        if saved.read_at() != statistics.read_at() {
            return Err(conflict("validation_publication_read_clock").into());
        }
        check()?;
        Ok(ValidationInputPublicationSource {
            inventory: self,
            session: saved.session(),
            statistics_bytes: statistics.retained_bytes(),
        })
    }
}

/// Actual physical publication directory; only full restoration certifies published bodies.
#[derive(Debug)]
pub struct ValidationInputPublicationSource {
    inventory: StoredPublicationInventory,
    session: Uuid,
    statistics_bytes: usize,
}
impl ValidationInputPublicationSource {
    pub fn retained_bytes(&self) -> usize {
        self.inventory.retained
    }
    pub fn published_pages(&self) -> usize {
        self.inventory.pages.len()
    }
    pub fn source_recorded_at(&self) -> Option<DateTime<Utc>> {
        self.inventory.source.map(|p| p.recorded_at)
    }
    pub fn scan_recorded_at(&self) -> Option<DateTime<Utc>> {
        self.inventory.scan.as_ref().map(|s| s.point.recorded_at)
    }
    fn overhead(&self) -> usize {
        self.inventory.retained + self.statistics_bytes
    }
}

/// Full original page. `published()` distinguishes saved preparation from an actual receipt.
/// ```compile_fail
/// let _: dx::application::validation_published_inputs::RestoredValidationPublicationPage = serde_json::from_str("{}").unwrap();
/// ```
#[derive(Debug)]
pub struct RestoredValidationPublicationPage {
    prepared: PreparedValidationInputPage,
    publication: Option<PublicationPage>,
}
impl RestoredValidationPublicationPage {
    pub fn prepared(&self) -> &PreparedValidationInputPage {
        &self.prepared
    }
    pub fn published(&self) -> bool {
        self.publication.is_some()
    }
    pub fn unit_ordinal(&self) -> Option<usize> {
        self.publication.as_ref().map(|p| p.unit_ordinal)
    }
    pub fn recorded_at(&self) -> Option<DateTime<Utc>> {
        self.publication.as_ref().map(|p| p.point.recorded_at)
    }
    pub fn generation(&self) -> Option<i64> {
        self.publication.as_ref().map(|p| p.point.generation)
    }
    pub fn retained_bytes(&self) -> usize {
        self.prepared.retained_bytes() + 1024
    }
}
/// Full original scan and the actual immutable publication clock, not SourceComplete authority.
/// ```compile_fail
/// let _: dx::application::validation_published_inputs::RestoredValidationPublicationScan = serde_json::from_str("{}").unwrap();
/// ```
#[derive(Debug)]
pub struct RestoredValidationPublicationScan {
    prepared: Box<PreparedValidationInputScan>,
    point: PublicationPoint,
}
impl RestoredValidationPublicationScan {
    pub fn prepared(&self) -> &PreparedValidationInputScan {
        &self.prepared
    }
    pub fn recorded_at(&self) -> DateTime<Utc> {
        self.point.recorded_at
    }
    pub fn generation(&self) -> i64 {
        self.point.generation
    }
}
pub enum RestoredValidationPublicationPrefix {
    Partial {
        published_pages: usize,
        expected_pages: usize,
        prepared_scan: Option<Box<PreparedValidationInputScan>>,
    },
    Complete(RestoredValidationPublicationScan),
}
/// Every saved page is rechecked, including unpublished suffixes. The directory cannot
/// promote raw preparation into publication. Additional reservations exclude reader-owned data.
pub struct ValidationInputPublicationRestoration<'s, 'a> {
    publication: &'s ValidationInputPublicationSource,
    saved: &'s ValidationSavedInputSource,
    raw: ValidationInputRestoration<'s, 'a>,
}

fn complete_directory_hash(
    saved: &StoredInputInventory,
    published: &StoredPublicationInventory,
    reserved: usize,
    check: RegistrationSourceCheck<'_>,
) -> Result<String> {
    check()?;
    if saved.scan.is_none()
        || published.scan.is_none()
        || published.source.is_none()
        || saved.pages.len() != saved.header.expected_pages
        || published.pages.len() != saved.header.expected_pages
        || saved.header.job_id != published.protocol_id
        || saved.header.source_ordinal != published.source_index
    {
        return Err(conflict("validation_publication_continuation_directory").into());
    }
    let maximum = ValidationRules::baseline().maximum_frozen_bytes;
    let bytes = size(&(saved, published), maximum)?;
    budget(maximum, &[reserved, bytes, bytes, bytes, bytes, 65536])?;
    for _ in &saved.pages {
        check()?;
    }
    for _ in &published.pages {
        check()?;
    }
    let hash = content_hash(&(
        "m4-validation-published-input-continuation-v1",
        saved,
        published,
    ))?;
    check()?;
    Ok(hash)
}

/// An owned, verified prefix over one fixed complete publication directory. It can
/// rebind a later read session but cannot promote unread bodies or grant a work receipt.
/// ```compile_fail
/// let _: dx::application::validation_published_inputs::ValidationPublishedInputContinuation = serde_json::from_str("{}").unwrap();
/// ```
#[derive(Serialize)]
pub struct ValidationPublishedInputContinuation {
    version: &'static str,
    directory_hash: String,
    preparation: ValidationInputContinuation,
}
impl ValidationPublishedInputContinuation {
    pub fn accepted_pages(&self) -> usize {
        self.preparation.accepted_pages()
    }
    pub fn retained_bytes(&self) -> Result<usize> {
        budget(
            ValidationRules::baseline().maximum_frozen_bytes,
            &[
                self.preparation.retained_bytes()?,
                self.directory_hash.capacity(),
                1024,
            ],
        )
    }
    pub fn resume<'s, 'a>(
        self,
        reader: &'s impl ValidationPublishedInputReader,
        source: &'s ValidationEvaluationSource<'a>,
        dependencies: &'s ValidationDependencySource<'a>,
        reserved: usize,
        check: RegistrationSourceCheck<'_>,
    ) -> Result<ValidationInputPublicationRestoration<'s, 'a>> {
        check()?;
        let saved = reader.saved();
        let publication = reader.publication();
        if publication.session != saved.session() {
            return Err(conflict("validation_publication_session").into());
        }
        let held = budget(
            ValidationRules::baseline().maximum_frozen_bytes,
            &[
                reserved,
                dependencies.working_bytes()?,
                self.retained_bytes()?,
                saved.retained_bytes(),
                publication.overhead(),
            ],
        )?;
        if complete_directory_hash(&saved.inventory, &publication.inventory, held, check)?
            != self.directory_hash
        {
            return Err(conflict("validation_publication_continuation_changed").into());
        }
        let raw = ValidationInputRestoration::resume(
            self.preparation,
            reader.inputs(),
            saved,
            source,
            dependencies,
            budget(
                ValidationRules::baseline().maximum_frozen_bytes,
                &[reserved, publication.overhead(), 1024],
            )?,
            check,
        )?;
        check()?;
        Ok(ValidationInputPublicationRestoration {
            publication,
            saved,
            raw,
        })
    }
}
impl<'s, 'a> ValidationInputPublicationRestoration<'s, 'a> {
    /// Only complete saved/publication directories may continue across sessions. The
    /// next page must come from the new session and still pass every original body check.
    pub fn into_continuation(
        self,
        reserved: usize,
        check: RegistrationSourceCheck<'_>,
    ) -> Result<ValidationPublishedInputContinuation> {
        let maximum = ValidationRules::baseline().maximum_frozen_bytes;
        let held = budget(
            maximum,
            &[
                reserved,
                self.raw.working_bytes()?,
                self.saved.retained_bytes(),
                self.publication.overhead(),
            ],
        )?;
        let directory_hash = complete_directory_hash(
            &self.saved.inventory,
            &self.publication.inventory,
            held,
            check,
        )?;
        let preparation = self.raw.into_continuation(
            budget(maximum, &[reserved, self.publication.overhead(), 1024])?,
            check,
        )?;
        check()?;
        Ok(ValidationPublishedInputContinuation {
            version: "m4-validation-published-input-continuation-v1",
            directory_hash,
            preparation,
        })
    }
    pub fn new(
        inputs: &VerifiedValidationInputs,
        saved: &'s ValidationSavedInputSource,
        publication: &'s ValidationInputPublicationSource,
        source: &'s ValidationEvaluationSource<'a>,
        dependencies: &'s ValidationDependencySource<'a>,
        reserved: usize,
        check: RegistrationSourceCheck<'_>,
    ) -> Result<Self> {
        if publication.session != saved.session() {
            return Err(conflict("validation_publication_session").into());
        }
        let held = budget(
            ValidationRules::baseline().maximum_frozen_bytes,
            &[reserved, publication.overhead()],
        )?;
        let raw =
            ValidationInputRestoration::new(inputs, saved, source, dependencies, held, check)?;
        Ok(Self {
            publication,
            saved,
            raw,
        })
    }
    pub fn accepted_pages(&self) -> usize {
        self.raw.accepted_pages()
    }
    pub fn retained_bytes(&self) -> usize {
        self.raw.retained_bytes()
    }
    pub fn accept(
        &mut self,
        page: &ValidationSavedInputPage,
        reserved: usize,
        check: RegistrationSourceCheck<'_>,
    ) -> Result<RestoredValidationPublicationPage> {
        let held = budget(
            ValidationRules::baseline().maximum_frozen_bytes,
            &[reserved, self.publication.overhead(), 1024],
        )?;
        // All coordinates were checked before restoration. No fallible operation follows
        // the original atomic page acceptance; its last cancellation still prevents advance.
        let publication = self
            .publication
            .inventory
            .pages
            .get(self.accepted_pages())
            .cloned();
        let prepared = self.raw.accept(page, held, check)?;
        Ok(RestoredValidationPublicationPage {
            prepared,
            publication,
        })
    }
    pub fn finish(
        self,
        scan: Option<&ValidationSavedInputScan>,
        reserved: usize,
        check: RegistrationSourceCheck<'_>,
    ) -> Result<RestoredValidationPublicationPrefix> {
        let held = budget(
            ValidationRules::baseline().maximum_frozen_bytes,
            &[reserved, self.publication.overhead()],
        )?;
        let raw = self.raw.finish(scan, held, check)?;
        let prepared_scan = match raw {
            RestoredValidationInputPrefix::Complete { scan, .. } => Some(scan),
            RestoredValidationInputPrefix::Partial { .. } => None,
        };
        let result = match (&self.publication.inventory.scan, prepared_scan) {
            (Some(publication), Some(prepared)) => {
                RestoredValidationPublicationPrefix::Complete(RestoredValidationPublicationScan {
                    prepared,
                    point: publication.point,
                })
            }
            (Some(_), None) => return Err(conflict("validation_publication_scan").into()),
            (None, prepared_scan) => RestoredValidationPublicationPrefix::Partial {
                published_pages: self.publication.published_pages(),
                expected_pages: self.saved.expected_pages(),
                prepared_scan,
            },
        };
        check()?;
        Ok(result)
    }
}

#[cfg(test)]
#[path = "validation_published_inputs_tests.rs"]
mod tests;
