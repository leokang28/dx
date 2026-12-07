//! Complete original scan data. Physical restoration and first-use authority are separate.
use super::{
    comparison_samples::size,
    comparison_summary_preparation::budget,
    error::Result,
    validation_history_children::ValidationHistoryChildren,
    validation_holdout_encoding::{
        VALIDATION_HOLDOUT_PRODUCER_V2, VALIDATION_HOLDOUT_SCAN_V2, VALIDATION_HOLDOUT_SCAN_VERSION,
    },
    validation_preparation_document::{array, decode, keys, number, root, string, tree_space},
    validation_preparation_encoding::encode,
    validation_recorded_ledger::ValidationRecordedLedger,
    validation_registered_sources::RegistrationSourceCheck,
    validation_registration_scope::tick,
    validation_research_input_history::space,
};
use crate::domain::{
    episode_contract::digest, state_inputs::conflict, validation_rules::ValidationRules,
};
use chrono::{DateTime, Utc};
use serde::{Serialize, Serializer};
use serde_json::Value;
use std::collections::BTreeMap;
use uuid::Uuid;
#[path = "validation_scan_document_children.rs"]
mod children;
#[path = "validation_scan_document_records.rs"]
mod records;
#[path = "validation_scan_document_references.rs"]
mod references;

pub const VALIDATION_SCAN_STORAGE_VERSION: &str = "m4-validation-history-scan-storage-v1";
const PRODUCER: &str = "m4-validation-holdout-encoding-v1";
const SCRATCH: usize = 65536;

/// Original storage claims, not a way to certify a database commit from arbitrary JSON.
pub struct ValidationScanDocumentIdentity<'a> {
    pub storage_version: &'a str,
    pub content_hash: &'a str,
    pub canonical_bytes: usize,
    pub producer_version: &'a str,
    pub producer_build_fingerprint: &'a str,
    pub snapshot_revision: i64,
    pub snapshot_read_at: DateTime<Utc>,
    pub recorded_at: DateTime<Utc>,
    pub first_evaluation_at: DateTime<Utc>,
}
/// Complete prior original bodies in their original catalog order, never merely their hashes.
pub struct ValidationScanPrior<'a> {
    pub ledger: &'a ValidationRecordedLedger,
    pub first_evaluation_at: DateTime<Utc>,
}
pub struct ValidationScanDocumentContext<'a> {
    pub ledger: &'a ValidationRecordedLedger,
    pub children: &'a ValidationHistoryChildren,
    pub prior: &'a [ValidationScanPrior<'a>],
}

/// Keeps every original diagnostic and clock. This is document integrity only.
/// ```compile_fail
/// let _: dx::application::validation_scan_document::ValidationScanDocument = serde_json::from_str("{}").unwrap();
/// ```
/// ```compile_fail
/// fn erase(d: &mut dx::application::validation_scan_document::ValidationScanDocument) { d.content()["records"] = serde_json::json!([]); }
/// ```
#[derive(Debug)]
pub struct ValidationScanDocument {
    content: Value,
    retained: usize,
    visits: usize,
}
impl Serialize for ValidationScanDocument {
    fn serialize<S: Serializer>(&self, serializer: S) -> std::result::Result<S::Ok, S::Error> {
        self.content.serialize(serializer)
    }
}
impl ValidationScanDocument {
    pub fn content(&self) -> &Value {
        &self.content
    }
    pub fn retained_bytes(&self) -> usize {
        self.retained
    }
    pub fn reference_visits(&self) -> usize {
        self.visits
    }

    /// `reserved` excludes the borrowed ledger/children/prior ledgers: those are charged
    /// here. All previous visits and the caller's deadline/cancellation remain in force.
    pub fn decode(
        text: String,
        identity: ValidationScanDocumentIdentity<'_>,
        context: ValidationScanDocumentContext<'_>,
        reserved: usize,
        mut visits: usize,
        check: RegistrationSourceCheck<'_>,
    ) -> Result<Self> {
        check()?;
        tick(&mut visits, 0, check)?;
        let mut held = space(&[
            reserved,
            context.ledger.retained_bytes(),
            context.children.retained_bytes(),
            SCRATCH,
        ])?;
        budget(
            ValidationRules::baseline().maximum_total_samples,
            &[context.prior.len()],
        )?;
        let mut previous = context
            .ledger
            .reference_visits()
            .max(context.children.reference_visits());
        for old in context.prior {
            check()?;
            held = space(&[held, old.ledger.retained_bytes(), 128])?;
            previous = previous.max(old.ledger.reference_visits());
        }
        if visits < previous {
            return Err(conflict("validation_scan_document_prefix").into());
        }
        let input_bytes = text.len();
        let content = decode::decode_single_tree(&text, held, check)?;
        drop(text);
        let tree = tree_space(&content, check)?;
        let canonical = size(&content, ValidationRules::baseline().maximum_frozen_bytes)?;
        // All original fields and the canonical root are checked by reference. No
        // whole typed/normalized tree is created; child comparison is admitted below.
        let working = space(&[held, tree, canonical, canonical, SCRATCH])?;
        let version = string(&content["version"])?;
        let v2 = version == VALIDATION_HOLDOUT_SCAN_V2;
        let mut fields = vec![
            "version",
            "producer_version",
            "producer_build_fingerprint",
            "identity",
            "inventory_hash",
            "ledger_hash",
            "history_hash",
            "source_history_hash",
            "snapshot_revision",
            "snapshot_read_at",
            "source_counts",
            "use_counts",
            "internal_scan_complete",
            "external_access_attested",
            "source_states",
            "records",
            "children",
            "child_relations",
            "prior_ledgers",
            "content_hash",
        ];
        if v2 {
            fields.push("prior_scans");
        }
        keys(&content, &fields)?;
        let producer = if v2 {
            VALIDATION_HOLDOUT_PRODUCER_V2
        } else {
            PRODUCER
        };
        root(
            &content,
            if v2 {
                VALIDATION_HOLDOUT_SCAN_V2
            } else {
                VALIDATION_HOLDOUT_SCAN_VERSION
            },
            check,
        )?;
        if identity.storage_version != VALIDATION_SCAN_STORAGE_VERSION
            || identity.producer_version != producer
            || content["producer_version"] != producer
            || !digest(identity.producer_build_fingerprint)
            || content["producer_build_fingerprint"] != identity.producer_build_fingerprint
            || content["content_hash"] != identity.content_hash
            || canonical != identity.canonical_bytes
            || identity.snapshot_revision < 0
            || content["snapshot_revision"].as_i64() != Some(identity.snapshot_revision)
            || time(&content["snapshot_read_at"])? != identity.snapshot_read_at
            || identity.snapshot_read_at > identity.recorded_at
            || identity.recorded_at > identity.first_evaluation_at
            || content["internal_scan_complete"] != true
            || content["external_access_attested"] != false
        {
            return Err(conflict("validation_scan_document_identity").into());
        }
        for field in ["history_hash", "source_history_hash"] {
            hash(&content[field])?;
        }
        let ledger = context.ledger.content();
        if content["identity"] != ledger["identity"]
            || content["inventory_hash"] != ledger["inventory_hash"]
            || content["ledger_hash"] != ledger["content_hash"]
            || !array(&ledger["incomplete_reasons"])?.is_empty()
            || id(&ledger["identity"]["protocol_id"])? != context.children.protocol_id()
        {
            return Err(conflict("validation_scan_document_ledger").into());
        }
        let source_counts = counts::<3>(&content["source_counts"])?;
        let use_counts = counts::<4>(&content["use_counts"])?;
        let sources = array(&ledger["sources"])?;
        let states = array(&content["source_states"])?;
        if source_counts.iter().sum::<usize>() != sources.len() || states.len() != sources.len() {
            return Err(conflict("validation_scan_document_sources").into());
        }
        let index_bytes = budget(
            ValidationRules::baseline().maximum_frozen_bytes,
            &[sources.len().saturating_mul(128)],
        )?;
        space(&[working, index_bytes])?;
        let mut index = BTreeMap::new();
        let mut previous_id = None;
        for (n, (source, state)) in sources.iter().zip(states).enumerate() {
            tick(
                &mut visits,
                1 + sources.len().checked_ilog2().unwrap_or(0) as usize,
                check,
            )?;
            let section = if n < source_counts[0] {
                0
            } else if n < source_counts[0] + source_counts[1] {
                1
            } else {
                2
            };
            let source_id = id(&source["job_id"])?;
            if source["job_kind"]
                != [
                    "research_experiment",
                    "research_comparison",
                    "research_validation",
                ][section]
                || !matches!(
                    string(state)?,
                    "queued" | "running" | "retry_wait" | "succeeded" | "failed" | "cancelled"
                )
                || previous_id.is_some_and(|(s, p)| s == section && p >= source_id)
                || index.insert(source_id, n).is_some()
                || time(&source["registered_at"])? > identity.snapshot_read_at
            {
                return Err(conflict("validation_scan_document_sources").into());
            }
            for receipt in array(&source["publications"])? {
                tick(&mut visits, 1, check)?;
                if time(&receipt["committed_at"])? > identity.snapshot_read_at {
                    return Err(conflict("validation_scan_document_clock").into());
                }
            }
            previous_id = Some((section, source_id));
        }
        children::verify_prior(
            &content,
            &context,
            source_counts,
            identity.snapshot_read_at,
            &mut visits,
            check,
        )?;
        records::verify(
            &content,
            &context,
            source_counts,
            use_counts,
            identity.snapshot_read_at,
            &mut visits,
            check,
        )?;
        if v2 {
            references::verify(&content, &context, &identity, &mut visits, check)?;
        }
        // Compare the entire original declaration, including nested selections. The bounded
        // decoder admits its JSON tree before allocation; the existing scan tree stays charged.
        let child_bytes = size(
            context.children,
            ValidationRules::baseline().maximum_frozen_bytes,
        )?;
        let child_held = space(&[working, index_bytes, child_bytes, child_bytes])?;
        let child_text = encode(context.children, child_bytes, check)?;
        let expected_children = decode::decode_single_tree(&child_text, child_held, check)?;
        if content["children"] != expected_children {
            return Err(conflict("validation_scan_document_children").into());
        }
        // A zero-child retrospective parent still must belong to this original ledger
        // and exist by the scan cutoff. No relation row can supply this check for it.
        if content["children"]["protocol_hash"] != content["identity"]["protocol_hash"]
            || content["children"]["inventory_hash"] != content["inventory_hash"]
            || time(&content["children"]["registered_at"])? > identity.snapshot_read_at
        {
            return Err(conflict("validation_scan_document_parent").into());
        }
        drop((child_text, expected_children));
        children::verify_relations(
            &content,
            &context,
            &index,
            identity.snapshot_read_at,
            &mut visits,
            check,
        )?;
        let retained = space(&[tree, input_bytes, input_bytes, SCRATCH])?;
        space(&[held, retained])?;
        check()?;
        Ok(Self {
            content,
            retained,
            visits,
        })
    }
}
fn counts<const N: usize>(v: &Value) -> Result<[usize; N]> {
    let values = array(v)?;
    if values.len() != N {
        return Err(conflict("validation_scan_document_counts").into());
    }
    let mut out = [0; N];
    for (target, v) in out.iter_mut().zip(values) {
        *target = number(v)?;
    }
    budget(ValidationRules::baseline().maximum_total_samples, &out)?;
    Ok(out)
}
fn id(v: &Value) -> Result<Uuid> {
    string(v)?
        .parse::<Uuid>()
        .ok()
        .filter(|v| !v.is_nil())
        .ok_or_else(|| conflict("validation_scan_document_id").into())
}
fn time(v: &Value) -> Result<DateTime<Utc>> {
    string(v)?
        .parse()
        .map_err(|_| conflict("validation_scan_document_time").into())
}
fn optional_time(v: &Value) -> Result<Option<DateTime<Utc>>> {
    if v.is_null() {
        Ok(None)
    } else {
        time(v).map(Some)
    }
}
fn hash(v: &Value) -> Result<()> {
    if digest(string(v)?) {
        Ok(())
    } else {
        Err(conflict("validation_scan_document_hash").into())
    }
}
fn optional_count(v: &Value) -> Result<Option<usize>> {
    if v.is_null() {
        Ok(None)
    } else {
        number(v).map(Some)
    }
}
#[cfg(test)]
#[path = "validation_scan_document_tests.rs"]
mod tests;
