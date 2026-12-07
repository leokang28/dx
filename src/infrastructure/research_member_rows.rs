//! Verify physical M2 member rows against their original source identities, in bounded pages.
use super::{history_runs::typed, research_candidates::charge};
use crate::{
    application::{
        error::Result,
        history_inputs::{capacity, conflict},
    },
    domain::{
        member_result::{
            FrozenSecurity, MemberLinkRef, MemberObservationRef, MemberRows, MemberRun,
        },
        member_state::{MemberRole, MemberState},
        policy::content_hash,
        state_inputs::bounded_encoding,
        theme_result::{ThemeLinkRow, ThemeObservationRow},
    },
};
use sqlx::{Postgres, Row, Transaction};
use std::collections::BTreeMap;
use uuid::Uuid;

pub(super) struct Budget<'a> {
    pub source: &'a mut usize,
    pub retained: usize,
    pub references: usize,
}
impl Budget<'_> {
    pub fn body(&mut self, bytes: i64, limit: usize, retain: bool) -> Result<()> {
        charge(self.source, bytes, limit)?;
        if retain {
            charge(&mut self.retained, bytes, limit)?;
        }
        Ok(())
    }
    pub fn references(&mut self, count: usize) -> Result<()> {
        self.references = self
            .references
            .checked_sub(count)
            .ok_or_else(|| capacity("research_member_references"))?;
        Ok(())
    }
}

async fn observations(
    tx: &mut Transaction<'_, Postgres>,
    run: &MemberRun,
    budget: &mut Budget<'_>,
) -> Result<Vec<MemberObservationRef>> {
    let mut out = Vec::new();
    let mut after = String::new();
    loop {
        let page=sqlx::query("SELECT r.observation_id,r.evidence_run_id,r.theme_id,octet_length(o.content::text)::bigint AS bytes FROM member_source_observation r LEFT JOIN theme_observation o ON o.run_id=r.evidence_run_id AND o.id=r.observation_id WHERE r.run_id=$1 AND r.observation_id>$2 ORDER BY r.observation_id LIMIT 128")
            .bind(run.id).bind(&after).fetch_all(&mut **tx).await?;
        if page.is_empty() {
            break;
        }
        if out.len() + page.len() > run.expected_observations {
            return Err(conflict("research_member_observations").into());
        }
        let mut ids = Vec::new();
        for row in &page {
            if row.try_get::<Uuid, _>("evidence_run_id")? != run.evidence_run_id
                || row.try_get::<String, _>("theme_id")? != run.theme_id
            {
                return Err(conflict("research_member_observations").into());
            }
            budget.body(
                row.try_get::<Option<i64>, _>("bytes")?
                    .ok_or_else(|| conflict("research_member_observation_source"))?,
                16384,
                false,
            )?;
            budget.body(256, 256, true)?;
            ids.push(row.try_get::<String, _>("observation_id")?);
        }
        let rows=sqlx::query("SELECT id,theme_id,content,content_hash FROM theme_observation WHERE run_id=$1 AND id=ANY($2) ORDER BY id")
            .bind(run.evidence_run_id).bind(&ids).fetch_all(&mut **tx).await?;
        if rows.len() != ids.len() {
            return Err(conflict("research_member_observations").into());
        }
        for (row, id) in rows.into_iter().zip(ids) {
            let value = ThemeObservationRow {
                id: row.try_get("id")?,
                theme_id: row.try_get("theme_id")?,
                content: typed(row.try_get("content")?)?,
            };
            value.validate()?;
            let hash: String = row.try_get("content_hash")?;
            if value.id != id
                || value.theme_id != run.theme_id
                || value.content.origin() != &run.frozen_context.origin
                || content_hash(&value.content)? != hash
            {
                return Err(conflict("research_member_observation_source").into());
            }
            after = id.clone();
            out.push(MemberObservationRef {
                observation_id: id,
                source_hash: hash,
            });
        }
    }
    let source_count: i64 = sqlx::query_scalar(
        "SELECT count(*) FROM theme_observation WHERE run_id=$1 AND theme_id=$2",
    )
    .bind(run.evidence_run_id)
    .bind(&run.theme_id)
    .fetch_one(&mut **tx)
    .await?;
    if out.len() != run.expected_observations || source_count as usize != out.len() {
        return Err(conflict("research_member_observations").into());
    }
    Ok(out)
}

async fn links(
    tx: &mut Transaction<'_, Postgres>,
    run: &MemberRun,
    observations: &[MemberObservationRef],
    budget: &mut Budget<'_>,
) -> Result<Vec<MemberLinkRef>> {
    let by_id: BTreeMap<_, _> = observations
        .iter()
        .map(|o| (&o.observation_id, &o.source_hash))
        .collect();
    let mut out = Vec::new();
    let mut after = String::new();
    loop {
        let page=sqlx::query("SELECT r.link_id,r.observation_id,r.security_id,r.evidence_run_id,octet_length(l.content::text)::bigint AS bytes FROM member_discovery_link r LEFT JOIN theme_link l ON l.run_id=r.evidence_run_id AND l.id=r.link_id WHERE r.run_id=$1 AND r.link_id>$2 ORDER BY r.link_id LIMIT 128")
            .bind(run.id).bind(&after).fetch_all(&mut **tx).await?;
        if page.is_empty() {
            break;
        }
        if out.len() + page.len() > run.expected_links {
            return Err(conflict("research_member_links").into());
        }
        let mut ids = Vec::new();
        for row in &page {
            if row.try_get::<Uuid, _>("evidence_run_id")? != run.evidence_run_id {
                return Err(conflict("research_member_links").into());
            }
            budget.body(
                row.try_get::<Option<i64>, _>("bytes")?
                    .ok_or_else(|| conflict("research_member_link_source"))?,
                16384,
                false,
            )?;
            budget.body(320, 320, true)?;
            ids.push(row.try_get::<String, _>("link_id")?);
        }
        let rows=sqlx::query("SELECT id,observation_id,theme_id,security_id,content,content_hash FROM theme_link WHERE run_id=$1 AND id=ANY($2) ORDER BY id")
            .bind(run.evidence_run_id).bind(ids).fetch_all(&mut **tx).await?;
        if rows.len() != page.len() {
            return Err(conflict("research_member_links").into());
        }
        for (row, physical) in rows.into_iter().zip(page) {
            let value = ThemeLinkRow {
                id: row.try_get("id")?,
                observation_id: row.try_get("observation_id")?,
                theme_id: row.try_get("theme_id")?,
                evidence: typed(row.try_get("content")?)?,
            };
            value.validate()?;
            let hash: String = row.try_get("content_hash")?;
            if value.id != physical.try_get::<String, _>("link_id")?
                || value.observation_id != physical.try_get::<String, _>("observation_id")?
                || value.evidence.security_id != physical.try_get::<String, _>("security_id")?
                || value.evidence.security_id != row.try_get::<String, _>("security_id")?
                || !by_id.contains_key(&value.observation_id)
                || value.theme_id != run.theme_id
                || value.evidence.origin != run.frozen_context.origin
                || content_hash(&value.evidence)? != hash
                || !value
                    .evidence
                    .visible_at(run.frozen_context.evidence_context.as_of, run.context.mode)?
            {
                return Err(conflict("research_member_link_source").into());
            }
            after = value.id.clone();
            out.push(MemberLinkRef {
                link_id: value.id,
                observation_id: value.observation_id,
                security_id: value.evidence.security_id,
                source_hash: hash,
            });
        }
    }
    let source_count: i64 =
        sqlx::query_scalar("SELECT count(*) FROM theme_link WHERE run_id=$1 AND theme_id=$2")
            .bind(run.evidence_run_id)
            .bind(&run.theme_id)
            .fetch_one(&mut **tx)
            .await?;
    if out.len() != run.expected_links || source_count as usize != out.len() {
        return Err(conflict("research_member_links").into());
    }
    Ok(out)
}

async fn bodies(
    tx: &mut Transaction<'_, Postgres>,
    run: &MemberRun,
    pool: bool,
    budget: &mut Budget<'_>,
) -> Result<Vec<serde_json::Value>> {
    let mut out = Vec::new();
    let mut after = String::new();
    loop {
        let metadata = if pool {
            "SELECT security_id,octet_length(to_jsonb(r)::text)::bigint AS bytes FROM member_frozen_security r WHERE run_id=$1 AND security_id COLLATE \"C\">$2 ORDER BY security_id COLLATE \"C\" LIMIT 128"
        } else {
            "SELECT security_id,octet_length(to_jsonb(r)::text)::bigint AS bytes FROM theme_member_result r WHERE run_id=$1 AND security_id COLLATE \"C\">$2 ORDER BY security_id COLLATE \"C\" LIMIT 128"
        };
        let page = sqlx::query(metadata)
            .bind(run.id)
            .bind(&after)
            .fetch_all(&mut **tx)
            .await?;
        if page.is_empty() {
            break;
        }
        if out.len() + page.len() > run.expected_members {
            return Err(conflict("research_member_rows").into());
        }
        for row in &page {
            budget.body(row.try_get("bytes")?, 1024 * 1024 + 4096, true)?;
        }
        let sql = if pool {
            "SELECT to_jsonb(r) FROM member_frozen_security r WHERE run_id=$1 AND security_id COLLATE \"C\">$2 ORDER BY security_id COLLATE \"C\" LIMIT 128"
        } else {
            "SELECT to_jsonb(r) FROM theme_member_result r WHERE run_id=$1 AND security_id COLLATE \"C\">$2 ORDER BY security_id COLLATE \"C\" LIMIT 128"
        };
        let rows: Vec<serde_json::Value> = sqlx::query_scalar(sql)
            .bind(run.id)
            .bind(&after)
            .fetch_all(&mut **tx)
            .await?;
        if rows.len() != page.len() {
            return Err(conflict("research_member_rows").into());
        }
        for (row, metadata) in rows.into_iter().zip(page) {
            after = metadata.try_get("security_id")?;
            if typed::<String>(row["security_id"].clone())? != after {
                return Err(conflict("research_member_rows").into());
            }
            out.push(row);
        }
    }
    if out.len() != run.expected_members {
        return Err(conflict("research_member_rows").into());
    }
    Ok(out)
}

pub(super) async fn rows(
    tx: &mut Transaction<'_, Postgres>,
    run: &MemberRun,
    budget: &mut Budget<'_>,
) -> Result<MemberRows> {
    budget.references(run.expected_members)?;
    let observations = observations(tx, run, budget).await?;
    let links = links(tx, run, &observations, budget).await?;
    let mut frozen = Vec::new();
    let mut members = Vec::new();
    for row in bodies(tx, run, true, budget).await? {
        let value: FrozenSecurity = typed(row["content"].clone())?;
        value.validate()?;
        let prior: Option<Uuid> = typed(row["previous_member_run_id"].clone())?;
        if value.security_id != typed::<String>(row["security_id"].clone())?
            || value.discovered != typed::<bool>(row["discovered"].clone())?
            || value.formal_rank != typed(row["formal_rank"].clone())?
            || value.response_rank != typed(row["response_rank"].clone())?
            || prior != value.prior.as_ref().and(run.previous_member_run_id)
            || (value.prior.is_some() && prior.is_none())
            || content_hash(&value)? != typed::<String>(row["content_hash"].clone())?
        {
            return Err(conflict("research_member_pool_body").into());
        }
        frozen.push(value);
    }
    for row in bodies(tx, run, false, budget).await? {
        let value: MemberState = typed(row["content"].clone())?;
        bounded_encoding(&value, 512 * 1024)?;
        if value.security_id != typed::<String>(row["security_id"].clone())?
            || value.discovered != typed::<bool>(row["discovered"].clone())?
            || value.membership != typed(row["membership"].clone())?
            || value.valid_from != typed(row["valid_from"].clone())?
            || content_hash(&value)? != typed::<String>(row["content_hash"].clone())?
            || (value.membership == MemberRole::Candidate) != value.confirmations.is_empty()
            || (value.membership == MemberRole::Candidate) != value.valid_from.is_none()
            || value.valid_from.is_some_and(|at| at > run.context.as_of)
            || value
                .confirmations
                .iter()
                .any(|c| c.confirmed_at > run.context.as_of)
        {
            return Err(conflict("research_member_result_body").into());
        }
        members.push(value);
    }
    let by_security: BTreeMap<_, _> = frozen.iter().map(|p| (&p.security_id, p)).collect();
    if frozen
        .iter()
        .zip(&members)
        .any(|(p, m)| p.security_id != m.security_id || p.discovered != m.discovered)
    {
        return Err(conflict("research_member_family").into());
    }
    let mut seen = std::collections::BTreeSet::new();
    for link in &links {
        if !by_security
            .get(&link.security_id)
            .is_some_and(|p| p.discovery_link_ids.contains(&link.link_id))
            || !seen.insert(&link.link_id)
        {
            return Err(conflict("research_member_discovery").into());
        }
    }
    if frozen
        .iter()
        .map(|p| p.discovery_link_ids.len())
        .sum::<usize>()
        != links.len()
        || frozen
            .iter()
            .flat_map(|p| &p.discovery_link_ids)
            .any(|id| !seen.contains(id))
    {
        return Err(conflict("research_member_discovery").into());
    }
    Ok(MemberRows {
        observations,
        links,
        frozen,
        members,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn research_member_budget_is_shared_across_runs_and_empty_run_references() {
        let mut source = 10;
        let mut budget = Budget {
            source: &mut source,
            retained: 6,
            references: 3,
        };
        // First run and its two-member pool exhaust the closure reference allowance.
        budget.references(1).unwrap();
        budget.references(2).unwrap();
        assert!(budget.references(1).is_err());
        // A non-retained source and retained result spend the same cumulative source budget.
        budget.body(4, 4, false).unwrap();
        budget.body(6, 6, true).unwrap();
        assert!(budget.body(1, 1, false).is_err());
        assert_eq!(budget.retained, 0);
        assert_eq!(*budget.source, 0);
    }

    #[test]
    fn research_member_body_preflight_rejects_row_and_retained_limits() {
        let mut source = 100;
        let mut budget = Budget {
            source: &mut source,
            retained: 4,
            references: 1,
        };
        assert!(budget.body(-1, 8, false).is_err());
        assert!(budget.body(9, 8, false).is_err());
        budget.body(4, 8, true).unwrap();
        assert!(budget.body(1, 8, true).is_err());
        assert!(budget.references(usize::MAX).is_err());
    }
}
