//! Idempotent bounded staging. Sealing runs inside the durable job ownership transaction.
use super::facts::PgStore;
use crate::{
    application::{
        daily_report::ReportRepository,
        error::{AppError, Result},
        m1_worker::M1JobRepository,
        member_runs::MemberRepository,
        theme_runs::ThemeRepository,
    },
    domain::{
        daily_report::ReportReadContext, error::DomainError, m1_job::M1Job,
        member_request::MemberRunRequest, member_result::*, member_state::MemberState,
        policy::content_hash,
    },
};
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize, de::DeserializeOwned};
use sqlx::{Postgres, Row, Transaction};
use std::collections::BTreeMap;
use uuid::Uuid;

fn json<T: Serialize>(v: &T) -> Result<serde_json::Value> {
    Ok(serde_json::to_value(v).map_err(|_| DomainError::invalid("member", "cannot encode"))?)
}
fn decode<T: DeserializeOwned>(v: serde_json::Value) -> Result<T> {
    Ok(serde_json::from_value(v).map_err(|_| {
        DomainError::new(
            "invariant_violation",
            "member",
            "invalid stored member result",
        )
    })?)
}
fn conflict(field: &str) -> AppError {
    DomainError::new(
        "context_conflict",
        field,
        "member identity or staged content differs",
    )
    .into()
}

#[derive(Clone, Serialize, Deserialize)]
pub(crate) struct StoredFrozenSecurity {
    pub security_id: String,
    pub content: FrozenSecurity,
    pub content_hash: String,
    pub recorded_at: DateTime<Utc>,
}

pub(super) fn run(row: sqlx::postgres::PgRow) -> Result<MemberRun> {
    Ok(MemberRun {
        id: row.try_get("id")?,
        evidence_run_id: row.try_get("evidence_run_id")?,
        theme_id: row.try_get("theme_id")?,
        freeze_report_id: row.try_get("freeze_report_id")?,
        evaluation_report_id: row.try_get("evaluation_report_id")?,
        previous_member_run_id: row.try_get("previous_member_run_id")?,
        context: ReportReadContext {
            as_of: row.try_get("as_of")?,
            mode: decode(json(&row.try_get::<String, _>("mode")?)?)?,
            input_manifest_id: row.try_get("input_manifest_id")?,
        },
        rule_version: row.try_get("rule_version")?,
        rule_hash: row.try_get("rule_hash")?,
        expected_observations: row.try_get::<i32, _>("expected_observations")? as usize,
        expected_links: row.try_get::<i32, _>("expected_links")? as usize,
        expected_members: row.try_get::<i32, _>("expected_members")? as usize,
        frozen_context: decode(row.try_get("frozen_context")?)?,
        prepared_hash: row.try_get("prepared_hash")?,
        sealed: row.try_get("sealed")?,
        content_hash: row.try_get("content_hash")?,
        summary: row
            .try_get::<Option<serde_json::Value>, _>("summary")?
            .map(decode)
            .transpose()?,
    })
}

impl MemberRepository for PgStore {
    async fn create_member_job(&self, r: &MemberRunRequest) -> Result<M1Job> {
        r.validate()?;
        bounded(r, 32768, "member_request")?;
        let evaluation = self.sealed_report(r.evaluation_report_id).await?;
        r.evaluation_context.validate_report(&evaluation)?;
        let freeze = self.sealed_report(r.freeze_report_id).await?;
        let source = self.theme_run(r.evidence_run_id).await?;
        source.validate_read(&source.context)?;
        if source.context.as_of > freeze.as_of
            || freeze.as_of > evaluation.as_of
            || freeze.session_date > evaluation.session_date
            || source.context.mode != freeze.mode
            || freeze.mode != evaluation.mode
        {
            return Err(conflict("source_times"));
        }
        let exists: bool = sqlx::query_scalar(
            "SELECT EXISTS(SELECT 1 FROM theme_observation WHERE run_id=$1 AND theme_id=$2)",
        )
        .bind(source.id)
        .bind(&r.theme_id)
        .fetch_one(&self.pool)
        .await?;
        if !exists {
            return Err(AppError::NotFound);
        }
        if let Some(id) = r.previous_member_run_id {
            let prior = self.member_run(id).await?;
            prior.validate_read(&prior.context)?;
            if prior.theme_id != r.theme_id
                || prior.context.as_of >= freeze.as_of
                || prior.context.mode != freeze.mode
            {
                return Err(conflict("previous_member_run"));
            }
        }
        let business = r.business_hash()?;
        let request_hash = r.request_hash()?;
        let mut tx = self.pool.begin().await?;
        sqlx::query(
            "INSERT INTO job(
                id,kind,intent_key,request_hash,business_hash,request_payload,
                manifest_id,retry,build_fingerprint,total_units,deadline_at
             ) VALUES($1,'theme_members',$2,$3,$4,$5,$6,$7,$8,1,clock_timestamp()+$9::int*interval '1 second')
             ON CONFLICT(intent_key) DO NOTHING",
        )
        .bind(Uuid::new_v4())
        .bind(&r.intent_key)
        .bind(&request_hash)
        .bind(&business)
        .bind(json(r)?)
        .bind(evaluation.input_manifest_id)
        .bind(json(&r.retry)?)
        .bind(crate::BUILD_FINGERPRINT)
        .bind(r.retry.total_timeout_seconds as i32)
        .execute(&mut *tx)
        .await?;
        let row =
            sqlx::query("SELECT id,kind,request_hash FROM job WHERE intent_key=$1 FOR UPDATE")
                .bind(&r.intent_key)
                .fetch_one(&mut *tx)
                .await?;
        if row.try_get::<String, _>("kind")? != "theme_members"
            || row.try_get::<String, _>("request_hash")? != request_hash
        {
            return Err(conflict("intent_key"));
        }
        let id: Uuid = row.try_get("id")?;
        tx.commit().await?;
        self.m1_job(id).await
    }
    async fn member_request(&self, id: Uuid) -> Result<MemberRunRequest> {
        decode(
            sqlx::query_scalar::<_, serde_json::Value>(
                "SELECT request_payload FROM job WHERE id=$1 AND kind='theme_members'",
            )
            .bind(id)
            .fetch_optional(&self.pool)
            .await?
            .ok_or(AppError::NotFound)?,
        )
    }
    async fn member_run(&self, id: Uuid) -> Result<MemberRun> {
        run(sqlx::query("SELECT * FROM theme_member_run WHERE id=$1")
            .bind(id)
            .fetch_optional(&self.pool)
            .await?
            .ok_or(AppError::NotFound)?)
    }
    async fn start_member_run(&self, id: Uuid, output: &MemberOutputManifest) -> Result<MemberRun> {
        output.validate()?;
        let request = self.member_request(id).await?;
        if request.business_hash()? != output.business_hash {
            return Err(conflict("business_hash"));
        }
        let mut tx = self.pool.begin().await?;
        let original: String = sqlx::query_scalar("SELECT business_hash FROM job WHERE id=$1")
            .bind(id)
            .fetch_one(&mut *tx)
            .await?;
        if original != output.business_hash {
            return Err(conflict("build_or_request"));
        }
        let mode_val = json(&request.evaluation_context.mode)?;
        sqlx::query(
            "INSERT INTO theme_member_run(
                id,evidence_run_id,theme_id,freeze_report_id,evaluation_report_id,
                previous_member_run_id,input_manifest_id,as_of,mode,rule_version,rule_hash,
                expected_observations,expected_links,expected_members,frozen_context,prepared_hash
             ) VALUES($1,$2,$3,$4,$5,$6,$7,$8,$9,$10,$11,$12,$13,$14,$15,$16)
             ON CONFLICT DO NOTHING",
        )
        .bind(id)
        .bind(request.evidence_run_id)
        .bind(&request.theme_id)
        .bind(request.freeze_report_id)
        .bind(request.evaluation_report_id)
        .bind(request.previous_member_run_id)
        .bind(request.evaluation_context.input_manifest_id)
        .bind(request.evaluation_context.as_of)
        .bind(mode_val.as_str().unwrap())
        .bind(&request.rules.version)
        .bind(request.rules.content_hash()?)
        .bind(output.observation_hashes.len() as i32)
        .bind(output.link_hashes.len() as i32)
        .bind(output.member_hashes.len() as i32)
        .bind(json(&output.frozen_context)?)
        .bind(&output.content_hash)
        .execute(&mut *tx)
        .await?;
        let saved = run(sqlx::query("SELECT * FROM theme_member_run WHERE id=$1")
            .bind(id)
            .fetch_one(&mut *tx)
            .await?)?;
        if saved.prepared_hash != output.content_hash
            || saved.expected_members != output.member_hashes.len()
            || content_hash(&saved.frozen_context)? != content_hash(&output.frozen_context)?
        {
            return Err(conflict("prepared_output"));
        }
        tx.commit().await?;
        Ok(saved)
    }
    async fn stage_member_observations(
        &self,
        id: Uuid,
        rows: &[MemberObservationRef],
    ) -> Result<()> {
        page(rows.len())?;
        let expected = unique(
            rows.iter()
                .map(|r| (r.observation_id.clone(), r.source_hash.clone())),
        )?;
        let mut tx = self.pool.begin().await?;
        let run_row = sqlx::query(
            "SELECT evidence_run_id,theme_id,expected_observations,source_observations
             FROM theme_member_run WHERE id=$1 AND NOT sealed FOR UPDATE",
        )
        .bind(id)
        .fetch_optional(&mut *tx)
        .await?
        .ok_or_else(|| conflict("sealed"))?;
        let ev_run: Uuid = run_row.try_get("evidence_run_id")?;
        let theme_id: String = run_row.try_get("theme_id")?;
        let cap: i32 = run_row.try_get("expected_observations")?;
        let obs_ids: Vec<String> = expected.keys().cloned().collect();
        let found: Vec<(String, String)> = sqlx::query_as(
            "SELECT id,content_hash FROM theme_observation
             WHERE run_id=$1 AND theme_id=$2 AND id=ANY($3)",
        )
        .bind(ev_run)
        .bind(&theme_id)
        .bind(&obs_ids)
        .fetch_all(&mut *tx)
        .await?;
        let found_map: BTreeMap<String, String> = found.into_iter().collect();
        if found_map != expected {
            return Err(conflict("staged_content"));
        }
        let mut map: BTreeMap<String, String> =
            decode::<Vec<(String, String)>>(run_row.try_get("source_observations")?)?
                .into_iter()
                .collect();
        for (k, v) in expected {
            if let Some(prev) = map.insert(k, v.clone())
                && prev != v
            {
                return Err(conflict("staged_content"));
            }
        }
        if map.len() > cap as usize {
            return Err(conflict("staged_content"));
        }
        let stored: Vec<(String, String)> = map.into_iter().collect();
        sqlx::query("UPDATE theme_member_run SET source_observations=$2 WHERE id=$1")
            .bind(id)
            .bind(json(&stored)?)
            .execute(&mut *tx)
            .await?;
        tx.commit().await?;
        Ok(())
    }
    async fn stage_member_pool(&self, id: Uuid, rows: &[FrozenSecurity]) -> Result<()> {
        page(rows.len())?;
        let mut tx = self.pool.begin().await?;
        let run_row = sqlx::query(
            "SELECT previous_member_run_id,expected_members,frozen_securities
             FROM theme_member_run WHERE id=$1 AND NOT sealed FOR UPDATE",
        )
        .bind(id)
        .fetch_optional(&mut *tx)
        .await?
        .ok_or_else(|| conflict("sealed"))?;
        let prev_run: Option<Uuid> = run_row.try_get("previous_member_run_id")?;
        let cap: i32 = run_row.try_get("expected_members")?;
        let now: DateTime<Utc> = sqlx::query_scalar("SELECT clock_timestamp()")
            .fetch_one(&mut *tx)
            .await?;
        let mut map: BTreeMap<String, StoredFrozenSecurity> =
            decode::<Vec<StoredFrozenSecurity>>(run_row.try_get("frozen_securities")?)?
                .into_iter()
                .map(|s| (s.security_id.clone(), s))
                .collect();
        let mut page_seen = std::collections::BTreeSet::new();
        for row in rows {
            row.validate()?;
            if !page_seen.insert(row.security_id.clone()) {
                return Err(conflict("duplicate_page_identity"));
            }
            if row.prior.is_some() && prev_run.is_none() {
                return Err(conflict("previous_member_run"));
            }
            let hash = content_hash(row)?;
            if let Some(existing) = map.get(&row.security_id) {
                if existing.content_hash != hash {
                    return Err(conflict("staged_content"));
                }
            } else {
                map.insert(
                    row.security_id.clone(),
                    StoredFrozenSecurity {
                        security_id: row.security_id.clone(),
                        content: row.clone(),
                        content_hash: hash,
                        recorded_at: now,
                    },
                );
            }
        }
        if map.len() > cap as usize {
            return Err(conflict("staged_content"));
        }
        let stored: Vec<StoredFrozenSecurity> = map.into_values().collect();
        sqlx::query("UPDATE theme_member_run SET frozen_securities=$2 WHERE id=$1")
            .bind(id)
            .bind(json(&stored)?)
            .execute(&mut *tx)
            .await?;
        tx.commit().await?;
        Ok(())
    }
    async fn stage_member_links(&self, id: Uuid, rows: &[MemberLinkRef]) -> Result<()> {
        page(rows.len())?;
        let expected = unique(
            rows.iter()
                .map(|r| (r.link_id.clone(), r.source_hash.clone())),
        )?;
        let mut tx = self.pool.begin().await?;
        let run_row = sqlx::query(
            "SELECT evidence_run_id,expected_links,discovery_links
             FROM theme_member_run WHERE id=$1 AND NOT sealed FOR UPDATE",
        )
        .bind(id)
        .fetch_optional(&mut *tx)
        .await?
        .ok_or_else(|| conflict("sealed"))?;
        let ev_run: Uuid = run_row.try_get("evidence_run_id")?;
        let cap: i32 = run_row.try_get("expected_links")?;
        let link_ids: Vec<String> = expected.keys().cloned().collect();
        let found: Vec<(String, String)> =
            sqlx::query_as("SELECT id,content_hash FROM theme_link WHERE run_id=$1 AND id=ANY($2)")
                .bind(ev_run)
                .bind(&link_ids)
                .fetch_all(&mut *tx)
                .await?;
        let found_map: BTreeMap<String, String> = found.into_iter().collect();
        if found_map != expected {
            return Err(conflict("staged_content"));
        }
        let mut map: BTreeMap<String, String> =
            decode::<Vec<(String, String)>>(run_row.try_get("discovery_links")?)?
                .into_iter()
                .collect();
        for (k, v) in expected {
            if let Some(prev) = map.insert(k, v.clone())
                && prev != v
            {
                return Err(conflict("staged_content"));
            }
        }
        if map.len() > cap as usize {
            return Err(conflict("staged_content"));
        }
        let stored: Vec<(String, String)> = map.into_iter().collect();
        sqlx::query("UPDATE theme_member_run SET discovery_links=$2 WHERE id=$1")
            .bind(id)
            .bind(json(&stored)?)
            .execute(&mut *tx)
            .await?;
        tx.commit().await?;
        Ok(())
    }
    async fn stage_member_results(&self, id: Uuid, rows: &[MemberState]) -> Result<()> {
        page(rows.len())?;
        let mut values = Vec::new();
        let mut expected = BTreeMap::new();
        for row in rows {
            bounded(row, 512 * 1024, "member_result")?;
            let hash = content_hash(row)?;
            if expected
                .insert(row.security_id.clone(), hash.clone())
                .is_some()
            {
                return Err(conflict("duplicate_page_identity"));
            }
            values.push(serde_json::json!({
                "security_id": row.security_id,
                "membership": row.membership,
                "discovered": row.discovered,
                "valid_from": row.valid_from,
                "content": row,
                "content_hash": hash
            }));
        }
        let mut tx = self.pool.begin().await?;
        sqlx::query("SELECT id FROM theme_member_run WHERE id=$1 AND NOT sealed FOR UPDATE")
            .bind(id)
            .fetch_optional(&mut *tx)
            .await?
            .ok_or_else(|| conflict("sealed"))?;
        sqlx::query(
            "INSERT INTO theme_member_result(run_id,security_id,membership,discovered,valid_from,content,content_hash)
             SELECT $1,x.* FROM jsonb_to_recordset($2)
             AS x(security_id text,membership text,discovered boolean,valid_from timestamptz,content jsonb,content_hash text)
             ON CONFLICT DO NOTHING",
        )
        .bind(id)
        .bind(json(&values)?)
        .execute(&mut *tx)
        .await?;
        let keys: Vec<&String> = expected.keys().collect();
        let saved: BTreeMap<String, String> = sqlx::query_as(
            "SELECT security_id,content_hash FROM theme_member_result WHERE run_id=$1 AND security_id=ANY($2)",
        )
        .bind(id)
        .bind(keys)
        .fetch_all(&mut *tx)
        .await?
        .into_iter()
        .collect();
        let ok: bool = sqlx::query_scalar(
            "SELECT (SELECT count(*) FROM theme_member_result WHERE run_id=$1)<=expected_members FROM theme_member_run WHERE id=$1",
        )
        .bind(id)
        .fetch_one(&mut *tx)
        .await?;
        if saved != expected || !ok {
            return Err(conflict("staged_content"));
        }
        tx.commit().await?;
        Ok(())
    }
}

fn page(n: usize) -> Result<()> {
    if !(1..=128).contains(&n) {
        return Err(DomainError::invalid("member_page", "1..128 rows required").into());
    }
    Ok(())
}
fn unique(items: impl Iterator<Item = (String, String)>) -> Result<BTreeMap<String, String>> {
    let mut map = BTreeMap::new();
    for (key, value) in items {
        if map.insert(key, value).is_some() {
            return Err(conflict("duplicate_page_identity"));
        }
    }
    Ok(map)
}

pub(crate) async fn seal_member_run_tx(
    tx: &mut Transaction<'_, Postgres>,
    id: Uuid,
    output: &MemberOutputManifest,
) -> Result<()> {
    output.validate()?;
    let row = sqlx::query(
        "SELECT r.*,j.business_hash FROM theme_member_run r JOIN job j ON j.id=r.id WHERE r.id=$1 FOR UPDATE OF r",
    )
    .bind(id)
    .fetch_optional(&mut **tx)
    .await?
    .ok_or(AppError::NotFound)?;
    if row.try_get::<String, _>("business_hash")? != output.business_hash
        || row.try_get::<String, _>("prepared_hash")? != output.content_hash
    {
        return Err(conflict("prepared_output"));
    }
    let obs: BTreeMap<String, String> =
        decode::<Vec<(String, String)>>(row.try_get("source_observations")?)?
            .into_iter()
            .collect();
    let links: BTreeMap<String, String> =
        decode::<Vec<(String, String)>>(row.try_get("discovery_links")?)?
            .into_iter()
            .collect();
    let pool: BTreeMap<String, String> =
        decode::<Vec<StoredFrozenSecurity>>(row.try_get("frozen_securities")?)?
            .into_iter()
            .map(|s| (s.security_id, s.content_hash))
            .collect();
    let members: BTreeMap<String, String> =
        sqlx::query_as("SELECT security_id,content_hash FROM theme_member_result WHERE run_id=$1")
            .bind(id)
            .fetch_all(&mut **tx)
            .await?
            .into_iter()
            .collect();
    if obs != output.observation_hashes
        || links != output.link_hashes
        || pool != output.pool_hashes
        || members != output.member_hashes
    {
        return Err(conflict("incomplete_output"));
    }
    if row.try_get::<bool, _>("sealed")? {
        if row.try_get::<String, _>("content_hash")? != output.content_hash {
            return Err(conflict("sealed_hash"));
        }
        return Ok(());
    }
    sqlx::query("UPDATE theme_member_run SET sealed=true,summary=$2,content_hash=$3 WHERE id=$1")
        .bind(id)
        .bind(json(&output.summary)?)
        .bind(&output.content_hash)
        .execute(&mut **tx)
        .await?;
    Ok(())
}
