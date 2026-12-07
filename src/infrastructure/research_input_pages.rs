//! Bounded physical input pages, shared by news and complete daily market rosters.
use super::{history_runs::typed, research_candidates::charge};
use crate::{
    application::{error::Result, history_inputs::conflict},
    domain::{
        direct_inputs::{InputKey, InputMember, UnitMetadata},
        error::DomainError,
        policy::content_hash,
    },
};
use sqlx::{Postgres, Row, Transaction};
use uuid::Uuid;

/// The caller supplies metadata already bound to the immutable receipt root.
/// Only one original page is retained; callback values have passed that page's proof.
pub(super) async fn visit_unit(
    tx: &mut Transaction<'_, Postgres>,
    unit: Uuid,
    metadata: &UnitMetadata,
    remaining: &mut usize,
    field: &str,
    mut visit: impl FnMut(usize, InputMember) -> Result<()>,
) -> Result<()> {
    let pages = sqlx::query("SELECT page_index,content_hash FROM direct_input_page WHERE unit_id=$1 ORDER BY page_index LIMIT 99")
        .bind(unit).fetch_all(&mut **tx).await?;
    if pages.len() != metadata.scanned.div_ceil(1024) {
        return Err(conflict(field).into());
    }
    let mut previous = None;
    let mut accepted = 0;
    for (index, page) in pages.into_iter().enumerate() {
        if page.try_get::<i32, _>("page_index")? != index as i32 {
            return Err(conflict(field).into());
        }
        let sizes = sqlx::query("SELECT m.ordinal,(256+octet_length(m.source_key::text)+coalesce(octet_length(r.error_code),0)+coalesce(octet_length(r.field),0)+coalesce(octet_length(r.reason),0))::bigint AS bytes FROM direct_input_member m LEFT JOIN direct_input_rejection r ON r.unit_id=m.unit_id AND r.ordinal=m.ordinal WHERE m.unit_id=$1 AND m.page_index=$2 ORDER BY m.ordinal LIMIT 1025")
            .bind(unit).bind(index as i32).fetch_all(&mut **tx).await?;
        if sizes.len() != (metadata.scanned - index * 1024).min(1024) {
            return Err(conflict(field).into());
        }
        for size in &sizes {
            charge(remaining, size.try_get("bytes")?, 8192)?;
        }
        let rows = sqlx::query("SELECT m.ordinal,m.source_key,m.key_hash,m.source_content_hash,m.accepted,r.error_code,r.field,r.reason FROM direct_input_member m LEFT JOIN direct_input_rejection r ON r.unit_id=m.unit_id AND r.ordinal=m.ordinal WHERE m.unit_id=$1 AND m.page_index=$2 ORDER BY m.ordinal LIMIT 1025")
            .bind(unit).bind(index as i32).fetch_all(&mut **tx).await?;
        if rows.len() != sizes.len() {
            return Err(conflict(field).into());
        }
        let mut members = Vec::new();
        for (position, row) in rows.into_iter().enumerate() {
            let key: InputKey = typed(row.try_get("source_key")?)?;
            let valid: bool = row.try_get("accepted")?;
            let code: Option<String> = row.try_get("error_code")?;
            let error_field: Option<String> = row.try_get("field")?;
            let reason: Option<String> = row.try_get("reason")?;
            if row.try_get::<i32, _>("ordinal")? != (index * 1024 + position) as i32
                || row.try_get::<String, _>("key_hash")? != content_hash(&key)?
                || previous.as_ref().is_some_and(|last| last >= &key)
                || (valid && (code.is_some() || error_field.is_some() || reason.is_some()))
            {
                return Err(conflict(field).into());
            }
            previous = Some(key.clone());
            let rejection = if valid {
                accepted += 1;
                None
            } else {
                Some(DomainError {
                    code: code.ok_or_else(|| conflict(field))?,
                    field: error_field.ok_or_else(|| conflict(field))?,
                    reason: reason.ok_or_else(|| conflict(field))?,
                })
            };
            let member = InputMember {
                key,
                source_content_hash: row.try_get("source_content_hash")?,
                rejection,
            };
            member.validate(&metadata.scope)?;
            members.push(member);
        }
        if content_hash(&members)? != page.try_get::<String, _>("content_hash")? {
            return Err(conflict(field).into());
        }
        for (position, member) in members.into_iter().enumerate() {
            visit(index * 1024 + position, member)?;
        }
    }
    if accepted != metadata.accepted {
        return Err(conflict(field).into());
    }
    Ok(())
}
