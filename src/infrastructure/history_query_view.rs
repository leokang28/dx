//! A query selects a fixed immutable day prefix inside the caller's read snapshot.
use super::history_runs::typed;
use crate::{
    application::{
        error::{AppError, Result},
        history_inputs::{capacity, conflict},
        history_queries::{
            HistoryDayIndex, HistoryReadContext, HistoryRuleHashes, HistoryView, HistoryViewRequest,
        },
    },
    domain::{
        episode_contract::{EpisodeRules, digest},
        error::DomainError,
        history_rules::HistoryRules,
        outcome_rules::OutcomeRules,
        state_rules::StateRules,
        time::{Mode, validate_timestamp},
    },
};
use chrono::{DateTime, Utc};
use sqlx::{Postgres, Row, Transaction};

pub(super) fn charge(remaining: &mut usize, bytes: i64, maximum: usize) -> Result<()> {
    let bytes = usize::try_from(bytes).map_err(|_| capacity("history_query_bytes"))?;
    if bytes > maximum {
        return Err(capacity("history_query_bytes").into());
    }
    *remaining = remaining
        .checked_sub(bytes)
        .ok_or_else(|| capacity("history_query_bytes"))?;
    Ok(())
}

pub(super) fn count(value: i32) -> Result<usize> {
    usize::try_from(value).map_err(|_| conflict("history_query_count").into())
}

pub(super) async fn view(
    tx: &mut Transaction<'_, Postgres>,
    request: &HistoryViewRequest,
) -> Result<HistoryView> {
    request.validate()?;
    // Read scalar identity and sizes first. No frozen source body or live worker
    // clock participates in the prefix identity.
    let row = sqlx::query(
        "SELECT j.kind,j.state,j.checkpoint,j.total_units,j.build_fingerprint,
                (j.progress_state#>>'{cursor,day_index}')::int AS progress_day,
                j.request_payload->>'input_hash' AS input_hash,
                j.request_payload#>>'{frozen_input,mode}' AS frozen_mode,
                (j.request_payload#>>'{frozen_input,input_manifest_id}')::uuid=j.manifest_id AS same_manifest,
                jsonb_array_length(j.request_payload#>'{request,sources}') AS requested_days,
                jsonb_array_length(j.request_payload#>'{frozen_input,days}') AS frozen_days,
                octet_length((j.request_payload#>'{request,rules}')::text)::bigint
                  +octet_length((j.request_payload#>'{request,episode_rules}')::text)::bigint
                  +octet_length((j.request_payload#>'{request,state_rules}')::text)::bigint
                  +octet_length((j.request_payload#>'{request,outcome_rules}')::text)::bigint AS rule_bytes
         FROM job j WHERE j.id=$1",
    )
    .bind(request.parent_id)
    .fetch_optional(&mut **tx)
    .await?
    .ok_or(AppError::NotFound)?;
    let expected = count(row.try_get("total_units")?)?;
    let checkpoint = count(row.try_get("checkpoint")?)?;
    let mode_str: Option<String> = row.try_get("frozen_mode")?;
    let mode: Mode = typed(serde_json::Value::String(
        mode_str.ok_or_else(|| conflict("history_query_parent"))?,
    ))?;
    if row.try_get::<String, _>("kind")? != "theme_history"
        || !(1..=63).contains(&expected)
        || checkpoint > expected
        || row.try_get::<Option<i32>, _>("progress_day")? != Some(checkpoint as i32)
        || row.try_get::<Option<bool>, _>("same_manifest")? != Some(true)
        || row.try_get::<Option<i32>, _>("requested_days")? != Some(expected as i32)
        || row.try_get::<Option<i32>, _>("frozen_days")? != Some(expected as i32)
        || (row.try_get::<String, _>("state")? == "succeeded") != (checkpoint == expected)
    {
        return Err(conflict("history_query_parent").into());
    }
    let mut rule_budget = HistoryRules::baseline().maximum_request_bytes * 2;
    charge(
        &mut rule_budget,
        row.try_get::<Option<i64>, _>("rule_bytes")?
            .ok_or_else(|| conflict("history_query_rules"))?,
        HistoryRules::baseline().maximum_request_bytes * 2,
    )?;
    let rules = sqlx::query(
        "SELECT request_payload#>'{request,rules}' AS history,
                request_payload#>'{request,episode_rules}' AS episode,
                request_payload#>'{request,state_rules}' AS state,
                request_payload#>'{request,outcome_rules}' AS outcome
         FROM job WHERE id=$1",
    )
    .bind(request.parent_id)
    .fetch_one(&mut **tx)
    .await?;
    let history: HistoryRules = typed(rules.try_get("history")?)?;
    let episode: EpisodeRules = typed(rules.try_get("episode")?)?;
    let state: StateRules = typed(rules.try_get("state")?)?;
    let outcome: OutcomeRules = typed(rules.try_get("outcome")?)?;
    if state != StateRules::history_compatible() {
        return Err(conflict("history_query_state_rules").into());
    }
    let rule_hashes = HistoryRuleHashes {
        history: history.content_hash()?,
        episode: episode.content_hash()?,
        state: state.content_hash()?,
        outcome: outcome.content_hash()?,
    };
    let sources = sqlx::query(
        "SELECT (s.ord - 1)::int AS ordinal,
                (s.elem->>'as_of')::timestamptz AS as_of,
                j.request_payload->'source_hashes'->>(s.ord - 1)::int AS content_hash,
                (j.request_payload#>'{request,sources}'->(s.ord - 1)::int->>'as_of')::timestamptz AS requested_as_of,
                (j.request_payload#>'{request,sources}'->(s.ord - 1)::int->>'evidence_run_id')::uuid
                  =(s.elem->>'evidence_run_id')::uuid AS same_evidence
         FROM job j, jsonb_array_elements(j.request_payload#>'{frozen_input,days}') WITH ORDINALITY AS s(elem, ord)
         WHERE j.id=$1 ORDER BY s.ord LIMIT 64",
    )
    .bind(request.parent_id)
    .fetch_all(&mut **tx)
    .await?;
    let rows = sqlx::query(
        "SELECT d.ordinal AS day_index,d.content_hash,
                jsonb_array_length(d.content->'states') AS state_count,
                jsonb_array_length(d.content->'outcomes') AS outcome_count,
                p.content_hash AS day_plan_hash,
                jsonb_array_length(p.content#>'{targets,retirements}') AS retirement_count
         FROM job_unit_receipt d
         LEFT JOIN job_unit_receipt p
           ON p.job_id=d.job_id AND p.unit_kind='history_day_plan' AND p.ordinal=d.ordinal
         WHERE d.job_id=$1 AND d.unit_kind='history_day'
         ORDER BY d.ordinal LIMIT 64",
    )
    .bind(request.parent_id)
    .fetch_all(&mut **tx)
    .await?;
    if sources.len() != expected || rows.len() != checkpoint {
        return Err(conflict("history_query_inventory").into());
    }
    let mut times = Vec::with_capacity(expected);
    let mut hashes = Vec::with_capacity(expected);
    for (index, source) in sources.iter().enumerate() {
        let at: DateTime<Utc> = source.try_get("as_of")?;
        let hash: String = source
            .try_get::<Option<String>, _>("content_hash")?
            .ok_or_else(|| conflict("history_query_sources"))?;
        validate_timestamp(at, "history_source_as_of")?;
        if source.try_get::<i32, _>("ordinal")? != index as i32
            || source.try_get::<Option<DateTime<Utc>>, _>("requested_as_of")? != Some(at)
            || source.try_get::<Option<bool>, _>("same_evidence")? != Some(true)
            || times.last().is_some_and(|previous| *previous >= at)
            || !digest(&hash)
        {
            return Err(conflict("history_query_sources").into());
        }
        times.push(at);
        hashes.push(hash);
    }
    let mut days = Vec::with_capacity(checkpoint);
    for (index, day) in rows.iter().enumerate() {
        if day.try_get::<i32, _>("day_index")? != index as i32 {
            return Err(conflict("history_query_days").into());
        }
        let item = HistoryDayIndex {
            day_index: index,
            as_of: times[index],
            source_hash: hashes[index].clone(),
            day_plan_hash: day
                .try_get::<Option<String>, _>("day_plan_hash")?
                .ok_or_else(|| conflict("history_query_day_plan"))?,
            content_hash: day.try_get("content_hash")?,
            states: count(day.try_get("state_count")?)?,
            outcomes: count(day.try_get("outcome_count")?)?,
            retirements: count(
                day.try_get::<Option<i32>, _>("retirement_count")?
                    .ok_or_else(|| conflict("history_query_day_plan"))?,
            )?,
        };
        item.validate()?;
        days.push(item);
    }
    let through = request
        .through_day
        .unwrap_or_else(|| checkpoint.saturating_sub(1));
    if checkpoint == 0 || through >= checkpoint {
        return Err(DomainError::new(
            "not_ready",
            "history_prefix",
            "requested history day has not been completely published",
        )
        .into());
    }
    days.truncate(through + 1);
    let mut result = HistoryView {
        context: HistoryReadContext {
            parent_id: request.parent_id,
            through_day: through,
            as_of: request.as_of,
            mode,
            input_hash: row.try_get("input_hash")?,
            rule_hashes,
            prefix_hash: String::new(),
        },
        build_fingerprint: row.try_get("build_fingerprint")?,
        requested_first_as_of: times[0],
        requested_last_as_of: times[expected - 1],
        expected_days: expected,
        partial: through + 1 < expected,
        days,
        limitations: vec![
            "exploratory 历史回放；规则阈值未经独立样本外校准，不构成有效预测或交易建议".into(),
            "固定前缀只包含所选已完成日；未来结果保持当时封存版本，查询时钟不重新成熟标签".into(),
            "缺失行情、公司行动、基准及历史属性按原子结果保留限制，不补造事实".into(),
        ],
    };
    result.context.prefix_hash = result.fingerprint_prefix()?;
    result.validate()?;
    Ok(result)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn transfer_budget_rejects_negative_per_document_and_cumulative_excess() {
        let mut remaining = 10;
        charge(&mut remaining, 6, 6).unwrap();
        charge(&mut remaining, 4, 6).unwrap();
        assert_eq!(remaining, 0);
        for (initial, bytes, maximum) in [(10, -1, 10), (10, 7, 6), (3, 4, 6)] {
            let mut remaining = initial;
            assert_eq!(
                charge(&mut remaining, bytes, maximum).unwrap_err().code(),
                "capacity_exceeded"
            );
            assert_eq!(remaining, initial);
        }
        assert!(count(-1).is_err());
    }
}
