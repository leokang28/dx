//! Selected immutable projections, read in one read-only snapshot. No source database access.
use super::{daily_report::decode_report, facts::PgStore, theme_evidence};
use crate::{
    application::{
        error::{AppError, Result},
        explanations::ExplanationRepository,
    },
    domain::{
        daily_report::ReportReadContext,
        error::DomainError,
        explanation_inputs::{ExplanationInputs, ExplanationMember, ExplanationSource},
        explanation_request::{ExplanationRequest, ExplanationRules},
        market_features::SecurityFeature,
        member_state::MemberState,
        policy::content_hash,
        theme_result::{ThemeLinkRow, ThemeObservationRow},
    },
};
use serde::{Serialize, de::DeserializeOwned};
use sqlx::Row;
use std::collections::{BTreeMap, BTreeSet};

fn conflict(field: &str) -> AppError {
    DomainError::new(
        "context_conflict",
        field,
        "sealed explanation projection differs",
    )
    .into()
}
fn capacity() -> AppError {
    DomainError::new(
        "capacity_exceeded",
        "explanation_input",
        "selected scope exceeds registered budget",
    )
    .into()
}
fn decode<T: DeserializeOwned>(v: serde_json::Value) -> Result<T> {
    serde_json::from_value(v).map_err(|_| conflict("stored_content"))
}
fn checked<T: DeserializeOwned + Serialize>(
    v: serde_json::Value,
    hash: String,
    bytes: &mut usize,
) -> Result<T> {
    *bytes += v.to_string().len();
    if *bytes > ExplanationRules::baseline().max_input_bytes {
        return Err(capacity());
    }
    let value: T = decode(v)?;
    if content_hash(&value)? != hash {
        return Err(conflict("source_row_hash"));
    }
    Ok(value)
}
impl ExplanationRepository for PgStore {
    async fn explanation_inputs(&self, request: &ExplanationRequest) -> Result<ExplanationInputs> {
        let r = request.normalized()?;
        let rules = ExplanationRules::baseline();
        let mut tx = self.pool.begin().await?;
        sqlx::query("SET TRANSACTION ISOLATION LEVEL REPEATABLE READ, READ ONLY")
            .execute(&mut *tx)
            .await?;
        sqlx::query("SET LOCAL statement_timeout='5s'")
            .execute(&mut *tx)
            .await?;
        let report = decode_report(
            sqlx::query("SELECT * FROM candidate_report WHERE id=$1 AND sealed")
                .bind(r.report_id)
                .fetch_optional(&mut *tx)
                .await?
                .ok_or(AppError::NotFound)?,
        )?;
        r.context.validate_report(&report)?;
        let mut bytes = 0;
        let mut members = Vec::new();
        for id in &r.member_run_ids {
            let row=sqlx::query("SELECT evidence_run_id,theme_id,evaluation_report_id,as_of,mode,input_manifest_id,sealed,content_hash,rule_version,rule_hash FROM theme_member_run WHERE id=$1")
                .bind(id).fetch_optional(&mut *tx).await?.ok_or(AppError::NotFound)?;
            if !row.try_get::<bool, _>("sealed")? {
                return Err(
                    DomainError::new("not_ready", "member_run", "unsealed member source").into(),
                );
            }
            let member = sqlx::query("SELECT content,content_hash FROM theme_member_result WHERE run_id=$1 AND security_id=$2")
                .bind(id).bind(&r.security_id).fetch_optional(&mut *tx).await?
                .map(|row| checked::<MemberState>(row.try_get("content")?, row.try_get("content_hash")?, &mut bytes)).transpose()?;
            members.push(ExplanationMember {
                run_id: *id,
                evidence_run_id: row.try_get("evidence_run_id")?,
                theme_id: row.try_get("theme_id")?,
                evaluation_report_id: row.try_get("evaluation_report_id")?,
                context: ReportReadContext {
                    as_of: row.try_get("as_of")?,
                    mode: decode(row.try_get::<String, _>("mode")?.into())?,
                    input_manifest_id: row.try_get("input_manifest_id")?,
                },
                sealed: true,
                content_hash: row.try_get("content_hash")?,
                rule_version: row.try_get("rule_version")?,
                rule_hash: row.try_get("rule_hash")?,
                member,
            });
        }
        let mut sources = Vec::new();
        let mut link_count = 0;
        let mut theme_count = 0;
        let mut discovery_count = 0;
        for id in &r.evidence_run_ids {
            let run = theme_evidence::run(
                sqlx::query("SELECT * FROM theme_evidence_run WHERE id=$1")
                    .bind(id)
                    .fetch_optional(&mut *tx)
                    .await?
                    .ok_or(AppError::NotFound)?,
            )?;
            run.validate_read(&run.context)?;
            if run.context.as_of > r.context.as_of || run.context.mode != r.context.mode {
                return Err(conflict("evidence_time"));
            }
            let mut links = Vec::new();
            let mut after = String::new();
            loop {
                let rows = sqlx::query("SELECT id,observation_id,theme_id,content,content_hash FROM theme_link WHERE run_id=$1 AND security_id=$2 AND id>$3 ORDER BY id LIMIT $4")
                    .bind(id).bind(&r.security_id).bind(&after).bind((rules.max_links-link_count+1).min(128) as i64).fetch_all(&mut *tx).await?;
                if rows.is_empty() {
                    break;
                }
                link_count += rows.len();
                if link_count > rules.max_links {
                    return Err(capacity());
                }
                for row in rows {
                    let link = ThemeLinkRow {
                        id: row.try_get("id")?,
                        observation_id: row.try_get("observation_id")?,
                        theme_id: row.try_get("theme_id")?,
                        evidence: checked(
                            row.try_get("content")?,
                            row.try_get("content_hash")?,
                            &mut bytes,
                        )?,
                    };
                    after = link.id.clone();
                    links.push(link);
                }
            }
            let themes = links
                .iter()
                .map(|l| l.theme_id.clone())
                .chain(
                    members
                        .iter()
                        .filter(|m| m.evidence_run_id == *id && m.member.is_some())
                        .map(|m| m.theme_id.clone()),
                )
                .collect::<BTreeSet<_>>()
                .into_iter()
                .collect::<Vec<_>>();
            theme_count += themes.len();
            if theme_count > rules.max_themes {
                return Err(capacity());
            }
            let mut observations = Vec::new();
            let mut discovery: BTreeMap<_, BTreeSet<String>> = themes
                .iter()
                .map(|t| (t.clone(), BTreeSet::new()))
                .collect();
            after.clear();
            loop {
                let rows=sqlx::query("SELECT id,theme_id,content,content_hash FROM theme_observation WHERE run_id=$1 AND theme_id=ANY($2) AND id>$3 ORDER BY id LIMIT 128")
                    .bind(id).bind(&themes).bind(&after).fetch_all(&mut *tx).await?;
                if rows.is_empty() {
                    break;
                }
                // A sealed source has at most 21,024 observations. The byte budget applies across sources.
                for row in rows {
                    let observation = ThemeObservationRow {
                        id: row.try_get("id")?,
                        theme_id: row.try_get("theme_id")?,
                        content: checked(
                            row.try_get("content")?,
                            row.try_get("content_hash")?,
                            &mut bytes,
                        )?,
                    };
                    after = observation.id.clone();
                    observations.push(observation);
                }
            }
            // Only identity columns are needed for the full frozen discovery scope; parent sealing
            // and immutable link constraints bind these columns to the original evidence rows.
            let peers = sqlx::query("SELECT DISTINCT theme_id,security_id FROM theme_link WHERE run_id=$1 AND theme_id=ANY($2) ORDER BY theme_id,security_id LIMIT $3")
                .bind(id).bind(&themes).bind((rules.max_discovery_rows-discovery_count+1) as i64).fetch_all(&mut *tx).await?;
            discovery_count += peers.len();
            if discovery_count > rules.max_discovery_rows {
                return Err(capacity());
            }
            for row in peers {
                let theme: String = row.try_get("theme_id")?;
                discovery
                    .get_mut(&theme)
                    .ok_or_else(|| conflict("discovery_theme"))?
                    .insert(row.try_get("security_id")?);
            }
            sources.push(ExplanationSource {
                run,
                links,
                observations,
                discovery,
            });
        }
        let mode_str = serde_json::to_value(report.mode)
            .ok()
            .and_then(|v| v.as_str().map(str::to_owned))
            .unwrap_or_default();
        let market_valid: bool = sqlx::query_scalar(
            "SELECT EXISTS(SELECT 1 FROM market_discovery_run WHERE id=$1 AND sealed AND input_manifest_id=$2 AND as_of=$3 AND session_date=$4 AND mode=$5 AND content_hash=$6)",
        )
        .bind(report.market_run_id)
        .bind(report.input_manifest_id)
        .bind(report.as_of)
        .bind(report.session_date)
        .bind(&mode_str)
        .bind(&report.summary.market_content_hash)
        .fetch_one(&mut *tx)
        .await?;
        if !market_valid {
            return Err(conflict("market_run"));
        }
        let feature = sqlx::query("SELECT content,content_hash FROM daily_security_feature WHERE run_id=$1 AND security_id=$2")
            .bind(report.market_run_id).bind(&r.security_id).fetch_optional(&mut *tx).await?
            .map(|row| checked::<SecurityFeature>(row.try_get("content")?,row.try_get("content_hash")?,&mut bytes)).transpose()?;
        let inputs = ExplanationInputs {
            report,
            feature,
            sources,
            members,
        };
        inputs.validate(&r)?;
        tx.commit().await?;
        Ok(inputs)
    }
}
