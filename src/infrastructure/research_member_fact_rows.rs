//! Bounded actual M2 rows selected by the original member themes.
use super::{history_runs::typed, research_candidates::charge, research_market::retain};
use crate::{
    application::{error::Result, history_inputs::conflict},
    domain::{
        member_result::{MemberLinkRef, MemberObservationRef},
        policy::content_hash,
        theme_result::{ThemeLinkRow, ThemeObservationRow, ThemeRun, ThemeRunRequest},
    },
};
use sqlx::{Postgres, Row, Transaction};
use std::collections::{BTreeMap, BTreeSet};

pub(super) struct SelectedRows {
    pub themes: BTreeSet<String>,
    pub observations: BTreeMap<String, MemberObservationRef>,
    pub links: BTreeMap<String, MemberLinkRef>,
}

pub(super) async fn observations(
    tx: &mut Transaction<'_, Postgres>,
    run: &ThemeRun,
    selected: &SelectedRows,
    remaining: &mut usize,
    retained: &mut usize,
) -> Result<Vec<ThemeObservationRow>> {
    let ids: Vec<_> = selected.observations.keys().cloned().collect();
    let mut out = Vec::new();
    for page in ids.chunks(128) {
        let sizes: Vec<i64> = sqlx::query_scalar("SELECT octet_length(content::text)::bigint FROM theme_observation WHERE run_id=$1 AND id=ANY($2) ORDER BY id")
            .bind(run.id).bind(page).fetch_all(&mut **tx).await?;
        if sizes.len() != page.len() {
            return Err(conflict("research_member_fact_observations").into());
        }
        for bytes in sizes {
            charge(remaining, bytes, 16384)?;
        }
        let rows = sqlx::query("SELECT id,theme_id,content,content_hash FROM theme_observation WHERE run_id=$1 AND id=ANY($2) ORDER BY id")
            .bind(run.id).bind(page).fetch_all(&mut **tx).await?;
        if rows.len() != page.len() {
            return Err(conflict("research_member_fact_observations").into());
        }
        for (row, id) in rows.into_iter().zip(page) {
            let value = ThemeObservationRow {
                id: row.try_get("id")?,
                theme_id: row.try_get("theme_id")?,
                content: typed(row.try_get("content")?)?,
            };
            value.validate()?;
            let hash = content_hash(&value.content)?;
            if value.id != *id
                || !selected.themes.contains(&value.theme_id)
                || hash != selected.observations[id].source_hash
                || hash != row.try_get::<String, _>("content_hash")?
            {
                return Err(conflict("research_member_fact_observations").into());
            }
            retain(&value, retained)?;
            out.push(value);
        }
    }
    Ok(out)
}

pub(super) async fn links(
    tx: &mut Transaction<'_, Postgres>,
    run: &ThemeRun,
    request: &ThemeRunRequest,
    selected: &SelectedRows,
    observations: &[ThemeObservationRow],
    budgets: (&mut usize, &mut usize),
) -> Result<Vec<ThemeLinkRow>> {
    let (remaining, retained) = budgets;
    let by_id: BTreeMap<_, _> = observations.iter().map(|o| (&o.id, o)).collect();
    let ids: Vec<_> = selected.links.keys().cloned().collect();
    let mut out = Vec::new();
    for page in ids.chunks(128) {
        let sizes: Vec<i64> = sqlx::query_scalar("SELECT octet_length(to_jsonb(l)::text)::bigint FROM theme_link l WHERE run_id=$1 AND id=ANY($2) ORDER BY id")
            .bind(run.id).bind(page).fetch_all(&mut **tx).await?;
        if sizes.len() != page.len() {
            return Err(conflict("research_member_fact_links").into());
        }
        for bytes in sizes {
            charge(remaining, bytes, 32768)?;
        }
        let rows: Vec<serde_json::Value> = sqlx::query_scalar(
            "SELECT to_jsonb(l) FROM theme_link l WHERE run_id=$1 AND id=ANY($2) ORDER BY id",
        )
        .bind(run.id)
        .bind(page)
        .fetch_all(&mut **tx)
        .await?;
        if rows.len() != page.len() {
            return Err(conflict("research_member_fact_links").into());
        }
        for (row, id) in rows.into_iter().zip(page) {
            let value = ThemeLinkRow {
                id: typed(row["id"].clone())?,
                observation_id: typed(row["observation_id"].clone())?,
                theme_id: typed(row["theme_id"].clone())?,
                evidence: typed(row["content"].clone())?,
            };
            let original = &selected.links[id];
            let hash = content_hash(&value.evidence)?;
            if value.id != *id
                || value.observation_id != original.observation_id
                || value.evidence.security_id != original.security_id
                || hash != original.source_hash
                || hash != typed::<String>(row["content_hash"].clone())?
                || !selected.themes.contains(&value.theme_id)
            {
                return Err(conflict("research_member_fact_links").into());
            }
            value.validate_observation(
                by_id
                    .get(&value.observation_id)
                    .ok_or_else(|| conflict("research_member_fact_links"))?,
            )?;
            value
                .evidence
                .validate_context(run.report_id, request.dataset_id())?;
            if !value
                .evidence
                .visible_at(run.context.as_of, run.context.mode)?
            {
                return Err(conflict("research_member_fact_visibility").into());
            }
            super::research_links::verify_columns(&row, &value)?;
            retain(&value, retained)?;
            out.push(value);
        }
    }
    Ok(out)
}
