//! Verify actual receipt metadata against the immutable manifest/page-hash inventory.
//! Raw source bodies are not mirrored or claimed to be recoverable from their hashes.
use super::{history_runs::typed, research_candidates::charge};
use crate::{
    application::{error::Result, history_inputs::conflict},
    domain::{
        direct_inputs::{InputPlan, InputScope, UnitMetadata},
        episode_contract::digest,
        policy::content_hash,
        time::validate_timestamp,
    },
};
use chrono::{DateTime, Utc};
use sqlx::{Postgres, Row, Transaction};
use std::collections::BTreeMap;
use uuid::Uuid;

pub(super) struct ResearchReceipts {
    pub plan: InputPlan,
    pub units: BTreeMap<Uuid, UnitMetadata>,
    pub latest_market: Option<DateTime<Utc>>,
}

pub(super) async fn receipts(
    tx: &mut Transaction<'_, Postgres>,
    id: Uuid,
    expected_hash: &str,
    remaining: &mut usize,
) -> Result<ResearchReceipts> {
    let meta = sqlx::query("SELECT expected_units,content_hash,request_hash,octet_length(plan::text)::bigint AS bytes FROM direct_input_manifest WHERE id=$1 AND sealed")
        .bind(id).fetch_optional(&mut **tx).await?.ok_or_else(|| conflict("research_receipt_manifest"))?;
    charge(remaining, meta.try_get("bytes")?, 256 * 1024)?;
    let plan: InputPlan = typed(
        sqlx::query_scalar("SELECT plan FROM direct_input_manifest WHERE id=$1 AND sealed")
            .bind(id)
            .fetch_one(&mut **tx)
            .await?,
    )?;
    plan.validate()?;
    if meta.try_get::<String, _>("content_hash")? != expected_hash
        || meta.try_get::<String, _>("request_hash")? != content_hash(&plan)?
        || usize::try_from(meta.try_get::<i32, _>("expected_units")?).ok() != Some(plan.units.len())
    {
        return Err(conflict("research_receipt_manifest").into());
    }
    let sizes = sqlx::query("SELECT u.id,u.ordinal,octet_length(u.metadata::text)::bigint AS bytes,u.metadata->'scope' IS NOT DISTINCT FROM s.scope AS same_slot FROM direct_input_unit u JOIN direct_input_slot s ON s.manifest_id=u.manifest_id AND s.ordinal=u.ordinal WHERE u.manifest_id=$1 AND u.state='sealed' ORDER BY u.ordinal LIMIT 257")
        .bind(id).fetch_all(&mut **tx).await?;
    if sizes.len() != plan.units.len() {
        return Err(conflict("research_receipt_units").into());
    }
    for (ordinal, row) in sizes.iter().enumerate() {
        if row.try_get::<i32, _>("ordinal")? != ordinal as i32
            || !row.try_get::<bool, _>("same_slot")?
        {
            return Err(conflict("research_receipt_units").into());
        }
        charge(remaining, row.try_get("bytes")?, 256 * 1024)?;
    }
    let rows = sqlx::query("SELECT id,ordinal,metadata,content_hash,scanned,accepted,rejected FROM direct_input_unit WHERE manifest_id=$1 AND state='sealed' ORDER BY ordinal LIMIT 257")
        .bind(id).fetch_all(&mut **tx).await?;
    if rows.len() != sizes.len() {
        return Err(conflict("research_receipt_units").into());
    }
    let mut hashes = Vec::new();
    let mut units = BTreeMap::new();
    let mut latest_market = None;
    for (ordinal, row) in rows.into_iter().enumerate() {
        let unit: Uuid = row.try_get("id")?;
        let metadata: UnitMetadata = typed(row.try_get("metadata")?)?;
        metadata.scope.validate()?;
        validate_timestamp(metadata.started_at, "research_receipt_started")?;
        validate_timestamp(metadata.first_read_at, "research_receipt_first_read")?;
        if unit != sizes[ordinal].try_get::<Uuid, _>("id")?
            || row.try_get::<i32, _>("ordinal")? != ordinal as i32
            || metadata.scope != plan.units[ordinal]
            || metadata.first_read_at < metadata.started_at
            || metadata.scanned > 100_000
            || metadata.accepted.checked_add(metadata.rejected) != Some(metadata.scanned)
            || usize::try_from(row.try_get::<i32, _>("scanned")?).ok() != Some(metadata.scanned)
            || usize::try_from(row.try_get::<i32, _>("accepted")?).ok() != Some(metadata.accepted)
            || usize::try_from(row.try_get::<i32, _>("rejected")?).ok() != Some(metadata.rejected)
            || !digest(&metadata.source_scan_hash)
        {
            return Err(conflict("research_receipt_unit_metadata").into());
        }
        let (projection, parser) = match &metadata.scope {
            InputScope::Market(_) => ("stock-daily-text-bits-v1", "stock-daily-final-row-v2"),
            InputScope::News(_) => (
                crate::domain::news_input::PROJECTION,
                crate::domain::news_input::PARSER,
            ),
        };
        if metadata.projection_version != projection || metadata.parser_version != parser {
            return Err(conflict("research_receipt_parser").into());
        }
        let pages = sqlx::query("SELECT page_index,member_count,content_hash FROM direct_input_page WHERE unit_id=$1 ORDER BY page_index LIMIT 99")
            .bind(unit).fetch_all(&mut **tx).await?;
        if pages.len() != metadata.scanned.div_ceil(1024) {
            return Err(conflict("research_receipt_pages").into());
        }
        let mut page_hashes = Vec::new();
        for (page, record) in pages.into_iter().enumerate() {
            let hash: String = record.try_get("content_hash")?;
            if record.try_get::<i32, _>("page_index")? != page as i32
                || usize::try_from(record.try_get::<i32, _>("member_count")?).ok()
                    != Some((metadata.scanned - page * 1024).min(1024))
                || !digest(&hash)
            {
                return Err(conflict("research_receipt_pages").into());
            }
            page_hashes.push(hash);
        }
        let hash = content_hash(&(&metadata, page_hashes))?;
        if hash != row.try_get::<String, _>("content_hash")? {
            return Err(conflict("research_receipt_unit_hash").into());
        }
        hashes.push(hash);
        if matches!(metadata.scope, InputScope::Market(_)) {
            latest_market = Some(
                latest_market.map_or(metadata.first_read_at, |at: DateTime<Utc>| {
                    at.max(metadata.first_read_at)
                }),
            );
        }
        units.insert(unit, metadata);
    }
    if content_hash(&(&plan, hashes))? != expected_hash {
        return Err(conflict("research_receipt_manifest_hash").into());
    }
    Ok(ResearchReceipts {
        plan,
        units,
        latest_market,
    })
}
