//! Bounded complete save input. Encoding is neither a committed scan receipt nor first-use authority.
use super::{
    comparison_samples::size,
    error::Result,
    history_inputs::capacity,
    validation_history_catalog::ValidationHistoryCatalogSource,
    validation_history_children::{ValidationHistoryChildRelation, ValidationHistoryChildren},
    validation_history_complete::{
        ValidationHistory, ValidationHistoryUseOrigin, ValidationHistoryUseRecord,
    },
    validation_history_gaps::ValidationHistoryGapOrigin,
    validation_observation_scope::ValidationObservationKey,
    validation_preparation_document::{decode, hash, tree_space},
    validation_preparation_encoding::encode,
    validation_registered_sources::RegistrationSourceCheck,
    validation_registration::ValidationReservedChild,
    validation_registration_scope::{ValidationRegistrationScopes, tick},
    validation_research_input_history::space,
};
use crate::domain::{
    state_inputs::conflict, validation_holdout::ValidationHoldoutUse,
    validation_rules::ValidationRules,
};
use chrono::{DateTime, Utc};
use serde::{Serialize, Serializer, ser::SerializeSeq};
use std::collections::BTreeSet;
use uuid::Uuid;

pub const VALIDATION_HOLDOUT_LEDGER_VERSION: &str = "m4-validation-exposure-history-v1";
pub const VALIDATION_HOLDOUT_SCAN_VERSION: &str = "m4-validation-history-scan-v1";
pub const VALIDATION_HOLDOUT_SCAN_V2: &str = "m4-validation-history-scan-v2";
pub const VALIDATION_HOLDOUT_PRODUCER_V2: &str = "m4-validation-holdout-encoding-v2";
const SCRATCH: usize = 65536;

/// All bytes are owned and fixed before write locks. A repository must separately check
/// the original revision, persist the complete records, and obtain the real first clock.
/// ```compile_fail
/// let _: dx::application::validation_holdout_encoding::ValidationHoldoutEncoding = serde_json::from_str("{}").unwrap();
/// ```
/// ```compile_fail
/// fn erase(e: &mut dx::application::validation_holdout_encoding::ValidationHoldoutEncoding) { e.ledger().clear(); }
/// ```
#[derive(Debug)]
pub struct ValidationHoldoutEncoding {
    protocol_id: Uuid,
    inventory: String,
    ledger: String,
    scan: String,
    ledger_hash: String,
    scan_hash: String,
    counts: [usize; 3],
    snapshot_revision: i64,
    snapshot_read_at: DateTime<Utc>,
    retained: usize,
    visits: usize,
}
impl ValidationHoldoutEncoding {
    pub fn protocol_id(&self) -> Uuid {
        self.protocol_id
    }
    pub fn inventory(&self) -> &str {
        &self.inventory
    }
    pub fn ledger(&self) -> &str {
        &self.ledger
    }
    pub fn scan(&self) -> &str {
        &self.scan
    }
    pub fn ledger_hash(&self) -> &str {
        &self.ledger_hash
    }
    pub fn scan_hash(&self) -> &str {
        &self.scan_hash
    }
    /// Sources, uses, and original child reservations, including all empty sources/uses.
    pub fn counts(&self) -> &[usize; 3] {
        &self.counts
    }
    pub fn snapshot_revision(&self) -> i64 {
        self.snapshot_revision
    }
    pub fn snapshot_read_at(&self) -> DateTime<Utc> {
        self.snapshot_read_at
    }
    pub fn retained_bytes(&self) -> usize {
        self.retained
    }
    pub fn reference_visits(&self) -> usize {
        self.visits
    }

    /// Caller counts every other still-live value. Includes both independently growable
    /// SQLx argument and protocol buffers, each allowed twice the full encoded input.
    pub fn admit_write(&self, reserved: usize) -> Result<usize> {
        write_space(reserved, self.retained)
    }
}
fn write_space(reserved: usize, output: usize) -> Result<usize> {
    space(&[reserved, output, output, output, output, output])
}

#[derive(Clone, Copy, Serialize)]
struct Identity<'a> {
    protocol_id: Uuid,
    protocol_hash: &'a str,
    scope_hash: &'a str,
}
#[derive(Serialize)]
struct LedgerUse<'a> {
    source_index: usize,
    evidence_unit: Option<usize>,
    reservation_job_id: Option<Uuid>,
    facts: &'a ValidationHoldoutUse,
    observations: &'a [ValidationObservationKey],
    unknown_reason: Option<&'a str>,
}
struct Uses<'a> {
    records: &'a [ValidationHistoryUseRecord],
    counts: [usize; 3],
}
impl Serialize for Uses<'_> {
    fn serialize<S: Serializer>(&self, serializer: S) -> std::result::Result<S::Ok, S::Error> {
        let mut seq = serializer.serialize_seq(Some(self.records.len()))?;
        for record in self.records {
            let source_index = flat_source_index(record.origin(), self.counts)
                .map_err(serde::ser::Error::custom)?;
            seq.serialize_element(&LedgerUse {
                source_index,
                evidence_unit: record.evidence_unit(),
                reservation_job_id: matches!(
                    record.origin(),
                    ValidationHistoryUseOrigin::Reservation { .. }
                )
                .then_some(record.job_id()),
                facts: record.facts(),
                observations: record.observations(),
                unknown_reason: record.unknown_reason(),
            })?;
        }
        seq.end()
    }
}
#[derive(Serialize)]
struct Child<'a> {
    source_ordinal: usize,
    kind: &'a str,
    intent_key: &'a str,
    original_reserved_at: DateTime<Utc>,
}
struct Children<'a>(&'a [ValidationReservedChild]);
impl Serialize for Children<'_> {
    fn serialize<S: Serializer>(&self, serializer: S) -> std::result::Result<S::Ok, S::Error> {
        let mut seq = serializer.serialize_seq(Some(self.0.len()))?;
        for child in self.0 {
            seq.serialize_element(&Child {
                source_ordinal: child.source_ordinal(),
                kind: child.kind(),
                intent_key: child.intent_key(),
                original_reserved_at: child.reserved_at(),
            })?;
        }
        seq.end()
    }
}
#[derive(Serialize)]
struct Ledger<'a> {
    version: &'static str,
    identity: Identity<'a>,
    inventory_hash: &'a str,
    incomplete_reasons: [&'static str; 0],
    sources: &'a [ValidationHistoryCatalogSource],
    uses: Uses<'a>,
    children: Children<'a>,
    content_hash: &'static str,
}
#[derive(Serialize)]
struct PriorLedger<'a> {
    source_index: usize,
    job_id: Uuid,
    content_hash: &'a str,
}
#[derive(Serialize)]
struct Scan<'a> {
    version: &'static str,
    producer_version: &'static str,
    producer_build_fingerprint: &'static str,
    identity: Identity<'a>,
    inventory_hash: &'a str,
    ledger_hash: &'a str,
    history_hash: &'a str,
    source_history_hash: &'a str,
    snapshot_revision: i64,
    snapshot_read_at: DateTime<Utc>,
    source_counts: &'a [usize; 3],
    use_counts: &'a [usize; 4],
    internal_scan_complete: bool,
    external_access_attested: bool,
    source_states: Vec<&'a str>,
    records: &'a [ValidationHistoryUseRecord],
    children: &'a ValidationHistoryChildren,
    child_relations: &'a [ValidationHistoryChildRelation],
    prior_ledgers: Vec<PriorLedger<'a>>,
    prior_scans: &'a [super::validation_first_record::ValidationPriorScan],
    content_hash: &'static str,
}

fn flat_source_index(origin: ValidationHistoryUseOrigin, counts: [usize; 3]) -> Result<usize> {
    use ValidationHistoryGapOrigin as G;
    use ValidationHistoryUseOrigin as O;
    let (section, index) = match origin {
        O::Research { source_index, .. }
        | O::Gap {
            origin: G::ResearchExecutionOrRead { source_index },
        } => (0, source_index),
        O::Comparison { source_index, .. }
        | O::Gap {
            origin: G::ComparisonExecutionOrRead { source_index },
        } => (1, source_index),
        O::Reservation { source_index } => (2, source_index),
        O::Gap {
            origin:
                G::UnverifiedRecordedUse {
                    reservation_index, ..
                }
                | G::RecordedIncompleteReason {
                    reservation_index, ..
                },
        } => (2, reservation_index),
    };
    if index >= counts[section] {
        return Err(conflict("validation_holdout_encoding_source_index").into());
    }
    counts[..section].iter().try_fold(index, |sum, n| {
        sum.checked_add(*n)
            .ok_or_else(|| capacity("validation_holdout_encoding_source_index").into())
    })
}

/// Only physically prepared immutable inputs may enter. `reserved` excludes the supplied
/// history and its already-accounted original scopes. Source-read budgets are not reset.
pub fn prepare_validation_holdout_encoding(
    history: &ValidationHistory,
    scopes: &ValidationRegistrationScopes,
    reserved: usize,
    previous_visits: usize,
    check: RegistrationSourceCheck<'_>,
) -> Result<ValidationHoldoutEncoding> {
    check()?;
    if history.children().protocol_id() != scopes.protocol_id()
        || history.inventory_hash() != scopes.content_hash()
        || history.scope_hash() != scopes.all_test().observation_scope_hash()
        || history.protected_observations() != scopes.all_test().observations().len()
        || !history.internal_scan_complete()
        || history.external_access_attested()
        || previous_visits < history.reference_visits().max(scopes.reference_visits())
    {
        return Err(conflict("validation_holdout_encoding_original").into());
    }
    let maximum = ValidationRules::baseline().maximum_frozen_bytes;
    let source_counts = *history.source_counts();
    let catalog = history.original().catalog();
    if catalog.len() != source_counts.iter().sum::<usize>()
        || history.uses().len() != history.use_counts().iter().sum::<usize>()
    {
        return Err(conflict("validation_holdout_encoding_counts").into());
    }
    let temporary = temporary_space(catalog.len(), history.uses().len(), source_counts[2])?;
    let base = space(&[reserved, history.retained_bytes(), temporary])?;
    let mut visits = previous_visits;
    tick(&mut visits, 0, check)?;
    let mut unique = BTreeSet::new();
    for (index, source) in catalog.iter().enumerate() {
        tick(&mut visits, 1, check)?;
        if source.source_index() != index {
            return Err(conflict("validation_holdout_encoding_catalog").into());
        }
    }
    for record in history.uses() {
        tick(
            &mut visits,
            1 + history.uses().len().checked_ilog2().unwrap_or(0) as usize,
            check,
        )?;
        let index = flat_source_index(record.origin(), source_counts)?;
        if catalog
            .get(index)
            .is_none_or(|source| source.job_id() != record.job_id())
            || !unique.insert(record.facts().evidence_hash.as_str())
        {
            return Err(conflict("validation_holdout_encoding_use").into());
        }
        for _ in record.observations() {
            tick(&mut visits, 1, check)?;
        }
    }
    drop(unique);
    let inventory_bytes = size(scopes, maximum)?;
    space(&[base, inventory_bytes, SCRATCH])?;
    let inventory = encode(scopes, inventory_bytes, check)?;
    space(&[base, inventory.capacity()])?;
    let identity = Identity {
        protocol_id: scopes.protocol_id(),
        protocol_hash: scopes.protocol_hash(),
        scope_hash: history.scope_hash(),
    };
    let children = history.children().reservations();
    for _ in children {
        tick(&mut visits, 1, check)?;
    }
    let ledger = Ledger {
        version: VALIDATION_HOLDOUT_LEDGER_VERSION,
        identity,
        inventory_hash: scopes.content_hash(),
        incomplete_reasons: [],
        sources: catalog,
        uses: Uses {
            records: history.uses(),
            counts: source_counts,
        },
        children: Children(children),
        content_hash: "",
    };
    let (ledger, ledger_hash) = seal(
        &ledger,
        VALIDATION_HOLDOUT_LEDGER_VERSION,
        space(&[base, inventory.capacity()])?,
        check,
    )?;
    let mut source_states = Vec::with_capacity(catalog.len());
    for s in history.original().research().sources() {
        tick(&mut visits, 1, check)?;
        source_states.push(s.state_at_snapshot());
    }
    for s in history.original().comparisons().sources() {
        tick(&mut visits, 1, check)?;
        source_states.push(s.state_at_snapshot());
    }
    let mut prior_ledgers = Vec::with_capacity(source_counts[2]);
    for (index, s) in history
        .original()
        .reservations()
        .reservations()
        .iter()
        .enumerate()
    {
        tick(&mut visits, 1, check)?;
        source_states.push(s.state_at_snapshot());
        prior_ledgers.push(PriorLedger {
            source_index: source_counts[0] + source_counts[1] + index,
            job_id: s.job_id(),
            content_hash: s.recorded_ledger().content()["content_hash"]
                .as_str()
                .ok_or_else(|| conflict("validation_holdout_encoding_prior_ledger"))?,
        });
    }
    for _ in history.child_relations() {
        tick(&mut visits, 1, check)?;
    }
    let evidence = Scan {
        version: VALIDATION_HOLDOUT_SCAN_V2,
        producer_version: VALIDATION_HOLDOUT_PRODUCER_V2,
        producer_build_fingerprint: crate::BUILD_FINGERPRINT,
        identity,
        inventory_hash: scopes.content_hash(),
        ledger_hash: &ledger_hash,
        history_hash: history.content_hash(),
        source_history_hash: history.original().content_hash(),
        snapshot_revision: history.snapshot_revision(),
        snapshot_read_at: history.snapshot_read_at(),
        source_counts: history.source_counts(),
        use_counts: history.use_counts(),
        internal_scan_complete: true,
        external_access_attested: false,
        source_states,
        records: history.uses(),
        children: history.children(),
        child_relations: history.child_relations(),
        prior_ledgers,
        prior_scans: history.original().prior_scans(),
        content_hash: "",
    };
    let (scan, scan_hash) = seal(
        &evidence,
        VALIDATION_HOLDOUT_SCAN_V2,
        space(&[base, inventory.capacity(), ledger.capacity()])?,
        check,
    )?;
    let retained = space(&[
        inventory.capacity(),
        ledger.capacity(),
        scan.capacity(),
        SCRATCH,
    ])?;
    space(&[base, retained])?;
    let out = ValidationHoldoutEncoding {
        protocol_id: scopes.protocol_id(),
        inventory,
        ledger,
        scan,
        ledger_hash,
        scan_hash,
        counts: [catalog.len(), history.uses().len(), children.len()],
        snapshot_revision: history.snapshot_revision(),
        snapshot_read_at: history.snapshot_read_at(),
        retained,
        visits,
    };
    // This is the minimum write reservation after releasing the borrowed history. A later
    // writer must repeat admission with its actual remaining live values before binding SQL.
    out.admit_write(reserved)?;
    check()?;
    Ok(out)
}

fn temporary_space(sources: usize, uses: usize, priors: usize) -> Result<usize> {
    let held = sources
        .checked_mul(32)
        .and_then(|n| uses.checked_mul(128).and_then(|u| n.checked_add(u)))
        .and_then(|n| priors.checked_mul(128).and_then(|p| n.checked_add(p)))
        .ok_or_else(|| capacity("validation_holdout_encoding_workspace"))?;
    space(&[held, SCRATCH])
}

/// The decoder first accounts for the whole JSON tree without allocating it. Hashing then
/// streams that canonical tree, and final output uses an exact-size, non-growing buffer.
fn seal(
    value: &impl Serialize,
    version: &str,
    reserved: usize,
    check: RegistrationSourceCheck<'_>,
) -> Result<(String, String)> {
    check()?;
    let maximum = ValidationRules::baseline().maximum_frozen_bytes;
    let bytes = size(value, maximum)?;
    super::validation_preparation_document::ValidationPreparationDocument::admit_text(
        bytes, reserved,
    )?;
    let text = encode(value, bytes, check)?;
    // This path only hashes/serializes the one canonical tree. Full document readers
    // retain their separate typed-verification admission; no caller history is released.
    let mut tree = decode::decode_single_tree(&text, reserved, check)?;
    drop(text);
    if tree.get("content_hash").and_then(|v| v.as_str()) != Some("") || tree["version"] != version {
        return Err(conflict("validation_holdout_encoding_root").into());
    }
    let held = space(&[tree_space(&tree, check)?, 256])?;
    space(&[reserved, held, SCRATCH])?;
    let root = hash(&(version, &tree), check)?;
    tree["content_hash"] = serde_json::Value::String(root.clone());
    let bytes = size(&tree, maximum)?;
    space(&[reserved, held, bytes, SCRATCH])?;
    let text = encode(&tree, bytes, check)?;
    check()?;
    Ok((text, root))
}

#[cfg(test)]
#[path = "validation_holdout_encoding_tests.rs"]
mod tests;
