//! Append-only staging. Publication is called inside the existing job ownership transaction.
use super::facts::PgStore;
use crate::{
    application::{
        daily_report::ReportRepository,
        error::{AppError, Result},
        m1_worker::M1JobRepository,
        reading::InputRepository,
        theme_runs::ThemeRepository,
    },
    domain::{
        daily_report::ReportReadContext,
        error::DomainError,
        m1_job::M1Job,
        policy::content_hash,
        theme_evidence::{ThemeEvidenceRef, ThemeOrigin},
        theme_result::*,
    },
};
use chrono::{DateTime, Utc};
use sqlx::{Postgres, Row, Transaction};
use std::collections::BTreeMap;
use uuid::Uuid;
fn json<T: serde::Serialize>(v: &T) -> Result<serde_json::Value> {
    Ok(serde_json::to_value(v)
        .map_err(|_| DomainError::invalid("theme", "cannot encode evidence"))?)
}
fn decode<T: serde::de::DeserializeOwned>(v: serde_json::Value) -> Result<T> {
    Ok(serde_json::from_value(v)
        .map_err(|_| DomainError::new("invariant_violation", "theme", "invalid stored evidence"))?)
}
fn conflict(field: &str) -> AppError {
    DomainError::new("context_conflict", field, "theme identity content differs").into()
}
pub(crate) fn run(row: sqlx::postgres::PgRow) -> Result<ThemeRun> {
    Ok(ThemeRun {
        id: row.try_get("id")?,
        report_id: row.try_get("report_id")?,
        dataset_id: row.try_get("dataset_id")?,
        context: ReportReadContext {
            as_of: row.try_get("as_of")?,
            mode: decode(json(&row.try_get::<String, _>("mode")?)?)?,
            input_manifest_id: row.try_get("input_manifest_id")?,
        },
        rule_version: row.try_get("rule_version")?,
        rule_hash: row.try_get("rule_hash")?,
        expected_observations: row.try_get::<i32, _>("expected_observations")? as usize,
        expected_links: row.try_get::<i32, _>("expected_links")? as usize,
        prepared_hash: row.try_get("prepared_hash")?,
        sealed: row.try_get("sealed")?,
        content_hash: row.try_get("content_hash")?,
        summary: row
            .try_get::<Option<serde_json::Value>, _>("summary")?
            .map(decode)
            .transpose()?,
    })
}
impl ThemeRepository for PgStore {
    async fn create_theme_job(&self, r: &ThemeRunRequest) -> Result<M1Job> {
        let business = r.business_hash()?;
        let hash = content_hash(&(&business, &r.retry))?;
        r.context
            .validate_report(&self.sealed_report(r.report_id).await?)?;
        if let Some(context) = &r.business_context {
            self.load(context.clone())
                .await?
                .policies
                .validate_context(context)?;
        }
        let payload = json(r)?;
        if payload.to_string().len() > 32768 {
            return Err(DomainError::new(
                "capacity_exceeded",
                "request",
                "theme request exceeds 32 KiB",
            )
            .into());
        }
        let mut tx = self.pool.begin().await?;
        sqlx::query(
            "INSERT INTO job(
                id,kind,intent_key,request_hash,business_hash,request_payload,
                manifest_id,retry,build_fingerprint,total_units,deadline_at
             ) VALUES($1,'theme_evidence',$2,$3,$4,$5,$6,$7,$8,1,clock_timestamp()+$9::int*interval '1 second')
             ON CONFLICT(intent_key) DO NOTHING",
        )
        .bind(Uuid::new_v4())
        .bind(&r.intent_key)
        .bind(&hash)
        .bind(&business)
        .bind(&payload)
        .bind(r.context.input_manifest_id)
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
        if row.try_get::<String, _>("kind")? != "theme_evidence"
            || row.try_get::<String, _>("request_hash")? != hash
        {
            return Err(conflict("intent_key"));
        }
        let id: Uuid = row.try_get("id")?;
        tx.commit().await?;
        self.m1_job(id).await
    }
    async fn theme_request(&self, id: Uuid) -> Result<ThemeRunRequest> {
        decode(
            sqlx::query_scalar::<_, serde_json::Value>(
                "SELECT request_payload FROM job WHERE id=$1 AND kind='theme_evidence'",
            )
            .bind(id)
            .fetch_optional(&self.pool)
            .await?
            .ok_or(AppError::NotFound)?,
        )
    }
    async fn market_observed_at(&self, id: Uuid) -> Result<DateTime<Utc>> {
        sqlx::query_scalar::<_,Option<DateTime<Utc>>>("SELECT max((u.metadata->>'first_read_at')::timestamptz) FROM candidate_report r JOIN direct_input_unit u ON u.manifest_id=r.input_manifest_id WHERE r.id=$1 AND r.sealed AND u.state='sealed' AND u.metadata->'scope'->>'kind'='market'")
            .bind(id).fetch_one(&self.pool).await?.ok_or_else(||conflict("market_observed_at"))
    }
    async fn start_theme_run(&self, id: Uuid, output: &ThemeOutputManifest) -> Result<ThemeRun> {
        output.validate()?;
        let request = self.theme_request(id).await?;
        if request.business_hash()? != output.business_hash {
            return Err(conflict("business_hash"));
        }
        let mut tx = self.pool.begin().await?;
        let frozen: String = sqlx::query_scalar("SELECT business_hash FROM job WHERE id=$1")
            .bind(id)
            .fetch_one(&mut *tx)
            .await?;
        if frozen != output.business_hash {
            return Err(conflict("build_or_request"));
        }
        let mode_val = json(&request.context.mode)?;
        sqlx::query("INSERT INTO theme_evidence_run(id,report_id,dataset_id,input_manifest_id,as_of,mode,rule_version,rule_hash,expected_observations,expected_links,prepared_hash) VALUES($1,$2,$3,$4,$5,$6,$7,$8,$9,$10,$11) ON CONFLICT DO NOTHING")
            .bind(id).bind(request.report_id).bind(request.dataset_id()).bind(request.context.input_manifest_id).bind(request.context.as_of)
            .bind(mode_val.as_str().unwrap())
            .bind(&request.rule_version).bind(theme_rule_hash()?).bind(output.observation_hashes.len() as i32).bind(output.link_hashes.len() as i32).bind(&output.content_hash).execute(&mut *tx).await?;
        let saved = run(sqlx::query("SELECT * FROM theme_evidence_run WHERE id=$1")
            .bind(id)
            .fetch_one(&mut *tx)
            .await?)?;
        if saved.prepared_hash != output.content_hash
            || saved.expected_observations != output.observation_hashes.len()
            || saved.expected_links != output.link_hashes.len()
        {
            return Err(conflict("prepared_output"));
        }
        tx.commit().await?;
        Ok(saved)
    }
    async fn stage_theme_observations(&self, id: Uuid, rows: &[ThemeObservationRow]) -> Result<()> {
        bounded(rows.len())?;
        let mut values = Vec::with_capacity(rows.len());
        for row in rows {
            row.validate()?;
            let mut value = serde_json::json!({"id":row.id,"theme_id":row.theme_id,"origin":row.content.origin(),"content":row.content,"content_hash":content_hash(&row.content)?});
            match &row.content {
                ThemeObservation::News {
                    news_run_id,
                    observation,
                } => {
                    value["source_kind"] = json(&"news")?;
                    value["news_run_id"] = json(news_run_id)?;
                    value["candidate_ordinal"] = json(&observation.candidate_ordinal)?;
                    value["anchor_evidence_id"] = json(&observation.anchor_evidence_id)?;
                }
                ThemeObservation::Group {
                    market_run_id,
                    observation,
                } => {
                    let ThemeOrigin::MarketGroup { group_id } = &observation.origin else {
                        return Err(conflict("group"));
                    };
                    value["source_kind"] = json(&"group")?;
                    value["market_run_id"] = json(market_run_id)?;
                    value["group_id"] = json(group_id)?;
                }
                ThemeObservation::Business { link } => {
                    let ThemeEvidenceRef::BusinessFact {
                        dataset_id,
                        revision_id,
                    } = &link.evidence
                    else {
                        return Err(conflict("business"));
                    };
                    value["source_kind"] = json(&"business")?;
                    value["dataset_id"] = json(dataset_id)?;
                    value["revision_id"] = json(revision_id)?;
                }
            }
            values.push(value);
        }
        let expected = hashes(&values)?;
        let mut tx = self.pool.begin().await?;
        lock_staging(&mut tx, id).await?;
        sqlx::query("INSERT INTO theme_observation(run_id,id,theme_id,origin,source_kind,news_run_id,candidate_ordinal,anchor_evidence_id,market_run_id,group_id,dataset_id,revision_id,content,content_hash) SELECT $1,x.* FROM jsonb_to_recordset($2) AS x(id text,theme_id text,origin jsonb,source_kind text,news_run_id uuid,candidate_ordinal integer,anchor_evidence_id uuid,market_run_id uuid,group_id text,dataset_id uuid,revision_id uuid,content jsonb,content_hash text) ON CONFLICT DO NOTHING")
            .bind(id).bind(json(&values)?).execute(&mut *tx).await?;
        verify_page(&mut tx, id, &expected, true).await?;
        tx.commit().await?;
        Ok(())
    }
    async fn stage_theme_links(&self, id: Uuid, rows: &[ThemeLinkRow]) -> Result<()> {
        bounded(rows.len())?;
        let mut values = Vec::with_capacity(rows.len());
        for row in rows {
            row.validate()?;
            let link = &row.evidence;
            let (entity, fact) = match link.evidence {
                ThemeEvidenceRef::News {
                    entity_index,
                    fact_index,
                    ..
                } => (Some(entity_index), fact_index),
                _ => (None, None),
            };
            values.push(serde_json::json!({"id":row.id,"observation_id":row.observation_id,"theme_id":row.theme_id,"security_id":link.security_id,
                "link_kind":link.link_kind,"support":link.support,"quality":link.quality,"valid_from":link.validity.valid_from,"valid_to":link.validity.valid_to,
                "known_at":link.known_at.at(),"observed_at":link.observed_at,"entity_index":entity,"fact_index":fact,"content":link,"content_hash":content_hash(link)?}));
        }
        let expected = hashes(&values)?;
        let mut tx = self.pool.begin().await?;
        lock_staging(&mut tx, id).await?;
        let source_ids = rows
            .iter()
            .map(|r| r.observation_id.clone())
            .collect::<Vec<_>>();
        let sources = sqlx::query(
            "SELECT id,theme_id,content FROM theme_observation WHERE run_id=$1 AND id=ANY($2)",
        )
        .bind(id)
        .bind(source_ids)
        .fetch_all(&mut *tx)
        .await?;
        let mut by_id = BTreeMap::new();
        for source in sources {
            let o = ThemeObservationRow {
                id: source.try_get("id")?,
                theme_id: source.try_get("theme_id")?,
                content: decode(source.try_get("content")?)?,
            };
            by_id.insert(o.id.clone(), o);
        }
        for row in rows {
            row.validate_observation(
                by_id
                    .get(&row.observation_id)
                    .ok_or_else(|| conflict("observation"))?,
            )?;
        }
        sqlx::query("INSERT INTO theme_link(run_id,id,observation_id,theme_id,security_id,link_kind,support,quality,valid_from,valid_to,known_at,observed_at,entity_index,fact_index,content,content_hash) SELECT $1,x.* FROM jsonb_to_recordset($2) AS x(id text,observation_id text,theme_id text,security_id text,link_kind text,support text,quality text,valid_from timestamptz,valid_to timestamptz,known_at timestamptz,observed_at timestamptz,entity_index integer,fact_index integer,content jsonb,content_hash text) ON CONFLICT DO NOTHING")
            .bind(id).bind(json(&values)?).execute(&mut *tx).await?;
        verify_page(&mut tx, id, &expected, false).await?;
        tx.commit().await?;
        Ok(())
    }
    async fn theme_run(&self, id: Uuid) -> Result<ThemeRun> {
        run(sqlx::query("SELECT * FROM theme_evidence_run WHERE id=$1")
            .bind(id)
            .fetch_optional(&self.pool)
            .await?
            .ok_or(AppError::NotFound)?)
    }
}
fn bounded(n: usize) -> Result<()> {
    if !(1..=128).contains(&n) {
        return Err(DomainError::invalid("page", "1..128 evidence rows required").into());
    }
    Ok(())
}
fn hashes(values: &[serde_json::Value]) -> Result<BTreeMap<String, String>> {
    let hashes = values
        .iter()
        .map(|v| Ok((decode(v["id"].clone())?, decode(v["content_hash"].clone())?)))
        .collect::<Result<BTreeMap<String, String>>>()?;
    if hashes.len() != values.len() {
        return Err(conflict("duplicate_page_identity"));
    }
    Ok(hashes)
}
async fn lock_staging(tx: &mut Transaction<'_, Postgres>, id: Uuid) -> Result<()> {
    sqlx::query("SELECT id FROM theme_evidence_run WHERE id=$1 AND NOT sealed FOR UPDATE")
        .bind(id)
        .fetch_optional(&mut **tx)
        .await?
        .ok_or_else(|| conflict("sealed"))?;
    Ok(())
}
async fn verify_page(
    tx: &mut Transaction<'_, Postgres>,
    id: Uuid,
    expected: &BTreeMap<String, String>,
    observations: bool,
) -> Result<()> {
    let query = if observations {
        "SELECT id,content_hash FROM theme_observation WHERE run_id=$1 AND id=ANY($2)"
    } else {
        "SELECT id,content_hash FROM theme_link WHERE run_id=$1 AND id=ANY($2)"
    };
    let rows = sqlx::query(query)
        .bind(id)
        .bind(expected.keys().collect::<Vec<_>>())
        .fetch_all(&mut **tx)
        .await?;
    let actual = rows
        .into_iter()
        .map(|r| Ok((r.try_get("id")?, r.try_get("content_hash")?)))
        .collect::<Result<BTreeMap<String, String>>>()?;
    if &actual != expected {
        return Err(conflict("staged_content"));
    }
    let query = if observations {
        "SELECT (SELECT count(*) FROM theme_observation WHERE run_id=$1)<=expected_observations FROM theme_evidence_run WHERE id=$1"
    } else {
        "SELECT (SELECT count(*) FROM theme_link WHERE run_id=$1)<=expected_links FROM theme_evidence_run WHERE id=$1"
    };
    if !sqlx::query_scalar::<_, bool>(query)
        .bind(id)
        .fetch_one(&mut **tx)
        .await?
    {
        return Err(conflict("output_count"));
    }
    Ok(())
}
pub(crate) async fn seal_theme_run_tx(
    tx: &mut Transaction<'_, Postgres>,
    id: Uuid,
    output: &ThemeOutputManifest,
) -> Result<()> {
    output.validate()?;
    let row = sqlx::query(
        "SELECT r.*,j.business_hash FROM theme_evidence_run r JOIN job j ON j.id=r.id WHERE r.id=$1 FOR UPDATE OF r",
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
    for (query, expected) in [
        (
            "SELECT id,content_hash FROM theme_observation WHERE run_id=$1",
            &output.observation_hashes,
        ),
        (
            "SELECT id,content_hash FROM theme_link WHERE run_id=$1",
            &output.link_hashes,
        ),
    ] {
        let rows = sqlx::query(query).bind(id).fetch_all(&mut **tx).await?;
        let actual = rows
            .into_iter()
            .map(|r| Ok((r.try_get("id")?, r.try_get("content_hash")?)))
            .collect::<Result<BTreeMap<String, String>>>()?;
        if &actual != expected {
            return Err(conflict("incomplete_output"));
        }
    }
    if row.try_get::<bool, _>("sealed")? {
        if row.try_get::<String, _>("content_hash")? != output.content_hash {
            return Err(conflict("sealed_hash"));
        }
        return Ok(());
    }
    sqlx::query("UPDATE theme_evidence_run SET summary=$2,content_hash=$3,sealed=true WHERE id=$1")
        .bind(id)
        .bind(json(&output.summary)?)
        .bind(&output.content_hash)
        .execute(&mut **tx)
        .await?;
    Ok(())
}
