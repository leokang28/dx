//! Physical plan recovery. A saved plan or receipt never grants current worker ownership.
use super::{
    error::Result, validation_registered_sources::RegistrationSourceCheck,
    validation_statistics_encoding::ValidationStatisticsEncoding,
};
use chrono::{DateTime, Utc};
use uuid::Uuid;

pub struct ValidationStatisticsWriteRequest<'a> {
    pub lease: &'a crate::domain::m1_job::M1Lease,
    pub expected: &'a ValidationStatisticsEncoding,
    /// Cumulative work already performed; cannot omit the encoding's original visits.
    pub previous_usage: ValidationStatisticsUsage,
    /// Other live inputs, excluding the encoding and lease (charged by the repository).
    pub reserved_bytes: usize,
    /// Remaining current unit time, capped by the original lease's frozen unit timeout.
    pub timeout_seconds: u32,
}

pub struct ValidationStatisticsQuery<'a> {
    pub protocol_id: Uuid,
    /// The complete encoding prepared from the actual original inputs, never decoded JSON.
    pub expected: &'a ValidationStatisticsEncoding,
    /// Other live data, excluding `expected` (charged by the reader).
    pub reserved_bytes: usize,
    pub previous_source_bytes: usize,
    pub previous_visits: usize,
    pub timeout_seconds: u32,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ValidationStatisticsUsage {
    pub source_bytes: usize,
    pub reference_visits: usize,
    pub workspace_peak_bytes: usize,
}

/// Original durable receipt coordinates. Typed product verification belongs to its reader.
#[derive(Debug)]
pub struct ValidationStatisticsReceipt {
    pub(crate) ordinal: usize,
    pub(crate) unit_hash: String,
    pub(crate) result_hash: String,
    pub(crate) generation: i64,
    pub(crate) committed_at: DateTime<Utc>,
    pub(crate) usage: ValidationStatisticsUsage,
}
impl ValidationStatisticsReceipt {
    pub fn ordinal(&self) -> usize {
        self.ordinal
    }
    pub fn unit_hash(&self) -> &str {
        &self.unit_hash
    }
    pub fn result_hash(&self) -> &str {
        &self.result_hash
    }
    pub fn generation(&self) -> i64 {
        self.generation
    }
    pub fn committed_at(&self) -> DateTime<Utc> {
        self.committed_at
    }
    pub fn usage(&self) -> ValidationStatisticsUsage {
        self.usage
    }
}

/// Complete stored text checked against actual preparation and every original physical source.
/// This does not deserialize an executable plan, advance its parent, or certify a typed result.
/// ```compile_fail
/// let _: dx::application::validation_statistics_registration::ValidationStatisticsRegistration = serde_json::from_str("{}").unwrap();
/// ```
/// ```compile_fail
/// fn change(r: &mut dx::application::validation_statistics_registration::ValidationStatisticsRegistration) {
///     r.receipts().clear();
/// }
/// ```
#[derive(Debug)]
pub struct ValidationStatisticsRegistration {
    pub(crate) protocol_id: Uuid,
    pub(crate) content: String,
    pub(crate) content_hash: String,
    pub(crate) plan_hash: String,
    pub(crate) registered_at: DateTime<Utc>,
    pub(crate) recorded_at: DateTime<Utc>,
    pub(crate) read_at: DateTime<Utc>,
    pub(crate) generation: i64,
    pub(crate) sources: usize,
    pub(crate) units: usize,
    pub(crate) initial_usage: ValidationStatisticsUsage,
    pub(crate) durable_usage: ValidationStatisticsUsage,
    pub(crate) receipts: Vec<ValidationStatisticsReceipt>,
    pub(crate) source_bytes: usize,
    pub(crate) visits: usize,
}
impl ValidationStatisticsRegistration {
    pub fn protocol_id(&self) -> Uuid {
        self.protocol_id
    }
    pub fn content(&self) -> &str {
        &self.content
    }
    pub fn content_hash(&self) -> &str {
        &self.content_hash
    }
    pub fn plan_hash(&self) -> &str {
        &self.plan_hash
    }
    pub fn registered_at(&self) -> DateTime<Utc> {
        self.registered_at
    }
    pub fn recorded_at(&self) -> DateTime<Utc> {
        self.recorded_at
    }
    pub fn read_at(&self) -> DateTime<Utc> {
        self.read_at
    }
    pub fn retained_bytes(&self) -> usize {
        std::mem::size_of::<Self>()
            + self.content.capacity()
            + self.content_hash.capacity()
            + self.plan_hash.capacity()
            + self.receipts.capacity() * std::mem::size_of::<ValidationStatisticsReceipt>()
            + self
                .receipts
                .iter()
                .map(|r| r.unit_hash.capacity() + r.result_hash.capacity())
                .sum::<usize>()
    }
    pub fn generation(&self) -> i64 {
        self.generation
    }
    pub fn source_count(&self) -> usize {
        self.sources
    }
    pub fn unit_count(&self) -> usize {
        self.units
    }
    pub fn initial_usage(&self) -> ValidationStatisticsUsage {
        self.initial_usage
    }
    pub fn durable_usage(&self) -> ValidationStatisticsUsage {
        self.durable_usage
    }
    pub fn receipts(&self) -> &[ValidationStatisticsReceipt] {
        &self.receipts
    }
    /// This read's cumulative cost; separate from the immutable durable execution counters.
    pub fn source_bytes_used(&self) -> usize {
        self.source_bytes
    }
    pub fn reference_visits(&self) -> usize {
        self.visits
    }
}

/// Historical source/scan cost, authenticated by the physical reader; not a work receipt.
#[derive(Debug, Clone, Copy)]
pub(crate) struct ValidationPublicationCost {
    pub usage: ValidationStatisticsUsage,
    pub generation: i64,
    pub recorded_at: DateTime<Utc>,
}

#[allow(clippy::too_many_arguments)]
pub(crate) fn publication_usage(
    receipts: &[ValidationStatisticsReceipt],
    markers: &[ValidationPublicationCost],
    initial: ValidationStatisticsUsage,
    first_generation: i64,
    current_generation: i64,
    recorded_at: DateTime<Utc>,
    read_at: DateTime<Utc>,
    reserved: usize,
    check: RegistrationSourceCheck<'_>,
) -> Result<ValidationStatisticsUsage> {
    use super::comparison_summary_preparation::budget;
    use crate::domain::{state_inputs::conflict, validation_rules::ValidationRules};
    check()?;
    initial.validate()?;
    if markers.len() > 32
        || receipts.len() > 1024
        || first_generation < 1
        || current_generation < first_generation
        || recorded_at > read_at
    {
        return Err(conflict("validation_statistics_publication_usage").into());
    }
    if markers.is_empty() {
        // The caller has already verified the original ordinal receipt prefix.
        check()?;
        return Ok(receipts.last().map_or(initial, |r| r.usage));
    }
    budget(
        ValidationRules::baseline().maximum_frozen_bytes,
        &[
            reserved,
            (receipts.len() + markers.len()) * std::mem::size_of::<ValidationPublicationCost>() * 2,
        ],
    )?;
    let mut points = Vec::with_capacity(receipts.len() + markers.len());
    points.extend(receipts.iter().map(|r| ValidationPublicationCost {
        usage: r.usage,
        generation: r.generation,
        recorded_at: r.committed_at,
    }));
    points.extend_from_slice(markers);
    // Clock ties do not establish insertion order. A valid shared cumulative ledger still
    // has comparable counters; this ordering accepts ties without allowing crossed resets.
    points.sort_unstable_by_key(|p| {
        (
            p.recorded_at,
            p.generation,
            p.usage.source_bytes,
            p.usage.reference_visits,
            p.usage.workspace_peak_bytes,
        )
    });
    let mut usage = initial;
    let mut generation = first_generation;
    for point in points {
        check()?;
        point.usage.validate()?;
        if point.recorded_at < recorded_at
            || point.recorded_at > read_at
            || point.generation < generation
            || point.generation > current_generation
            || point.usage.source_bytes < usage.source_bytes
            || point.usage.reference_visits < usage.reference_visits
            || point.usage.workspace_peak_bytes < usage.workspace_peak_bytes
        {
            return Err(conflict("validation_statistics_publication_usage").into());
        }
        usage = point.usage;
        generation = point.generation;
    }
    check()?;
    Ok(usage)
}

pub trait ValidationStatisticsRepository: Sync {
    /// Complete facts commit together. An error after commit is not proof of rollback:
    /// the same current owner can retry; a later owner must use its own actual lease.
    /// The returned immutable record does not grant authority for subsequent writes.
    fn save_validation_statistics_plan(
        &self,
        query: ValidationStatisticsWriteRequest<'_>,
        check: RegistrationSourceCheck<'_>,
    ) -> impl Future<Output = Result<ValidationStatisticsRegistration>> + Send;

    fn validation_statistics_registration(
        &self,
        query: ValidationStatisticsQuery<'_>,
        check: RegistrationSourceCheck<'_>,
    ) -> impl Future<Output = Result<ValidationStatisticsRegistration>> + Send;
}

impl ValidationStatisticsUsage {
    pub(crate) fn validate(self) -> Result<()> {
        let rules = crate::domain::validation_rules::ValidationRules::baseline();
        if self.source_bytes > rules.maximum_source_bytes
            || self.reference_visits > rules.maximum_visits
            || self.workspace_peak_bytes == 0
            || self.workspace_peak_bytes > rules.maximum_frozen_bytes
        {
            return Err(crate::application::history_inputs::capacity(
                "validation_statistics_durable_budget",
            )
            .into());
        }
        Ok(())
    }

    pub(crate) fn merge(self, stored: Self) -> Result<Self> {
        self.validate()?;
        stored.validate()?;
        Ok(Self {
            source_bytes: self.source_bytes.max(stored.source_bytes),
            reference_visits: self.reference_visits.max(stored.reference_visits),
            workspace_peak_bytes: self.workspace_peak_bytes.max(stored.workspace_peak_bytes),
        })
    }

    pub(crate) fn charge(self, bytes: usize, visits: usize, workspace: usize) -> Result<Self> {
        use super::comparison_summary_preparation::budget;
        let rules = crate::domain::validation_rules::ValidationRules::baseline();
        self.validate()?;
        let out = Self {
            source_bytes: budget(rules.maximum_source_bytes, &[self.source_bytes, bytes])?,
            reference_visits: budget(rules.maximum_visits, &[self.reference_visits, visits])?,
            workspace_peak_bytes: self.workspace_peak_bytes.max(workspace),
        };
        out.validate()?;
        Ok(out)
    }
}

#[allow(clippy::too_many_arguments)]
pub(crate) fn verify_prefix(
    receipts: &[ValidationStatisticsReceipt],
    initial: ValidationStatisticsUsage,
    units: usize,
    first_generation: i64,
    current_generation: i64,
    recorded_at: DateTime<Utc>,
    read_at: DateTime<Utc>,
    check: RegistrationSourceCheck<'_>,
) -> Result<()> {
    use crate::domain::state_inputs::conflict;
    initial.validate()?;
    if receipts.len() > units
        || first_generation < 1
        || current_generation < first_generation
        || recorded_at > read_at
    {
        return Err(conflict("validation_statistics_receipt_prefix").into());
    }
    let mut previous = initial;
    let mut at = recorded_at;
    let mut generation = first_generation;
    for (ordinal, receipt) in receipts.iter().enumerate() {
        check()?;
        receipt.usage.validate()?;
        let hash = |s: &str| {
            s.len() == 64
                && s.bytes()
                    .all(|c| c.is_ascii_digit() || (b'a'..=b'f').contains(&c))
        };
        if receipt.ordinal != ordinal
            || !hash(&receipt.unit_hash)
            || !hash(&receipt.result_hash)
            || receipt.generation < generation
            || receipt.generation > current_generation
            || receipt.committed_at < at
            || receipt.committed_at > read_at
            || receipt.usage.source_bytes < previous.source_bytes
            || receipt.usage.reference_visits < previous.reference_visits
            || receipt.usage.workspace_peak_bytes < previous.workspace_peak_bytes
        {
            return Err(conflict("validation_statistics_receipt_prefix").into());
        }
        previous = receipt.usage;
        at = receipt.committed_at;
        generation = receipt.generation;
    }
    check()
}

#[cfg(test)]
#[path = "validation_statistics_registration_tests.rs"]
mod tests;
