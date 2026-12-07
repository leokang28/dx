//! Bounded complete mathematical batches, encoded before releasing each batch's workspaces.
//! Neither publication ownership nor complete protocol execution can be inferred from a packet.
use super::{
    error::{DomainError, Result},
    policy::content_hash,
    state_inputs::{conflict, encoded_size},
    validation_bootstrap::ValidationBootstrapGroups,
    validation_interval::ValidationIntervalBatchEvidence,
    validation_resampling_batch::{
        ValidationResamplingInput, ValidationResamplingKind, prepare_validation_resampling_batch,
    },
    validation_rules::ValidationRules,
};
use serde::Serialize;
use std::collections::BTreeSet;

const VERSION: &str = "m4-validation-resampling-packet-v1";
pub const EXPANDED_PACKET_VERSION: &str = "m4-validation-resampling-packet-v2";
pub const MAXIMUM_PACKET_BATCHES: usize = 64;
pub const MAXIMUM_EXPANDED_PACKET_BATCHES: usize = 256;
pub const MAXIMUM_PACKET_REPLICATE_ROWS: usize = 8_388_608;
const BATCHES_PER_PAGE: usize = 4;
const SCRATCH: usize = 256 * 1024;

#[derive(Clone, Copy)]
pub struct ValidationResamplingWork<'a> {
    pub groups: &'a ValidationBootstrapGroups,
    pub input: ValidationResamplingInput<'a>,
    pub seed: u64,
    pub batch_index: usize,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct ValidationResamplingCoordinate {
    pub scope_hash: String,
    pub groups_hash: String,
    pub input_hash: String,
    pub kind: ValidationResamplingKind,
    pub seed: String,
    pub batch_index: usize,
}

/// Complete original batch body, including every failed/nonfinite/empty replicate.
/// These bytes cannot be decoded into mathematical or database publication authority.
#[derive(Debug, Serialize)]
pub struct ValidationEncodedBatch {
    coordinate: ValidationResamplingCoordinate,
    original_hash: String,
    body: Box<str>,
    /// Runtime projection of this very same batch; not reconstructed from the serialized body.
    #[serde(skip)]
    interval_evidence: ValidationIntervalBatchEvidence,
}
impl ValidationEncodedBatch {
    pub fn coordinate(&self) -> &ValidationResamplingCoordinate {
        &self.coordinate
    }
    pub fn original_hash(&self) -> &str {
        &self.original_hash
    }
    pub fn body(&self) -> &str {
        &self.body
    }
    pub fn interval_evidence(&self) -> &ValidationIntervalBatchEvidence {
        &self.interval_evidence
    }
}

#[derive(Debug, Serialize)]
pub struct ValidationResamplingPacketPage {
    ordinal: usize,
    first_batch: usize,
    next_batch: usize,
    replicates: usize,
    batches: Vec<ValidationEncodedBatch>,
    content_hash: String,
}
impl ValidationResamplingPacketPage {
    pub fn ordinal(&self) -> usize {
        self.ordinal
    }
    pub fn first_batch(&self) -> usize {
        self.first_batch
    }
    pub fn next_batch(&self) -> usize {
        self.next_batch
    }
    pub fn replicates(&self) -> usize {
        self.replicates
    }
    pub fn batches(&self) -> &[ValidationEncodedBatch] {
        &self.batches
    }
    pub fn content_hash(&self) -> &str {
        &self.content_hash
    }
}

/// No partial packet escapes on cancellation or capacity failure. Actual atomic commit is separate.
/// ```compile_fail
/// let _: dx::domain::validation_resampling_packet::ValidationResamplingPacket = serde_json::from_str("{}").unwrap();
/// ```
/// ```compile_fail
/// fn omit(p: &mut dx::domain::validation_resampling_packet::ValidationResamplingPacket) {
///     p.pages().clear();
/// }
/// ```
#[derive(Debug, Serialize)]
pub struct ValidationResamplingPacket {
    version: &'static str,
    ordered_work_hash: String,
    batches: usize,
    replicate_rows: usize,
    pages: Vec<ValidationResamplingPacketPage>,
    content_hash: String,
    #[serde(skip)]
    retained: usize,
    #[serde(skip)]
    reference_visits: usize,
}
impl ValidationResamplingPacket {
    pub fn version(&self) -> &str {
        self.version
    }
    pub fn pages(&self) -> &[ValidationResamplingPacketPage] {
        &self.pages
    }
    pub fn batches(&self) -> usize {
        self.batches
    }
    pub fn replicate_rows(&self) -> usize {
        self.replicate_rows
    }
    pub fn ordered_work_hash(&self) -> &str {
        &self.ordered_work_hash
    }
    pub fn content_hash(&self) -> &str {
        &self.content_hash
    }
    /// Encoded output and bounded metadata only. Borrowed original inputs are not retained here.
    pub fn retained_bytes(&self) -> usize {
        self.retained
    }
    pub fn reference_visits(&self) -> usize {
        self.reference_visits
    }
}

fn capacity(field: &str) -> DomainError {
    DomainError::new(
        "capacity_exceeded",
        field,
        "complete resampling packet exceeds its joint budget",
    )
}
fn bytes(parts: &[usize]) -> Result<usize> {
    parts.iter().try_fold(0usize, |n, part| {
        n.checked_add(*part)
            .filter(|n| *n <= ValidationRules::baseline().maximum_frozen_bytes)
            .ok_or_else(|| capacity("validation_packet_bytes"))
    })
}
fn tick<E: From<DomainError>>(
    visits: &mut usize,
    check: &(dyn Fn() -> std::result::Result<(), E> + Sync),
) -> std::result::Result<(), E> {
    check()?;
    *visits = visits
        .checked_add(1)
        .filter(|n| *n <= ValidationRules::baseline().maximum_visits)
        .ok_or_else(|| capacity("validation_packet_visits"))?;
    Ok(())
}
fn same_input(left: ValidationResamplingInput<'_>, right: ValidationResamplingInput<'_>) -> bool {
    use ValidationResamplingInput as I;
    match (left, right) {
        (I::Additive(a), I::Additive(b)) => std::ptr::eq(a, b),
        (I::Ranking(a), I::Ranking(b)) => std::ptr::eq(a, b),
        (I::Reliability(a), I::Reliability(b)) => std::ptr::eq(a, b),
        _ => false,
    }
}
struct Preflight {
    coordinates: Vec<ValidationResamplingCoordinate>,
    parents: usize,
    replicate_rows: usize,
    visits: usize,
    scratch: usize,
}
fn preflight<E: From<DomainError>>(
    work: &[ValidationResamplingWork<'_>],
    previous_visits: usize,
    reserved: usize,
    check: &(dyn Fn() -> std::result::Result<(), E> + Sync),
) -> std::result::Result<Preflight, E> {
    preflight_with_maximum(
        work,
        previous_visits,
        reserved,
        MAXIMUM_PACKET_BATCHES,
        check,
    )
}
fn preflight_with_maximum<E: From<DomainError>>(
    work: &[ValidationResamplingWork<'_>],
    previous_visits: usize,
    reserved: usize,
    maximum_batches: usize,
    check: &(dyn Fn() -> std::result::Result<(), E> + Sync),
) -> std::result::Result<Preflight, E> {
    check()?;
    if work.is_empty() || work.len() > maximum_batches {
        return Err(capacity("validation_packet_batches").into());
    }
    // Original v1 reservation stays exact. The expanded coordinate vector, duplicate keys and
    // canonical hash tree/encoding coexist; they need their own jointly charged metadata room.
    let scratch = SCRATCH
        .checked_mul(maximum_batches.div_ceil(MAXIMUM_PACKET_BATCHES))
        .ok_or_else(|| capacity("validation_packet_bytes"))?;
    bytes(&[reserved, scratch])?;
    let mut out = Preflight {
        coordinates: Vec::with_capacity(work.len()),
        parents: 0,
        replicate_rows: 0,
        visits: previous_visits,
        scratch,
    };
    let rules = ValidationRules::baseline();
    let mut unique = BTreeSet::new();
    for (i, w) in work.iter().enumerate() {
        tick(&mut out.visits, check)?;
        if previous_visits < w.groups.reference_visits()
            || previous_visits < w.input.reference_visits()
        {
            return Err(conflict("validation_packet_visit_prefix").into());
        }
        if w.input.groups_hash() != w.groups.content_hash()
            || w.batch_index >= rules.bootstrap_replicates / rules.bootstrap_batch_size
        {
            return Err(conflict("validation_packet_original_batch").into());
        }
        // Borrowing one object repeatedly does not duplicate memory. Equal roots of distinct
        // allocations do not give that exemption; all original buffers remain live during work.
        let (mut same_frame, mut same_prepared) = (false, false);
        for prior in &work[..i] {
            tick(&mut out.visits, check)?;
            same_frame |= std::ptr::eq(prior.groups, w.groups);
            same_prepared |= same_input(prior.input, w.input);
        }
        if !same_frame {
            out.parents = bytes(&[out.parents, w.groups.retained_bytes()])?;
        }
        if !same_prepared {
            out.parents = bytes(&[out.parents, w.input.retained_bytes()])?;
        }
        bytes(&[reserved, scratch, out.parents])?;
        out.replicate_rows = out
            .replicate_rows
            .checked_add(
                w.groups
                    .selected_rows()
                    .checked_mul(rules.bootstrap_batch_size)
                    .ok_or_else(|| capacity("validation_packet_rows"))?,
            )
            .filter(|n| *n <= MAXIMUM_PACKET_REPLICATE_ROWS)
            .ok_or_else(|| capacity("validation_packet_rows"))?;
        let coordinate = ValidationResamplingCoordinate {
            scope_hash: w.groups.scope_hash().into(),
            groups_hash: w.groups.content_hash().into(),
            input_hash: w.input.content_hash().into(),
            kind: w.input.kind(),
            seed: format!("{:016x}", w.seed),
            batch_index: w.batch_index,
        };
        if !unique.insert(content_hash(&(VERSION, &coordinate))?) {
            return Err(conflict("validation_packet_duplicate_batch").into());
        }
        out.coordinates.push(coordinate);
    }
    check()?;
    Ok(out)
}

/// Every caller-held material except the referenced prepared inputs/frames belongs in `reserved`.
/// The supplied visit count is cumulative after preparing *all* inputs, not one fresh allowance.
pub fn prepare_validation_resampling_packet<E: From<DomainError>>(
    work: &[ValidationResamplingWork<'_>],
    previous_visits: usize,
    reserved: usize,
    check: &(dyn Fn() -> std::result::Result<(), E> + Sync),
) -> std::result::Result<ValidationResamplingPacket, E> {
    let plan = preflight(work, previous_visits, reserved, check)?;
    encode_packet(work, plan, VERSION, reserved, check)
}

/// Explicit v2 envelope: up to 256 original batches within the SAME row, byte and visit budgets.
/// The check callback must retain the caller's registered deadlines; this grants no extra time.
/// Original batch bodies, interval evidence and 128-replicate page boundaries remain unchanged.
pub fn prepare_expanded_validation_resampling_packet<E: From<DomainError>>(
    work: &[ValidationResamplingWork<'_>],
    previous_visits: usize,
    reserved: usize,
    check: &(dyn Fn() -> std::result::Result<(), E> + Sync),
) -> std::result::Result<ValidationResamplingPacket, E> {
    let plan = preflight_with_maximum(
        work,
        previous_visits,
        reserved,
        MAXIMUM_EXPANDED_PACKET_BATCHES,
        check,
    )?;
    encode_packet(work, plan, EXPANDED_PACKET_VERSION, reserved, check)
}

fn encode_packet<E: From<DomainError>>(
    work: &[ValidationResamplingWork<'_>],
    plan: Preflight,
    version: &'static str,
    reserved: usize,
    check: &(dyn Fn() -> std::result::Result<(), E> + Sync),
) -> std::result::Result<ValidationResamplingPacket, E> {
    let mut visits = plan.visits;
    let shared = bytes(&[reserved, plan.scratch, plan.parents])?;
    let ordered_work_hash = content_hash(&(version, &plan.coordinates))?;
    let mut pages = Vec::with_capacity(work.len().div_ceil(BATCHES_PER_PAGE));
    let mut current = Vec::with_capacity(BATCHES_PER_PAGE);
    let mut encoded_outputs = 0usize;
    let mut projection_outputs = 0usize;
    let maximum = ValidationRules::baseline().maximum_frozen_bytes;
    for (i, (w, coordinate)) in work.iter().zip(plan.coordinates).enumerate() {
        tick(&mut visits, check)?;
        // The original batch already charges its own parents; all other originals stay reserved.
        let others = shared
            .checked_sub(w.groups.retained_bytes())
            .and_then(|n| n.checked_sub(w.input.retained_bytes()))
            .ok_or_else(|| conflict("validation_packet_parents"))?;
        let batch = prepare_validation_resampling_batch(
            w.groups,
            w.input,
            w.seed,
            w.batch_index,
            visits,
            bytes(&[others, encoded_outputs])?,
            check,
        )?;
        visits = batch.reference_visits();
        let interval_evidence = ValidationIntervalBatchEvidence::capture(
            &batch,
            &coordinate,
            visits,
            bytes(&[shared, encoded_outputs])?,
            check,
        )?;
        visits = interval_evidence.reference_visits();
        let projection_bytes = interval_evidence.retained_bytes();
        projection_outputs = bytes(&[projection_outputs, projection_bytes])?;
        tick(&mut visits, check)?;
        let encoded = encoded_size(&batch, maximum)?;
        // Encoding plus shrinking a String can coexist with the full original mathematical batch.
        bytes(&[
            shared,
            encoded_outputs,
            batch.retained_bytes(),
            projection_bytes,
            encoded,
            encoded,
            encoded,
        ])?;
        let body = serde_json::to_string(&batch)
            .map_err(|_| conflict("validation_packet_encoding"))?
            .into_boxed_str();
        let original_hash = batch.content_hash().to_owned();
        drop(batch);
        tick(&mut visits, check)?;
        let encoded = ValidationEncodedBatch {
            coordinate,
            original_hash,
            body,
            interval_evidence,
        };
        encoded_outputs = bytes(&[
            encoded_outputs,
            encoded_size(&encoded, maximum)?,
            projection_bytes,
            1024,
        ])?;
        bytes(&[shared, encoded_outputs])?;
        current.push(encoded);
        if current.len() == BATCHES_PER_PAGE || i + 1 == work.len() {
            let mut page = ValidationResamplingPacketPage {
                ordinal: pages.len(),
                first_batch: i + 1 - current.len(),
                next_batch: i + 1,
                replicates: current.len() * ValidationRules::baseline().bootstrap_batch_size,
                batches: std::mem::replace(&mut current, Vec::with_capacity(BATCHES_PER_PAGE)),
                content_hash: String::new(),
            };
            let n = encoded_size(&page, maximum)?;
            bytes(&[shared, encoded_outputs, n, n, n])?;
            tick(&mut visits, check)?;
            page.content_hash = content_hash(&(version, &page))?;
            pages.push(page);
        }
    }
    let mut packet = ValidationResamplingPacket {
        version,
        ordered_work_hash,
        batches: work.len(),
        replicate_rows: plan.replicate_rows,
        pages,
        content_hash: String::new(),
        retained: 0,
        reference_visits: 0,
    };
    let n = encoded_size(&packet, maximum)?;
    bytes(&[shared, encoded_outputs, n, n, n])?;
    tick(&mut visits, check)?;
    packet.content_hash = content_hash(&(version, &packet))?;
    packet.retained = bytes(&[
        plan.scratch,
        encoded_size(&packet, maximum)?,
        projection_outputs,
    ])?;
    bytes(&[reserved, plan.parents, packet.retained])?;
    packet.reference_visits = visits;
    check()?;
    Ok(packet)
}

#[cfg(test)]
#[path = "validation_resampling_packet_tests.rs"]
mod tests;
