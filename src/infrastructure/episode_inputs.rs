//! Bounded keyset reads from one read-only snapshot of sealed local evidence.
use super::{daily_report::decode_report, facts::PgStore, theme_evidence};
use crate::{
    application::{
        episode_inputs::{EpisodeSourceRepository, FrozenEpisodeSource},
        error::{AppError, Result},
    },
    domain::{
        daily_report::{DailyReportRequest, ReportReadContext},
        episode_contract::{EpisodeRules, capacity, conflict},
        policy::content_hash,
        theme_evidence::MAX_THEME_LINKS,
        theme_result::{ThemeLinkRow, ThemeObservationRow},
    },
};
use serde::{Serialize, de::DeserializeOwned};
use sqlx::Row;
use uuid::Uuid;

pub(crate) fn decode<T: DeserializeOwned>(
    value: serde_json::Value,
    bytes: &mut usize,
) -> Result<T> {
    *bytes = bytes
        .checked_add(value.to_string().len())
        .ok_or_else(|| capacity("episode_source_bytes"))?;
    if *bytes > EpisodeRules::baseline().max_input_bytes {
        return Err(capacity("episode_source_bytes").into());
    }
    serde_json::from_value(value).map_err(|_| conflict("episode_stored_source").into())
}

fn checked<T: DeserializeOwned + Serialize>(
    value: serde_json::Value,
    hash: String,
    bytes: &mut usize,
) -> Result<T> {
    let value: T = decode(value, bytes)?;
    if content_hash(&value)? != hash {
        return Err(conflict("episode_source_row_hash").into());
    }
    Ok(value)
}

impl EpisodeSourceRepository for PgStore {
    async fn episode_source(
        &self,
        id: Uuid,
        context: &ReportReadContext,
    ) -> Result<FrozenEpisodeSource> {
        let mut tx = self.pool.begin().await?;
        sqlx::query("SET TRANSACTION ISOLATION LEVEL REPEATABLE READ, READ ONLY")
            .execute(&mut *tx)
            .await?;
        sqlx::query("SET LOCAL statement_timeout='5s'")
            .execute(&mut *tx)
            .await?;
        let row = sqlx::query(
            "SELECT r.*,j.business_hash FROM theme_evidence_run r JOIN job j ON j.id=r.id WHERE r.id=$1",
        )
        .bind(id)
        .fetch_optional(&mut *tx)
        .await?
        .ok_or(AppError::NotFound)?;
        let business_hash = row.try_get("business_hash")?;
        let run = theme_evidence::run(row)?;
        run.validate_read(context)?;
        let rules = EpisodeRules::baseline();
        if run.expected_observations > rules.max_observations
            || run.expected_links > MAX_THEME_LINKS
        {
            return Err(capacity("episode_source_rows").into());
        }
        let report = decode_report(
            sqlx::query("SELECT * FROM candidate_report WHERE id=$1 AND sealed")
                .bind(run.report_id)
                .fetch_optional(&mut *tx)
                .await?
                .ok_or(AppError::NotFound)?,
        )?;
        context.validate_report(&report)?;
        let mut bytes = serde_json::to_vec(&(&run, &report))
            .map_err(|_| conflict("episode_source"))?
            .len();
        let payload = sqlx::query_scalar(
            "SELECT request_payload FROM job WHERE id=$1 AND kind='candidate_report'",
        )
        .bind(report.id)
        .fetch_one(&mut *tx)
        .await?;
        let report_request: DailyReportRequest = decode(payload, &mut bytes)?;
        // Reading an old sealed projection does not execute that build's floating-point
        // market model. Validate frozen policies without requiring today's numeric ABI.
        report_request.news_request(report.id).validate()?;
        report_request.market_rules.validate()?;
        report_request.return_policy.validate()?;
        report_request.calendar.validate()?;
        if report_request.input_manifest_id != report.input_manifest_id
            || report_request.session_date != report.session_date
            || report_request.as_of != report.as_of
            || report_request.mode != report.mode
            || report_request.calendar.to
                != report
                    .session_date
                    .succ_opt()
                    .ok_or_else(|| conflict("episode_calendar"))?
            || report_request.calendar.days.get(&report.session_date) != Some(&true)
        {
            return Err(conflict("episode_report_request").into());
        }
        let mode_str = serde_json::to_value(report.mode)
            .ok()
            .and_then(|v| v.as_str().map(str::to_owned))
            .unwrap_or_default();
        let valid: bool = sqlx::query_scalar(
            "SELECT EXISTS(SELECT 1 FROM market_discovery_run m JOIN news_discovery_run n ON n.id=$2 JOIN direct_input_manifest d ON d.id=$3 WHERE m.id=$1 AND m.sealed AND n.sealed AND d.sealed AND m.content_hash=$4 AND n.content_hash=$5 AND d.content_hash=$6 AND m.calendar_hash=$7 AND m.rule_hash=$8 AND m.return_hash=$9 AND m.numeric_environment=$10 AND n.rule_hash=$11 AND n.dictionary_hash=$12 AND m.input_manifest_id=d.id AND n.input_manifest_id=d.id AND m.as_of=$13 AND n.as_of=$13 AND m.session_date=$14 AND m.mode=$15 AND n.mode=$15)",
        )
        .bind(report.market_run_id)
        .bind(report.news_run_id)
        .bind(report.input_manifest_id)
        .bind(&report.summary.market_content_hash)
        .bind(&report.summary.news_content_hash)
        .bind(&report.summary.input_content_hash)
        .bind(content_hash(&report_request.calendar)?)
        .bind(report_request.market_rules.fingerprint()?)
        .bind(content_hash(&report_request.return_policy)?)
        .bind(&report_request.numeric_environment)
        .bind(report_request.news_rules.fingerprint()?)
        .bind(content_hash(&report_request.dictionary)?)
        .bind(report.as_of)
        .bind(report.session_date)
        .bind(&mode_str)
        .fetch_one(&mut *tx)
        .await?;
        if !valid {
            return Err(conflict("episode_report_components").into());
        }
        let mut observations = Vec::new();
        let mut links = Vec::new();
        let mut after = String::new();
        loop {
            let rows = sqlx::query("SELECT id,theme_id,content,content_hash FROM theme_observation WHERE run_id=$1 AND id>$2 ORDER BY id LIMIT 128")
                .bind(id).bind(&after).fetch_all(&mut *tx).await?;
            if rows.is_empty() {
                break;
            }
            if observations.len() + rows.len() > run.expected_observations {
                return Err(conflict("episode_source_counts").into());
            }
            for row in rows {
                after = row.try_get("id")?;
                observations.push(ThemeObservationRow {
                    id: after.clone(),
                    theme_id: row.try_get("theme_id")?,
                    content: checked(
                        row.try_get("content")?,
                        row.try_get("content_hash")?,
                        &mut bytes,
                    )?,
                });
            }
        }
        after.clear();
        loop {
            let rows = sqlx::query("SELECT id,observation_id,theme_id,content,content_hash FROM theme_link WHERE run_id=$1 AND id>$2 ORDER BY id LIMIT 128")
                .bind(id).bind(&after).fetch_all(&mut *tx).await?;
            if rows.is_empty() {
                break;
            }
            if links.len() + rows.len() > run.expected_links {
                return Err(conflict("episode_source_counts").into());
            }
            for row in rows {
                after = row.try_get("id")?;
                links.push(ThemeLinkRow {
                    id: after.clone(),
                    observation_id: row.try_get("observation_id")?,
                    theme_id: row.try_get("theme_id")?,
                    evidence: checked(
                        row.try_get("content")?,
                        row.try_get("content_hash")?,
                        &mut bytes,
                    )?,
                });
            }
        }
        if observations.len() != run.expected_observations || links.len() != run.expected_links {
            return Err(conflict("episode_source_counts").into());
        }
        tx.commit().await?;
        Ok(FrozenEpisodeSource {
            run,
            report,
            report_request,
            business_hash,
            observations,
            links,
        })
    }
}
