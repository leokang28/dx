//! One read-only snapshot; no live source credentials or jobs are needed.
use super::{
    daily_report::decode_report,
    facts::PgStore,
    member_runs::{self, StoredFrozenSecurity},
};
use crate::{
    application::{
        error::{AppError, Result},
        roles::RoleRepository,
    },
    domain::{
        daily_report::{CandidateReport, DailyReportRequest},
        error::DomainError,
        market_features::SecurityFeature,
        market_result::MarketRunRequest,
        member_state::MemberState,
        policy::content_hash,
        role_inputs::{RoleInputs, RoleMemberInput},
        role_request::{RoleRequest, RoleRules},
    },
};
use serde::{Serialize, de::DeserializeOwned};
use sqlx::{Postgres, Row, Transaction};
use std::collections::BTreeMap;
use uuid::Uuid;

fn conflict(field: &str) -> AppError {
    DomainError::new("context_conflict", field, "sealed role projection differs").into()
}
fn capacity() -> AppError {
    DomainError::new(
        "capacity_exceeded",
        "role_input",
        "selected scope exceeds registered budget",
    )
    .into()
}
fn decode<T: DeserializeOwned>(v: serde_json::Value, bytes: &mut usize) -> Result<T> {
    *bytes += v.to_string().len();
    if *bytes > RoleRules::baseline().max_input_bytes {
        return Err(capacity());
    }
    serde_json::from_value(v).map_err(|_| conflict("stored_content"))
}
fn checked<T: DeserializeOwned + Serialize>(
    v: serde_json::Value,
    hash: String,
    bytes: &mut usize,
) -> Result<T> {
    let value: T = decode(v, bytes)?;
    if content_hash(&value)? != hash {
        return Err(conflict("source_row_hash"));
    }
    Ok(value)
}

async fn report(
    tx: &mut Transaction<'_, Postgres>,
    id: Uuid,
    bytes: &mut usize,
) -> Result<(CandidateReport, MarketRunRequest)> {
    let report = decode_report(
        sqlx::query("SELECT * FROM candidate_report WHERE id=$1 AND sealed")
            .bind(id)
            .fetch_optional(&mut **tx)
            .await?
            .ok_or(AppError::NotFound)?,
    )?;
    let payload = sqlx::query_scalar(
        "SELECT request_payload FROM job WHERE id=$1 AND kind='candidate_report'",
    )
    .bind(id)
    .fetch_one(&mut **tx)
    .await?;
    let request: DailyReportRequest = decode(payload, bytes)?;
    let market = request.market_request(id);
    // Use validate_recorded() so historical sealed reports remain readable across builds.
    market.validate_recorded()?;
    let mode_str = serde_json::to_value(report.mode)
        .ok()
        .and_then(|v| v.as_str().map(str::to_owned))
        .unwrap_or_default();
    let valid: bool = sqlx::query_scalar(
        "SELECT EXISTS(SELECT 1 FROM market_discovery_run WHERE id=$1 AND sealed AND input_manifest_id=$2 AND as_of=$3 AND session_date=$4 AND mode=$5 AND content_hash=$6 AND rule_hash=$7 AND return_hash=$8 AND calendar_hash=$9 AND numeric_environment=$10)",
    )
    .bind(report.market_run_id)
    .bind(report.input_manifest_id)
    .bind(report.as_of)
    .bind(report.session_date)
    .bind(&mode_str)
    .bind(&report.summary.market_content_hash)
    .bind(market.rules.fingerprint()?)
    .bind(content_hash(&market.return_policy)?)
    .bind(content_hash(&market.calendar)?)
    .bind(&market.numeric_environment)
    .fetch_one(&mut **tx)
    .await?;
    if !valid {
        return Err(conflict("market_run"));
    }
    Ok((report, market))
}

async fn features(
    tx: &mut Transaction<'_, Postgres>,
    id: Uuid,
    codes: &[String],
    bytes: &mut usize,
) -> Result<BTreeMap<String, SecurityFeature>> {
    let mut out = BTreeMap::new();
    for page in codes.chunks(128) {
        let rows = sqlx::query(
            "SELECT security_id,content,content_hash FROM daily_security_feature
             WHERE run_id=$1 AND security_id=ANY($2) ORDER BY security_id COLLATE \"C\"",
        )
        .bind(id)
        .bind(page)
        .fetch_all(&mut **tx)
        .await?;
        for row in rows {
            let code: String = row.try_get("security_id")?;
            let value: SecurityFeature =
                checked(row.try_get("content")?, row.try_get("content_hash")?, bytes)?;
            if value.security_id != code {
                return Err(conflict("feature_identity"));
            }
            out.insert(code, value);
        }
    }
    Ok(out)
}

impl RoleRepository for PgStore {
    async fn role_inputs(&self, r: &RoleRequest) -> Result<RoleInputs> {
        r.validate()?;
        let mut tx = self.pool.begin().await?;
        sqlx::query("SET TRANSACTION ISOLATION LEVEL REPEATABLE READ, READ ONLY")
            .execute(&mut *tx)
            .await?;
        sqlx::query("SET LOCAL statement_timeout='5s'")
            .execute(&mut *tx)
            .await?;
        let run_row = sqlx::query("SELECT * FROM theme_member_run WHERE id=$1")
            .bind(r.member_run_id)
            .fetch_optional(&mut *tx)
            .await?
            .ok_or(AppError::NotFound)?;
        let frozen_val: serde_json::Value = run_row.try_get("frozen_securities")?;
        let run = member_runs::run(run_row)?;
        run.validate_read(&r.context)?;
        if run.expected_members > RoleRules::baseline().max_members {
            return Err(capacity());
        }
        let mut bytes = serde_json::to_vec(&run)
            .map_err(|_| conflict("member_run"))?
            .len();
        let frozen_list: Vec<StoredFrozenSecurity> = decode(frozen_val, &mut bytes)?;
        let member_count: i64 = sqlx::query_scalar(
            "SELECT count(*) FROM (SELECT 1 FROM theme_member_result WHERE run_id=$1 LIMIT 1025) m",
        )
        .bind(run.id)
        .fetch_one(&mut *tx)
        .await?;
        if frozen_list.len() > RoleRules::baseline().max_members
            || (member_count as usize) > RoleRules::baseline().max_members
        {
            return Err(capacity());
        }
        if frozen_list.len() != run.expected_members
            || member_count as usize != run.expected_members
        {
            return Err(conflict("member_count"));
        }
        let payload = sqlx::query_scalar(
            "SELECT request_payload FROM job WHERE id=$1 AND kind='theme_members'",
        )
        .bind(run.id)
        .fetch_one(&mut *tx)
        .await?;
        let member_request = decode(payload, &mut bytes)?;
        let (freeze, freeze_market) = report(&mut tx, run.freeze_report_id, &mut bytes).await?;
        let (evaluation, evaluation_market) =
            report(&mut tx, run.evaluation_report_id, &mut bytes).await?;

        let mut frozen_by_code: BTreeMap<String, StoredFrozenSecurity> = frozen_list
            .into_iter()
            .map(|f| (f.security_id.clone(), f))
            .collect();
        let mut members = Vec::new();
        let mut after = String::new();
        loop {
            let rows = sqlx::query(
                "SELECT security_id,content AS member,content_hash AS member_hash
                 FROM theme_member_result
                 WHERE run_id=$1 AND security_id COLLATE \"C\">$2 COLLATE \"C\"
                 ORDER BY security_id COLLATE \"C\" LIMIT 128",
            )
            .bind(run.id)
            .bind(&after)
            .fetch_all(&mut *tx)
            .await?;
            if rows.is_empty() {
                break;
            }
            if members.len() + rows.len() > RoleRules::baseline().max_members {
                return Err(capacity());
            }
            for row in rows {
                after = row.try_get("security_id")?;
                let stored_frozen = frozen_by_code
                    .remove(&after)
                    .ok_or_else(|| conflict("member_identity"))?;
                if content_hash(&stored_frozen.content)? != stored_frozen.content_hash {
                    return Err(conflict("source_row_hash"));
                }
                let member: MemberState = checked(
                    row.try_get("member")?,
                    row.try_get("member_hash")?,
                    &mut bytes,
                )?;
                if stored_frozen.content.security_id != after || member.security_id != after {
                    return Err(conflict("member_identity"));
                }
                members.push(RoleMemberInput {
                    frozen: stored_frozen.content,
                    member,
                    freeze_feature: None,
                    evaluation_feature: None,
                });
            }
        }
        let codes = members
            .iter()
            .map(|m| m.frozen.security_id.clone())
            .collect::<Vec<_>>();
        let mut freeze_features =
            features(&mut tx, freeze.market_run_id, &codes, &mut bytes).await?;
        let mut evaluation_features =
            features(&mut tx, evaluation.market_run_id, &codes, &mut bytes).await?;
        for member in &mut members {
            member.freeze_feature = freeze_features.remove(&member.frozen.security_id);
            member.evaluation_feature = evaluation_features.remove(&member.frozen.security_id);
        }
        let input = RoleInputs {
            run,
            member_request,
            freeze,
            evaluation,
            freeze_market,
            evaluation_market,
            members,
        };
        input.validate(r)?;
        tx.commit().await?;
        Ok(input)
    }
}
