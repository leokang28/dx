//! Source-backed outcome facts reuse sealed M1 features and their original receipt references.
use super::{
    market_source::FINAL_DAILY_CONTRACT,
    state_sources::{SourceBudget, decode, feature_page},
};
use crate::{
    application::error::{AppError, Result},
    domain::{
        daily_report::{CandidateReport, DailyReportRequest},
        direct_inputs::InputKey,
        market_features::SecurityFeature,
        market_series::MarketReference,
        outcome_inputs::{
            OutcomeDailyInput, OutcomeDerived, OutcomeEvidence, OutcomeQuote, OutcomeReportSource,
            OutcomeSecurityInput,
        },
        outcome_plan::{conflict, session_close},
        policy::content_hash,
        time::{TimeEvidence, VersionTimes, validate_timestamp},
    },
};
use chrono::{DateTime, Utc};
use sqlx::{Postgres, Row, Transaction, postgres::PgRow};
use uuid::Uuid;

pub(super) fn analysis_policy_hash(request: &DailyReportRequest) -> Result<String> {
    Ok(content_hash(&(
        "outcome-analysis-policy-v1",
        &request.market_rules,
        &request.return_policy,
        &request.numeric_environment,
    ))?)
}
fn same_reference(left: &MarketReference, right: &MarketReference) -> bool {
    left.input_unit_id == right.input_unit_id
        && left.member_ordinal == right.member_ordinal
        && left.source_content_hash == right.source_content_hash
}
fn timestamp(row: &PgRow, key: &str) -> Result<DateTime<Utc>> {
    let value: Option<String> = row.try_get(key)?;
    let at = value
        .ok_or_else(|| conflict("outcome_receipt_missing"))?
        .parse()
        .map_err(|_| conflict("outcome_receipt_invalid"))?;
    validate_timestamp(at, "outcome_source_receipt")?;
    Ok(at)
}
fn quote(
    feature: &SecurityFeature,
    report: &CandidateReport,
    row: &PgRow,
) -> Result<Option<OutcomeQuote>> {
    if feature.source_status != "accepted" {
        return Ok(None);
    }
    let Some(price) = &feature.price_context.current else {
        return Ok(None);
    };
    let key: InputKey = decode(row.try_get("source_key")?)?;
    let reference = &price.reference;
    if price.date != report.session_date
        || feature
            .price_return
            .current_reference
            .as_ref()
            .is_none_or(|value| !same_reference(reference, value))
        || row.try_get::<Option<Uuid>, _>("current_input_unit")? != Some(reference.input_unit_id)
        || row
            .try_get::<Option<i32>, _>("current_member_ordinal")?
            .and_then(|n| usize::try_from(n).ok())
            != Some(reference.member_ordinal)
        || row
            .try_get::<Option<String>, _>("source_content_hash")?
            .as_deref()
            != Some(reference.source_content_hash.as_str())
        || row.try_get::<Option<bool>, _>("accepted")? != Some(true)
        || row.try_get::<Option<String>, _>("unit_state")?.as_deref() != Some("sealed")
        || row.try_get::<Option<Uuid>, _>("manifest_id")? != Some(report.input_manifest_id)
        || row.try_get::<Option<bool>, _>("manifest_sealed")? != Some(true)
        || !matches!(key, InputKey::Market(ref key) if key.code == feature.security_id && key.time.date() == report.session_date)
    {
        return Err(conflict("outcome_quote_source_reference").into());
    }
    let received = timestamp(row, "first_read_at")?;
    let started = timestamp(row, "started_at")?;
    let close = session_close(report.session_date)?;
    if received < started || received < close {
        return Err(conflict("outcome_quote_reception").into());
    }
    let amount = feature
        .activity
        .current_amount
        .clone()
        .ok_or_else(|| conflict("outcome_quote_amount"))?;
    Ok(Some(OutcomeQuote {
        raw_close: price.raw_close.clone(),
        adj_factor: price.adj_factor.clone(),
        amount_cny: amount,
        reference: reference.clone(),
        evidence: OutcomeEvidence {
            source_hash: reference.source_content_hash.clone(),
            times: VersionTimes {
                version_published_at: TimeEvidence::Unverified {
                    at: close,
                    reason: format!(
                        "{FINAL_DAILY_CONTRACT}; exploratory close anchor; actual publication time unverified"
                    ),
                },
                version_first_seen_at: TimeEvidence::Missing {
                    reason: "source first observation absent".into(),
                },
                ingested_at: received,
            },
            correction_known_at: None,
        },
    }))
}
pub(super) async fn daily_facts(
    tx: &mut Transaction<'_, Postgres>,
    report: &CandidateReport,
    request: &DailyReportRequest,
    codes: &[String],
    budget: &mut SourceBudget,
) -> Result<OutcomeDailyInput> {
    let mut observations = Vec::new();
    let mut after = String::new();
    loop {
        let features = feature_page(tx, report, &after, codes, budget).await?;
        if features.is_empty() {
            break;
        }
        if observations.len() + features.len() > codes.len() {
            return Err(conflict("outcome_feature_count").into());
        }
        let selected = features
            .iter()
            .map(|(f, _)| f.security_id.clone())
            .collect::<Vec<_>>();
        // Only bounded keys/timestamps are selected, never the unit's source payload.
        let receipts = sqlx::query("SELECT f.security_id,f.current_input_unit,f.current_member_ordinal,m.source_key,m.source_content_hash,m.accepted,u.state AS unit_state,u.manifest_id,CASE WHEN octet_length(u.metadata->>'started_at')<=64 THEN u.metadata->>'started_at' END AS started_at,CASE WHEN octet_length(u.metadata->>'first_read_at')<=64 THEN u.metadata->>'first_read_at' END AS first_read_at,p.sealed AS manifest_sealed FROM daily_security_feature f LEFT JOIN direct_input_member m ON m.unit_id=f.current_input_unit AND m.ordinal=f.current_member_ordinal LEFT JOIN direct_input_unit u ON u.id=m.unit_id LEFT JOIN direct_input_manifest p ON p.id=u.manifest_id WHERE f.run_id=$1 AND f.security_id=ANY($2) ORDER BY f.security_id")
            .bind(report.market_run_id).bind(&selected).fetch_all(&mut **tx).await?;
        if receipts.len() != features.len() {
            return Err(conflict("outcome_receipt_count").into());
        }
        // Each source_key is constrained to 1 KiB, with small UUID/hash/time columns.
        budget.charge(
            i64::try_from(receipts.len() * 2048).map_err(|_| conflict("outcome_receipt_budget"))?,
        )?;
        for ((feature, hash), receipt) in features.into_iter().zip(receipts) {
            if receipt.try_get::<String, _>("security_id")? != feature.security_id {
                return Err(conflict("outcome_receipt_order").into());
            }
            let quote = quote(&feature, report, &receipt)?;
            let residual = feature.residuals.iter().find(|r| {
                r.date == feature.session_date
                    && r.fit.is_some()
                    && feature.source_status == "accepted"
            });
            after.clone_from(&feature.security_id);
            observations.push(OutcomeSecurityInput {
                security_id: feature.security_id,
                quote,
                derived: Some(OutcomeDerived {
                    feature_hash: hash,
                    residual: residual.and_then(|r| r.residual.clone()),
                    z: residual.and_then(|r| r.z.clone()),
                    amount_baseline_cny: feature.activity.median_amount,
                }),
                actions: None,
                special: None,
            });
        }
    }
    Ok(OutcomeDailyInput {
        session_date: report.session_date,
        report: Some(OutcomeReportSource {
            report_id: report.id,
            report_hash: report.content_hash.clone(),
            input_manifest_id: report.input_manifest_id,
            as_of: report.as_of,
            analysis_policy_hash: analysis_policy_hash(request)?,
            calendar_hash: content_hash(&request.calendar)?,
        }),
        observations,
        benchmark: None,
    })
}

pub(super) async fn manifest_receipt(
    tx: &mut Transaction<'_, Postgres>,
    id: Uuid,
) -> Result<DateTime<Utc>> {
    let row = sqlx::query("SELECT m.expected_units,count(u.id) AS units,count(u.metadata->>'first_read_at') AS received,count(u.metadata->>'started_at') AS started FROM direct_input_manifest m LEFT JOIN direct_input_unit u ON u.manifest_id=m.id AND u.state='sealed' WHERE m.id=$1 AND m.sealed GROUP BY m.expected_units")
        .bind(id).fetch_optional(&mut **tx).await?.ok_or(AppError::NotFound)?;
    let expected = i64::from(row.try_get::<i32, _>("expected_units")?);
    if row.try_get::<i64, _>("units")? != expected
        || row.try_get::<i64, _>("received")? != expected
        || row.try_get::<i64, _>("started")? != expected
    {
        return Err(conflict("outcome_manifest_completeness").into());
    }
    let rows = sqlx::query("SELECT CASE WHEN octet_length(metadata->>'first_read_at')<=64 THEN metadata->>'first_read_at' END AS first_read_at,CASE WHEN octet_length(metadata->>'started_at')<=64 THEN metadata->>'started_at' END AS started_at FROM direct_input_unit WHERE manifest_id=$1 AND state='sealed' ORDER BY ordinal LIMIT 257").bind(id).fetch_all(&mut **tx).await?;
    let mut latest = None;
    for row in rows {
        let received = timestamp(&row, "first_read_at")?;
        if received < timestamp(&row, "started_at")? {
            return Err(conflict("outcome_manifest_reception").into());
        }
        latest = Some(latest.map_or(received, |old: DateTime<Utc>| old.max(received)));
    }
    latest.ok_or_else(|| conflict("outcome_manifest_reception").into())
}

/// Overlap is checked against every actual report; explicit calendar configuration
/// retains its exploratory qualification even when it extends the observed window.
pub(super) fn compatible_calendar(
    calendar: &crate::domain::market_rules::CalendarSnapshot,
    request: &DailyReportRequest,
) -> Result<()> {
    calendar.validate()?;
    if calendar.source != request.calendar.source
        || request
            .calendar
            .days
            .iter()
            .any(|(date, open)| calendar.days.get(date).is_some_and(|value| value != open))
    {
        return Err(conflict("outcome_calendar_overlap").into());
    }
    Ok(())
}
