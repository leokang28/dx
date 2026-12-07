//! Complete physical job/receipt metadata in the already established history snapshot.
use super::validation_history_snapshot::{HistoryAnchor, HistorySnapshot};
use crate::{
    application::{
        comparison_samples::size,
        error::Result,
        history_inputs::capacity,
        validation_history_catalog::{
            ValidationHistoryCatalogReceipt, ValidationHistoryCatalogSource,
        },
        validation_registered_sources::RegistrationSourceCheck,
        validation_research_input_history::space,
        validation_source_history::ValidationSourceHistory,
    },
    domain::{policy::content_hash, state_inputs::conflict, validation_rules::ValidationRules},
};
use chrono::{DateTime, Utc};
use sqlx::Row;
use std::collections::BTreeMap;
use uuid::Uuid;

struct Expected<'a> {
    id: Uuid,
    kind: &'static str,
    request_hash: String,
    build: Option<&'a str>,
    registered_at: DateTime<Utc>,
    publications: Option<usize>,
}
fn expected(history: &ValidationSourceHistory, index: usize) -> Result<Expected<'_>> {
    let research = history.research();
    let comparisons = history.comparisons();
    if index < research.sources().len() {
        let s = &research.sources()[index];
        // Same complete request identity already verified by original registration restoration.
        Ok(Expected {
            id: s.job_id(),
            kind: "research_experiment",
            request_hash: s.request_hash().into(),
            build: Some(s.build_fingerprint()),
            registered_at: s.registered_at(),
            publications: Some(research.publications()[index].receipts().len()),
        })
    } else if index - research.sources().len() < comparisons.sources().len() {
        let s = &comparisons.sources()[index - research.sources().len()];
        let c = s.context();
        Ok(Expected {
            id: c.job_id,
            kind: "research_comparison",
            request_hash: content_hash(&(&c.business_hash, &s.request().retry))?,
            build: Some(&c.build_fingerprint),
            registered_at: c.registered_at,
            publications: Some(s.directory().len()),
        })
    } else {
        let s = &history.reservations().reservations()
            [index - research.sources().len() - comparisons.sources().len()];
        Ok(Expected {
            id: s.job_id(),
            kind: "research_validation",
            request_hash: s.scopes().protocol_hash().into(),
            // The original complete registration was verified in this same transaction.
            // Read its own physical build; a child's build is not the parent's identity.
            build: None,
            registered_at: s.clocks().registered_at,
            publications: None,
        })
    }
}

pub(super) async fn read(
    snapshot: &HistorySnapshot<'_>,
    history: &ValidationSourceHistory,
    anchor: &HistoryAnchor,
    check: RegistrationSourceCheck<'_>,
) -> Result<Vec<ValidationHistoryCatalogSource>> {
    check()?;
    let meter = &snapshot.meter;
    let rules = ValidationRules::baseline();
    let count = history
        .research()
        .sources()
        .len()
        .checked_add(history.comparisons().sources().len())
        .and_then(|n| n.checked_add(history.reservations().reservations().len()))
        .filter(|n| *n <= rules.maximum_total_samples)
        .ok_or_else(|| capacity("validation_history_catalog_sources"))?;
    let mut output: Vec<ValidationHistoryCatalogSource> = Vec::new();
    let mut bytes = 2usize;
    let mut tx = snapshot.tx.lock().await;
    for start in (0..count).step_by(64) {
        check()?;
        // Bounded SQL rows, expected headers, map and driver buffers. Existing output is
        // separately admitted before every query and append; no per-receipt round trips.
        let _page = meter.retain(131072)?;
        let end = (start + 64).min(count);
        let mut expected_page = Vec::new();
        for i in start..end {
            check()?;
            meter.charge(0, 1)?;
            expected_page.push(expected(history, i)?);
        }
        let ids: Vec<_> = expected_page.iter().map(|s| s.id).collect();
        let rows = {
            let _output = meter.retain(space(&[bytes, bytes, bytes])?)?;
            sqlx::query("SELECT id,kind,request_hash,build_fingerprint,created_at,checkpoint,total_units FROM m1_job WHERE id=ANY($1) ORDER BY id")
                .bind(&ids).fetch_all(&mut **tx).await?
        };
        meter.charge(rows.len() * 512, rows.len() + 1)?;
        if rows.len() != ids.len() {
            return Err(conflict("validation_history_catalog_missing_source").into());
        }
        let headers: BTreeMap<Uuid, _> = rows
            .iter()
            .map(|r| Ok((r.try_get("id")?, r)))
            .collect::<Result<_>>()?;
        let mut positions = BTreeMap::new();
        for (local, expected) in expected_page.iter().enumerate() {
            check()?;
            let row = headers
                .get(&expected.id)
                .ok_or_else(|| conflict("validation_history_catalog_missing_source"))?;
            let source = ValidationHistoryCatalogSource {
                source_index: start + local,
                job_id: row.try_get("id")?,
                job_kind: row.try_get("kind")?,
                request_hash: row.try_get("request_hash")?,
                build_fingerprint: row.try_get("build_fingerprint")?,
                registered_at: row.try_get("created_at")?,
                publications: Vec::new(),
            };
            let checkpoint = source.check_header(
                row.try_get("checkpoint")?,
                row.try_get("total_units")?,
                anchor.at,
            )?;
            if source.job_kind != expected.kind
                || source.request_hash != expected.request_hash
                || expected
                    .build
                    .is_some_and(|b| b != source.build_fingerprint)
                || source.registered_at != expected.registered_at
                || expected.publications.is_some_and(|n| n != checkpoint)
            {
                return Err(conflict("validation_history_catalog_original").into());
            }
            bytes = space(&[bytes, size(&source, rules.maximum_frozen_bytes)?, 1])?;
            space(&[meter.reserved(), bytes, bytes, bytes])?;
            positions.insert(source.job_id, (output.len(), checkpoint));
            output.push(source);
        }
        drop(headers);
        drop(rows);
        drop(expected_page);
        let mut after_id = None::<Uuid>;
        let mut after_ordinal = -1i32;
        loop {
            check()?;
            let receipts = {
                let _output = meter.retain(space(&[bytes, bytes, bytes])?)?;
                sqlx::query("SELECT job_id,ordinal,generation,committed_at FROM m1_committed_unit WHERE job_id=ANY($1) AND ($2::uuid IS NULL OR (job_id,ordinal)>($2,$3)) ORDER BY job_id,ordinal LIMIT 256")
                    .bind(&ids).bind(after_id).bind(after_ordinal).fetch_all(&mut **tx).await?
            };
            meter.charge(receipts.len() * 96, receipts.len() + 1)?;
            for row in &receipts {
                check()?;
                let id: Uuid = row.try_get("job_id")?;
                let ordinal: i32 = row.try_get("ordinal")?;
                let (position, checkpoint) = positions
                    .get(&id)
                    .ok_or_else(|| conflict("validation_history_catalog_receipt_source"))?;
                let receipt = ValidationHistoryCatalogReceipt {
                    ordinal: usize::try_from(ordinal)
                        .map_err(|_| conflict("validation_history_catalog_ordinal"))?,
                    generation: row.try_get("generation")?,
                    committed_at: row.try_get("committed_at")?,
                };
                bytes = space(&[bytes, size(&receipt, rules.maximum_frozen_bytes)?, 1])?;
                space(&[meter.reserved(), bytes, bytes, bytes])?;
                output[*position].append(receipt, *checkpoint, anchor.at)?;
                after_id = Some(id);
                after_ordinal = ordinal;
            }
            if receipts.len() < 256 {
                break;
            }
        }
        for (position, checkpoint) in positions.values() {
            check()?;
            meter.charge(0, 1)?;
            output[*position].finish(*checkpoint)?;
        }
    }
    check()?;
    let bytes = size(&output, rules.maximum_frozen_bytes)?;
    space(&[meter.reserved(), bytes, bytes, bytes])?;
    Ok(output)
}
