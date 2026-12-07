//! The complete original recorded ledger, not certification of its claimed past uses.
//! Physical restoration is required in addition to these document invariants.
use super::{
    comparison_samples::size,
    error::Result,
    validation_observation_scope::ValidationObservationKey,
    validation_preparation_document::{array, keys, number, root, string, tree_space},
    validation_registered_sources::RegistrationSourceCheck,
    validation_registration::ValidationReservedChild,
    validation_registration_scope::tick,
    validation_research_input_history::space,
};
use crate::domain::{
    episode_contract::digest, state_inputs::conflict, validation_rules::ValidationRules,
};
use chrono::{DateTime, NaiveDate, Utc};
use serde::{Serialize, Serializer};
use serde_json::Value;
use std::collections::BTreeSet;
use uuid::Uuid;

const VERSION: &str = "m4-validation-exposure-history-v1";
pub(crate) struct LedgerContext<'a> {
    pub protocol_id: Uuid,
    pub protocol_hash: &'a str,
    pub scope_hash: &'a str,
    pub inventory_hash: &'a str,
    pub observations: &'a [ValidationObservationKey],
    pub children: &'a [ValidationReservedChild],
    pub checked_through: DateTime<Utc>,
}
pub(crate) struct LedgerHeader<'a> {
    pub content_hash: &'a str,
    pub canonical_bytes: usize,
    pub counts: [usize; 3],
}

/// Preserves every original source, receipt, use, overlap, child and unknown reason.
/// Restoring this old record does not prove its producer performed a complete scan.
/// ```compile_fail
/// let _: dx::application::validation_recorded_ledger::ValidationRecordedLedger = serde_json::from_str("{}").unwrap();
/// ```
/// ```compile_fail
/// fn erase(l: &mut dx::application::validation_recorded_ledger::ValidationRecordedLedger) { l.content()["uses"] = serde_json::json!([]); }
/// ```
#[derive(Debug)]
pub struct ValidationRecordedLedger {
    content: Value,
    retained: usize,
    visits: usize,
}
impl Serialize for ValidationRecordedLedger {
    fn serialize<S: Serializer>(&self, serializer: S) -> std::result::Result<S::Ok, S::Error> {
        self.content.serialize(serializer)
    }
}
impl ValidationRecordedLedger {
    pub fn content(&self) -> &Value {
        &self.content
    }
    pub(crate) fn retained_bytes(&self) -> usize {
        self.retained
    }
    pub(crate) fn reference_visits(&self) -> usize {
        self.visits
    }
    pub(crate) fn decode(
        text: String,
        context: LedgerContext<'_>,
        header: LedgerHeader<'_>,
        reserved: usize,
        mut visits: usize,
        check: RegistrationSourceCheck<'_>,
    ) -> Result<Self> {
        check()?;
        let content = super::validation_preparation_document::decode::decode_single_tree(
            &text, reserved, check,
        )?;
        drop(text);
        let held = tree_space(&content, check)?;
        let encoded = size(&content, ValidationRules::baseline().maximum_frozen_bytes)?;
        space(&[reserved, held, encoded, encoded, 65536])?;
        if header.canonical_bytes != encoded || content["content_hash"] != header.content_hash {
            return Err(conflict("validation_recorded_ledger_header").into());
        }
        keys(
            &content,
            &[
                "version",
                "identity",
                "inventory_hash",
                "incomplete_reasons",
                "sources",
                "uses",
                "children",
                "content_hash",
            ],
        )?;
        root(&content, VERSION, check)?;
        identity(&content["identity"])?;
        if id(&content["identity"]["protocol_id"])? != context.protocol_id
            || content["identity"]["protocol_hash"] != context.protocol_hash
            || content["identity"]["scope_hash"] != context.scope_hash
            || content["inventory_hash"] != context.inventory_hash
        {
            return Err(conflict("validation_recorded_ledger_scope").into());
        }
        let sources = array(&content["sources"])?;
        let uses = array(&content["uses"])?;
        let children = array(&content["children"])?;
        if [sources.len(), uses.len(), children.len()] != header.counts
            || sources.len() > ValidationRules::baseline().maximum_total_samples
            || uses.len() > ValidationRules::baseline().maximum_total_samples
            || children.len() != context.children.len()
        {
            return Err(conflict("validation_recorded_ledger_counts").into());
        }
        // The only additional live collections are the two uniqueness indexes.
        // Their keys are UUIDs or borrowed digests, not copied JSON trees.
        let indexes = sources
            .len()
            .checked_add(uses.len())
            .and_then(|n| n.checked_mul(128))
            .ok_or_else(|| super::history_inputs::capacity("validation_recorded_ledger_indexes"))?;
        space(&[reserved, held, encoded, encoded, indexes, 65536])?;
        let mut source_ids = BTreeSet::new();
        for (index, source) in sources.iter().enumerate() {
            tick(&mut visits, 1, check)?;
            keys(
                source,
                &[
                    "source_index",
                    "job_id",
                    "job_kind",
                    "request_hash",
                    "build_fingerprint",
                    "registered_at",
                    "publications",
                ],
            )?;
            if number(&source["source_index"])? != index
                || !source_ids.insert(id(&source["job_id"])?)
                || string(&source["job_kind"])?.trim().is_empty()
            {
                return Err(conflict("validation_recorded_ledger_source").into());
            }
            hash(&source["request_hash"])?;
            hash(&source["build_fingerprint"])?;
            let at = time(&source["registered_at"])?;
            if at > context.checked_through {
                return Err(conflict("validation_recorded_ledger_clock").into());
            }
            let mut previous = None;
            for receipt in array(&source["publications"])? {
                tick(&mut visits, 1, check)?;
                keys(receipt, &["ordinal", "generation", "committed_at"])?;
                let ordinal = number(&receipt["ordinal"])?;
                let committed = time(&receipt["committed_at"])?;
                if previous.is_some_and(|p| p >= ordinal)
                    || number(&receipt["generation"])? == 0
                    || committed < at
                    || committed > context.checked_through
                {
                    return Err(conflict("validation_recorded_ledger_receipt").into());
                }
                previous = Some(ordinal);
            }
        }
        let mut evidence = BTreeSet::new();
        for record in uses {
            tick(&mut visits, 1, check)?;
            validate_use(record, sources, &context, &mut visits, check)?;
            if !evidence.insert(string(&record["facts"]["evidence_hash"])?) {
                return Err(conflict("validation_recorded_ledger_duplicate_use").into());
            }
        }
        for (saved, original) in children.iter().zip(context.children) {
            tick(&mut visits, 1, check)?;
            keys(
                saved,
                &[
                    "source_ordinal",
                    "kind",
                    "intent_key",
                    "original_reserved_at",
                ],
            )?;
            if number(&saved["source_ordinal"])? != original.source_ordinal()
                || saved["kind"] != original.kind()
                || saved["intent_key"] != original.intent_key()
                || time(&saved["original_reserved_at"])? != original.reserved_at()
                || original.reserved_at() > context.checked_through
            {
                return Err(conflict("validation_recorded_ledger_child").into());
            }
        }
        for reason in array(&content["incomplete_reasons"])? {
            tick(&mut visits, 1, check)?;
            if string(reason)?.trim().is_empty() {
                return Err(conflict("validation_recorded_ledger_gap").into());
            }
        }
        // Text and indexes are released on return. An enclosing canonical hash
        // must admit its own second tree when it is actually created.
        let retained = space(&[held, 65536])?;
        space(&[reserved, retained])?;
        check()?;
        Ok(Self {
            content,
            retained,
            visits,
        })
    }
}
fn id(v: &Value) -> Result<Uuid> {
    string(v)?
        .parse::<Uuid>()
        .ok()
        .filter(|id| !id.is_nil())
        .ok_or_else(|| conflict("validation_recorded_ledger_id").into())
}
fn hash(v: &Value) -> Result<()> {
    if digest(string(v)?) {
        Ok(())
    } else {
        Err(conflict("validation_recorded_ledger_hash").into())
    }
}
fn time(v: &Value) -> Result<DateTime<Utc>> {
    string(v)?
        .parse()
        .map_err(|_| conflict("validation_recorded_ledger_time").into())
}
fn identity(v: &Value) -> Result<()> {
    keys(v, &["protocol_id", "protocol_hash", "scope_hash"])?;
    id(&v["protocol_id"])?;
    hash(&v["protocol_hash"])?;
    hash(&v["scope_hash"])
}
fn optional_number(v: &Value) -> Result<Option<usize>> {
    if v.is_null() {
        Ok(None)
    } else {
        number(v).map(Some)
    }
}
fn optional_id(v: &Value) -> Result<Option<Uuid>> {
    if v.is_null() {
        Ok(None)
    } else {
        id(v).map(Some)
    }
}
fn validate_use(
    record: &Value,
    sources: &[Value],
    context: &LedgerContext<'_>,
    visits: &mut usize,
    check: RegistrationSourceCheck<'_>,
) -> Result<()> {
    keys(
        record,
        &[
            "source_index",
            "evidence_unit",
            "reservation_job_id",
            "facts",
            "observations",
            "unknown_reason",
        ],
    )?;
    let facts = &record["facts"];
    keys(
        facts,
        &[
            "evidence_hash",
            "shared_observations",
            "original_stage",
            "kind",
            "used_at",
            "owner",
        ],
    )?;
    hash(&facts["evidence_hash"])?;
    let kind = string(&facts["kind"])?;
    if !matches!(
        kind,
        "visible_label"
            | "model_fit"
            | "parameter_selection"
            | "published_result"
            | "evaluation_reservation"
            | "unknown_use"
    ) || (!facts["original_stage"].is_null()
        && !matches!(
            string(&facts["original_stage"])?,
            "train" | "tune" | "calibration" | "test"
        ))
    {
        return Err(conflict("validation_recorded_ledger_use_kind").into());
    }
    let index = optional_number(&record["source_index"])?;
    let source = index
        .map(|n| {
            sources
                .get(n)
                .ok_or_else(|| conflict("validation_recorded_ledger_use_source"))
        })
        .transpose()?;
    let unit = optional_number(&record["evidence_unit"])?;
    let reservation = optional_id(&record["reservation_job_id"])?;
    if (source.is_none() && kind != "unknown_use")
        || (unit.is_some() && source.is_none())
        || (matches!(
            kind,
            "model_fit" | "parameter_selection" | "published_result"
        ) && unit.is_none())
        || (kind == "evaluation_reservation") != reservation.is_some()
        || (reservation.is_some()
            && (unit.is_some() || source.map(|s| id(&s["job_id"])).transpose()? != reservation))
    {
        return Err(conflict("validation_recorded_ledger_use_source").into());
    }
    let original_time = if let Some(source) = source {
        if let Some(unit) = unit {
            let receipts = array(&source["publications"])?;
            tick(
                visits,
                1 + receipts.len().checked_ilog2().unwrap_or(0) as usize,
                check,
            )?;
            let index = receipts
                .binary_search_by_key(&unit, |p| {
                    p["ordinal"].as_u64().unwrap_or(u64::MAX) as usize
                })
                .map_err(|_| conflict("validation_recorded_ledger_use_receipt"))?;
            Some(time(&receipts[index]["committed_at"])?)
        } else if reservation.is_none() {
            Some(time(&source["registered_at"])?)
        } else {
            None
        }
    } else {
        None
    };
    let used = if facts["used_at"].is_null() {
        None
    } else {
        Some(time(&facts["used_at"])?)
    };
    if used.is_some_and(|t| {
        t > context.checked_through || original_time.is_some_and(|original| t != original)
    }) {
        return Err(conflict("validation_recorded_ledger_use_clock").into());
    }
    let reason = if record["unknown_reason"].is_null() {
        None
    } else {
        Some(string(&record["unknown_reason"])?)
    };
    if (kind == "unknown_use" || used.is_none()) && reason.is_none_or(|s| s.trim().is_empty()) {
        return Err(conflict("validation_recorded_ledger_unknown").into());
    }
    if !facts["owner"].is_null() {
        let owner = &facts["owner"];
        keys(owner, &["identity", "child_job_id"])?;
        identity(&owner["identity"])?;
        let child = optional_id(&owner["child_job_id"])?;
        if child.is_some() && source.map(|s| id(&s["job_id"])).transpose()? != child {
            return Err(conflict("validation_recorded_ledger_owner_child").into());
        }
        if reservation.is_some()
            && (Some(id(&owner["identity"]["protocol_id"])?) != reservation || child.is_some())
        {
            return Err(conflict("validation_recorded_ledger_owner").into());
        }
    } else if reservation.is_some() {
        return Err(conflict("validation_recorded_ledger_owner").into());
    }
    let observations = array(&record["observations"])?;
    if number(&facts["shared_observations"])? != observations.len()
        || observations.len() > context.observations.len()
    {
        return Err(conflict("validation_recorded_ledger_overlap_count").into());
    }
    let mut previous = None;
    for key in observations {
        tick(
            visits,
            1 + context.observations.len().checked_ilog2().unwrap_or(0) as usize,
            check,
        )?;
        keys(key, &["session_date", "observation_id"])?;
        let date: NaiveDate = string(&key["session_date"])?
            .parse()
            .map_err(|_| conflict("validation_recorded_ledger_date"))?;
        hash(&key["observation_id"])?;
        let pair = (date, string(&key["observation_id"])?);
        if previous.is_some_and(|p| p >= pair)
            || context
                .observations
                .binary_search_by(|k| (k.session_date, k.observation_id.as_str()).cmp(&pair))
                .is_err()
        {
            return Err(conflict("validation_recorded_ledger_overlap").into());
        }
        previous = Some(pair);
    }
    Ok(())
}

#[cfg(test)]
#[path = "validation_recorded_ledger_tests.rs"]
mod tests;
