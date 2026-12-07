use super::facts::PgStore;
use crate::{
    application::{
        daily_report::ReportRepository,
        direct_inputs::DirectInputRepository,
        error::{AppError, Result},
        m1_worker::M1JobRepository,
    },
    domain::{
        daily_report::*, direct_inputs::InputScope, error::DomainError, m1_job::M1Job,
        policy::content_hash,
    },
};
use serde::{Deserialize, Serialize};
use sqlx::Row;
use std::collections::BTreeMap;
use uuid::Uuid;

fn json<T: Serialize>(v: &T) -> Result<serde_json::Value> {
    Ok(serde_json::to_value(v)
        .map_err(|_| DomainError::invalid("report", "cannot encode report"))?)
}
fn decode<T: serde::de::DeserializeOwned>(v: serde_json::Value) -> Result<T> {
    Ok(serde_json::from_value(v)
        .map_err(|_| DomainError::new("invariant_violation", "report", "invalid stored report"))?)
}
fn conflict(field: &str) -> AppError {
    DomainError::new("context_conflict", field, "report identity content differs").into()
}

#[derive(Clone, Serialize, Deserialize)]
pub(crate) struct StoredNewsContext {
    pub ordinal: usize,
    pub event_id: String,
    pub response_status: String,
    pub content: NewsMarketContext,
    pub content_hash: String,
}

impl ReportRepository for PgStore {
    async fn create_report_job(&self, r: &DailyReportRequest) -> Result<M1Job> {
        let business = r.identity_hash()?;
        let hash = content_hash(&(&business, &r.retry))?;
        let input = self.manifest(r.input_manifest_id).await?;
        if !input.sealed || input.plan.as_of != r.as_of || input.plan.mode != r.mode {
            return Err(conflict("input"));
        }
        if !input
            .plan
            .units
            .iter()
            .any(|s| matches!(s, InputScope::Market(_)))
            || !input
                .plan
                .units
                .iter()
                .any(|s| matches!(s, InputScope::News(_)))
        {
            return Err(DomainError::invalid(
                "input",
                "daily report requires explicit market and news source windows, including known-empty ones",
            )
            .into());
        }
        let payload = json(r)?;
        if payload.to_string().len() > 8 * 1024 * 1024 {
            return Err(DomainError::new(
                "capacity_exceeded",
                "request",
                "report request exceeds 8 MiB",
            )
            .into());
        }
        let mut tx = self.pool.begin().await?;
        sqlx::query(
            "INSERT INTO job(
                id,kind,intent_key,request_hash,business_hash,request_payload,
                manifest_id,retry,build_fingerprint,total_units,deadline_at
             ) VALUES($1,'candidate_report',$2,$3,$4,$5,$6,$7,$8,3,clock_timestamp()+$9::int*interval '1 second')
             ON CONFLICT(intent_key) DO NOTHING",
        )
        .bind(Uuid::new_v4())
        .bind(&r.intent_key)
        .bind(&hash)
        .bind(&business)
        .bind(&payload)
        .bind(input.id)
        .bind(json(&r.retry)?)
        .bind(env!("DX_BUILD_FINGERPRINT"))
        .bind(r.retry.total_timeout_seconds as i32)
        .execute(&mut *tx)
        .await?;
        let row =
            sqlx::query("SELECT id,request_hash,kind FROM job WHERE intent_key=$1 FOR UPDATE")
                .bind(&r.intent_key)
                .fetch_one(&mut *tx)
                .await?;
        if row.try_get::<String, _>("request_hash")? != hash
            || row.try_get::<String, _>("kind")? != "candidate_report"
        {
            return Err(conflict("intent_key"));
        }
        let id: Uuid = row.try_get("id")?;
        tx.commit().await?;
        self.m1_job(id).await
    }
    async fn report_request(&self, job: Uuid) -> Result<DailyReportRequest> {
        decode(
            sqlx::query_scalar::<_, serde_json::Value>(
                "SELECT request_payload FROM job WHERE id=$1 AND kind='candidate_report'",
            )
            .bind(job)
            .fetch_optional(&self.pool)
            .await?
            .ok_or(AppError::NotFound)?,
        )
    }
    async fn report_components(&self, job: Uuid) -> Result<(Uuid, Uuid)> {
        let row = sqlx::query(
            "SELECT n.artifact_id AS news_run_id, m.artifact_id AS market_run_id
             FROM job_unit_receipt n
             JOIN job_unit_receipt m ON m.job_id=n.job_id AND m.unit_kind='market_run' AND m.ordinal=1
             WHERE n.job_id=$1 AND n.unit_kind='news_run' AND n.ordinal=0",
        )
        .bind(job)
        .fetch_optional(&self.pool)
        .await?
        .ok_or(AppError::NotFound)?;
        Ok((row.try_get("news_run_id")?, row.try_get("market_run_id")?))
    }
    async fn report_input_quality(&self, manifest: Uuid) -> Result<ReportInputQuality> {
        let rows = sqlx::query(
            "SELECT metadata->'scope'->>'kind' AS kind,sum(scanned)::bigint AS scanned,sum(rejected)::bigint AS rejected
             FROM direct_input_unit WHERE manifest_id=$1 AND state='sealed'
             GROUP BY metadata->'scope'->>'kind'",
        )
        .bind(manifest)
        .fetch_all(&self.pool)
        .await?;
        let mut quality = ReportInputQuality {
            news_scanned: 0,
            news_rejected: 0,
            market_scanned: 0,
            market_rejected: 0,
        };
        for r in rows {
            let n = r.try_get::<i64, _>("scanned")? as usize;
            let bad = r.try_get::<i64, _>("rejected")? as usize;
            match r.try_get::<String, _>("kind")?.as_str() {
                "news" => {
                    quality.news_scanned = n;
                    quality.news_rejected = bad;
                }
                "market" => {
                    quality.market_scanned = n;
                    quality.market_rejected = bad;
                }
                _ => return Err(conflict("input_kind")),
            }
        }
        Ok(quality)
    }
    async fn start_report(&self, job: Uuid, news: Uuid, market: Uuid) -> Result<()> {
        let request = self.report_request(job).await?;
        let mut tx = self.pool.begin().await?;
        let count: i32 = sqlx::query_scalar(
            "SELECT candidate_count FROM news_discovery_run WHERE id=$1 AND sealed",
        )
        .bind(news)
        .fetch_optional(&mut *tx)
        .await?
        .ok_or(AppError::NotFound)?;
        let mode_val = json(&request.mode)?;
        sqlx::query(
            "INSERT INTO candidate_report(
                id,input_manifest_id,news_run_id,market_run_id,session_date,as_of,mode,expected_news
             ) VALUES($1,$2,$3,$4,$5,$6,$7,$8) ON CONFLICT DO NOTHING",
        )
        .bind(job)
        .bind(request.input_manifest_id)
        .bind(news)
        .bind(market)
        .bind(request.session_date)
        .bind(request.as_of)
        .bind(mode_val.as_str().unwrap())
        .bind(count)
        .execute(&mut *tx)
        .await?;
        let row = sqlx::query("SELECT news_run_id,market_run_id FROM candidate_report WHERE id=$1")
            .bind(job)
            .fetch_one(&mut *tx)
            .await?;
        if row.try_get::<Uuid, _>("news_run_id")? != news
            || row.try_get::<Uuid, _>("market_run_id")? != market
        {
            return Err(conflict("components"));
        }
        tx.commit().await?;
        Ok(())
    }
    async fn stage_report_news(&self, id: Uuid, contexts: &[NewsMarketContext]) -> Result<()> {
        if contexts.is_empty() || contexts.len() > 128 {
            return Err(DomainError::invalid("page", "1..128 contexts required").into());
        }
        let mut tx = self.pool.begin().await?;
        let existing_val: serde_json::Value = sqlx::query_scalar(
            "SELECT news_contexts FROM candidate_report WHERE id=$1 AND NOT sealed FOR UPDATE",
        )
        .bind(id)
        .fetch_optional(&mut *tx)
        .await?
        .ok_or_else(|| conflict("sealed"))?;
        let existing: Vec<StoredNewsContext> = decode(existing_val)?;
        let mut by_ord: BTreeMap<usize, StoredNewsContext> =
            existing.into_iter().map(|c| (c.ordinal, c)).collect();
        for c in contexts {
            let h = content_hash(c)?;
            if let Some(prev) = by_ord.get(&c.ordinal) {
                if prev.content_hash != h {
                    return Err(conflict("news_context"));
                }
            } else {
                by_ord.insert(
                    c.ordinal,
                    StoredNewsContext {
                        ordinal: c.ordinal,
                        event_id: c.event_id.clone(),
                        response_status: c.response_status.clone(),
                        content: c.clone(),
                        content_hash: h,
                    },
                );
            }
        }
        let merged: Vec<StoredNewsContext> = by_ord.into_values().collect();
        sqlx::query("UPDATE candidate_report SET news_contexts=$2 WHERE id=$1")
            .bind(id)
            .bind(json(&merged)?)
            .execute(&mut *tx)
            .await?;
        tx.commit().await?;
        Ok(())
    }
    async fn sealed_report(&self, id: Uuid) -> Result<CandidateReport> {
        let r = sqlx::query("SELECT * FROM candidate_report WHERE id=$1 AND sealed")
            .bind(id)
            .fetch_optional(&self.pool)
            .await?
            .ok_or(AppError::NotFound)?;
        decode_report(r)
    }
}

pub(crate) fn decode_report(r: sqlx::postgres::PgRow) -> Result<CandidateReport> {
    Ok(CandidateReport {
        id: r.try_get("id")?,
        input_manifest_id: r.try_get("input_manifest_id")?,
        news_run_id: r.try_get("news_run_id")?,
        market_run_id: r.try_get("market_run_id")?,
        session_date: r.try_get("session_date")?,
        as_of: r.try_get("as_of")?,
        mode: decode(serde_json::Value::String(r.try_get("mode")?))?,
        content_hash: r.try_get("content_hash")?,
        summary: decode(r.try_get("summary")?)?,
    })
}

pub(crate) async fn seal_report_tx(
    tx: &mut sqlx::Transaction<'_, sqlx::Postgres>,
    id: Uuid,
    summary: &ReportSummary,
) -> Result<()> {
    let row = sqlx::query(
        "SELECT r.*, j.business_hash
         FROM candidate_report r
         JOIN job j ON j.id=r.id
         WHERE r.id=$1 FOR UPDATE OF r",
    )
    .bind(id)
    .fetch_optional(&mut **tx)
    .await?
    .ok_or(AppError::NotFound)?;
    let stored: Vec<StoredNewsContext> = decode(row.try_get("news_contexts")?)?;
    let contexts: Vec<String> = stored.iter().map(|c| c.content_hash.clone()).collect();
    let business_hash: String = row.try_get("business_hash")?;
    let hash = content_hash(&(&business_hash, &contexts, summary))?;
    if row.try_get::<bool, _>("sealed")? {
        if row.try_get::<String, _>("content_hash")? != hash {
            return Err(conflict("report"));
        }
        return Ok(());
    }
    let actual = sqlx::query(
        "SELECT n.content_hash AS news_hash, m.content_hash AS market_hash, d.content_hash AS input_hash
         FROM news_discovery_run n
         JOIN market_discovery_run m ON m.id=$2
         JOIN direct_input_manifest d ON d.id=$3
         WHERE n.id=$1 AND n.sealed AND m.sealed AND d.sealed",
    )
    .bind(row.try_get::<Uuid, _>("news_run_id")?)
    .bind(row.try_get::<Uuid, _>("market_run_id")?)
    .bind(row.try_get::<Uuid, _>("input_manifest_id")?)
    .fetch_one(&mut **tx)
    .await?;
    if actual.try_get::<String, _>("news_hash")? != summary.news_content_hash
        || actual.try_get::<String, _>("market_hash")? != summary.market_content_hash
        || actual.try_get::<String, _>("input_hash")? != summary.input_content_hash
        || contexts.len() != summary.counts.news_candidates
    {
        return Err(conflict("summary"));
    }
    sqlx::query("UPDATE candidate_report SET summary=$2,content_hash=$3,sealed=true WHERE id=$1")
        .bind(id)
        .bind(json(summary)?)
        .bind(hash)
        .execute(&mut **tx)
        .await?;
    Ok(())
}
