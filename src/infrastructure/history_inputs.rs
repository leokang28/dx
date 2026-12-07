//! Read sealed daily bodies once, then freeze mutable relation selection in one snapshot.
use super::{
    facts::PgStore,
    state_sources::{self, SourceBudget},
    theme_evidence,
};
use crate::{
    application::{
        episode_context::{episode_policy_hash, source_context},
        episode_inputs::EpisodeSourceRepository,
        error::{AppError, Result},
        history_inputs::{
            HistoryDaySource, HistoryMemberSource, HistoryPreviousEpisode, HistorySourceRepository,
            PreparedHistoryInput, capacity, conflict, merge_calendar,
        },
        theme_runs::ThemeRepository,
    },
    domain::{
        daily_report::{CandidateReport, DailyReportRequest},
        episode_contract::{EpisodeContext, digest},
        history_request::HistoryRunRequest,
        member_request::MemberRunRequest,
        member_result::MemberCounts,
        member_rules::MemberRules,
        member_window::residual_contract,
        news_result::EventRelationRequest,
        policy::content_hash,
        record::Provenance,
        state_request::StateSourceRequest,
        time::Mode,
    },
};
use chrono::{DateTime, NaiveDate, Utc};
use serde::{Serialize, de::DeserializeOwned};
use sqlx::{Postgres, Row, Transaction};
use std::collections::{BTreeMap, BTreeSet};
use uuid::Uuid;

fn decode<T: DeserializeOwned>(value: serde_json::Value) -> Result<T> {
    serde_json::from_value(value).map_err(|_| conflict("history_source_content").into())
}
fn encoded_size(value: &impl Serialize) -> Result<usize> {
    struct Size(usize);
    impl std::io::Write for Size {
        fn write(&mut self, bytes: &[u8]) -> std::io::Result<usize> {
            self.0 = self
                .0
                .checked_add(bytes.len())
                .ok_or_else(|| std::io::Error::other("size"))?;
            Ok(bytes.len())
        }
        fn flush(&mut self) -> std::io::Result<()> {
            Ok(())
        }
    }
    let mut size = Size(0);
    serde_json::to_writer(&mut size, value).map_err(|_| conflict("history_encoding"))?;
    Ok(size.0)
}
struct MetadataBudget {
    remaining: usize,
}
impl MetadataBudget {
    // Count disjoint metadata pieces before retaining them. Wrapper punctuation
    // is checked by PreparedHistoryInput's exact final compact encoding check.
    fn charge(&mut self, value: &impl Serialize) -> Result<()> {
        self.remaining = self
            .remaining
            .checked_sub(encoded_size(value)?)
            .ok_or_else(|| capacity("history_metadata_bytes"))?;
        Ok(())
    }
}

async fn report(
    tx: &mut Transaction<'_, Postgres>,
    id: Uuid,
    budget: &mut SourceBudget,
) -> Result<(CandidateReport, DailyReportRequest)> {
    let bytes: i64 = sqlx::query_scalar(
        "SELECT octet_length(to_jsonb(r)::text)::bigint FROM candidate_report r WHERE id=$1 AND sealed",
    ).bind(id).fetch_optional(&mut **tx).await?.ok_or(AppError::NotFound)?;
    budget.charge(bytes)?;
    if bytes > 2 * crate::domain::episode_contract::EpisodeRules::baseline().max_input_bytes as i64
    {
        return Err(capacity("history_report_bytes").into());
    }
    let (report, request) = state_sources::report_source(tx, id, budget).await?;
    state_sources::market_parent(tx, &report, &request).await?;
    let valid: bool = sqlx::query_scalar(
        "SELECT EXISTS(SELECT 1 FROM news_discovery_run n JOIN direct_input_manifest d ON d.id=$2 WHERE n.id=$1 AND n.sealed AND d.sealed AND n.input_manifest_id=d.id AND n.content_hash=$3 AND d.content_hash=$4 AND n.as_of=$5 AND n.mode=$6 AND n.rule_hash=$7 AND n.dictionary_hash=$8)",
    ).bind(report.news_run_id).bind(report.input_manifest_id)
        .bind(&report.summary.news_content_hash).bind(&report.summary.input_content_hash)
        .bind(report.as_of).bind(match report.mode {
            Mode::StrictLive => "strict_live",
            Mode::HistoricalPublic => "historical_public",
            Mode::Exploratory => "exploratory",
        })
        .bind(request.news_rules.fingerprint()?).bind(content_hash(&request.dictionary)?)
        .fetch_one(&mut **tx).await?;
    if !valid {
        return Err(conflict("history_report_components").into());
    }
    Ok((report, request))
}

async fn member(
    tx: &mut Transaction<'_, Postgres>,
    id: Uuid,
    day: &HistoryDaySource,
    prior: bool,
    budget: &mut SourceBudget,
    calendars: &mut BTreeMap<NaiveDate, bool>,
    calendar_source: &str,
) -> Result<HistoryMemberSource> {
    let metadata_size: i64 = sqlx::query_scalar(
        "SELECT octet_length(to_jsonb(r)::text)::bigint FROM theme_member_run r WHERE id=$1 AND sealed",
    ).bind(id).fetch_optional(&mut **tx).await?.ok_or(AppError::NotFound)?;
    budget.charge(metadata_size)?;
    if metadata_size > 1024 * 1024 {
        return Err(capacity("history_member_metadata").into());
    }
    let (run, rows) = state_sources::membership(tx, id, budget).await?;
    let payload_size: i64 = sqlx::query_scalar(
        "SELECT octet_length(request_payload::text)::bigint FROM job WHERE id=$1 AND kind='theme_members'",
    )
    .bind(id)
    .fetch_one(&mut **tx)
    .await?;
    budget.charge(payload_size)?;
    if payload_size > 65536 {
        return Err(capacity("history_member_request").into());
    }
    let request: MemberRunRequest = decode(
        sqlx::query_scalar("SELECT request_payload FROM job WHERE id=$1 AND kind='theme_members'")
            .bind(id)
            .fetch_one(&mut **tx)
            .await?,
    )?;
    // Do not execute MemberRunRequest::validate: older sealed numerical builds
    // are valid sources. Compare their recorded environment to their own reports.
    request.rules.validate()?;
    run.frozen_context.origin.validate()?;
    let (evaluation, evaluation_request) = report(tx, run.evaluation_report_id, budget).await?;
    let (freeze, freeze_request) = report(tx, run.freeze_report_id, budget).await?;
    merge_calendar(calendars, calendar_source, &evaluation_request.calendar)?;
    merge_calendar(calendars, calendar_source, &freeze_request.calendar)?;
    let evidence_bytes: i64 = sqlx::query_scalar(
        "SELECT octet_length(to_jsonb(r)::text)::bigint FROM theme_evidence_run r WHERE id=$1 AND sealed",
    ).bind(run.evidence_run_id).fetch_optional(&mut **tx).await?.ok_or(AppError::NotFound)?;
    budget.charge(evidence_bytes)?;
    if evidence_bytes > 128 * 1024 {
        return Err(capacity("history_member_evidence_bytes").into());
    }
    let evidence = theme_evidence::run(
        sqlx::query("SELECT * FROM theme_evidence_run WHERE id=$1 AND sealed")
            .bind(run.evidence_run_id)
            .fetch_optional(&mut **tx)
            .await?
            .ok_or(AppError::NotFound)?,
    )?;
    evidence.validate_read(&run.frozen_context.evidence_context)?;
    run.context.validate_report(&evaluation)?;
    run.frozen_context.freeze_context.validate_report(&freeze)?;
    let has_origin: bool = sqlx::query_scalar(
        "SELECT EXISTS(SELECT 1 FROM theme_observation WHERE run_id=$1 AND theme_id=$2)",
    )
    .bind(run.evidence_run_id)
    .bind(&run.theme_id)
    .fetch_one(&mut **tx)
    .await?;
    let rule = MemberRules::baseline();
    let policy_hash = episode_policy_hash(&evaluation_request)?;
    let return_hash = content_hash(&evaluation_request.return_policy)?;
    let residual_hash = residual_contract(&evaluation_request.market_rules)?;
    if !has_origin
        || run.theme_id != run.frozen_context.origin.theme_id()?
        || request.evidence_run_id != run.evidence_run_id
        || request.theme_id != run.theme_id
        || request.freeze_report_id != run.freeze_report_id
        || request.evaluation_report_id != run.evaluation_report_id
        || request.previous_member_run_id != run.previous_member_run_id
        || content_hash(&request.evaluation_context)? != content_hash(&run.context)?
        || run.rule_version != rule.version
        || run.rule_hash != rule.content_hash()?
        || run.content_hash.as_deref() != Some(run.prepared_hash.as_str())
        || run
            .summary
            .as_ref()
            .is_none_or(|summary| summary.counts != MemberCounts::from_rows(&rows))
        || run.context.mode != day.mode
        || evidence.context.mode != day.mode
        || evidence.context.as_of > freeze.as_of
        || freeze.as_of > evaluation.as_of
        || freeze.session_date > evaluation.session_date
        || evidence.content_hash.as_deref()
            != Some(run.frozen_context.evidence_content_hash.as_str())
        || run.frozen_context.freeze_report_hash != freeze.content_hash
        || run.frozen_context.evaluation_report_hash != evaluation.content_hash
        || run.frozen_context.window.freeze_date != freeze.session_date
        || run.frozen_context.window.evaluation_date != evaluation.session_date
        || run.frozen_context.window.calendar_hash != content_hash(&evaluation_request.calendar)?
        || run.frozen_context.window.return_policy_hash != return_hash
        || run.frozen_context.window.residual_contract_hash != residual_hash
        || return_hash != content_hash(&freeze_request.return_policy)?
        || residual_hash != residual_contract(&freeze_request.market_rules)?
        || request.numeric_environment != evaluation_request.numeric_environment
        || request.numeric_environment != freeze_request.numeric_environment
        || request.numeric_environment != day.numeric_environment
        || policy_hash != day.policy_hash
        || return_hash != day.return_policy_hash
        || residual_hash != day.residual_contract_hash
        || (prior && run.context.as_of >= day.as_of)
        || (!prior
            && (run.context.as_of != day.as_of
                || evaluation.id != day.report_id
                || evaluation.content_hash != day.report_hash))
    {
        return Err(conflict("history_member_source").into());
    }
    let row_hashes = rows
        .iter()
        .map(|row| Ok((row.security_id.as_str(), content_hash(row)?)))
        .collect::<std::result::Result<Vec<_>, crate::domain::error::DomainError>>()?;
    Ok(HistoryMemberSource {
        run_id: id,
        content_hash: run
            .content_hash
            .ok_or_else(|| conflict("history_member_hash"))?,
        origin: run.frozen_context.origin,
        theme_id: run.theme_id,
        as_of: run.context.as_of,
        mode: run.context.mode,
        input_manifest_id: run.context.input_manifest_id,
        input_manifest_hash: evaluation.summary.input_content_hash,
        evidence_run_id: run.evidence_run_id,
        evidence_hash: evidence
            .content_hash
            .ok_or_else(|| conflict("history_member_evidence"))?,
        freeze_report_id: freeze.id,
        freeze_report_hash: freeze.content_hash,
        evaluation_report_id: evaluation.id,
        evaluation_report_hash: evaluation.content_hash,
        rule_version: run.rule_version,
        rule_hash: run.rule_hash,
        policy_hash,
        numeric_environment: request.numeric_environment,
        return_policy_hash: return_hash,
        residual_contract_hash: residual_hash,
        calendar_hash: run.frozen_context.window.calendar_hash,
        member_count: rows.len(),
        rows_hash: content_hash(&row_hashes)?,
    })
}

async fn relations(
    tx: &mut Transaction<'_, Postgres>,
    day: &mut HistoryDaySource,
    input_bytes: &mut usize,
    request: &HistoryRunRequest,
    budget: &mut SourceBudget,
    metadata: &mut MetadataBudget,
) -> Result<()> {
    let event_set: BTreeSet<&str> = day.current_event_ids.iter().map(String::as_str).collect();
    let rel_vals: Vec<serde_json::Value> = sqlx::query_scalar(
        "SELECT relations FROM news_event WHERE jsonb_array_length(relations) > 0",
    )
    .fetch_all(&mut **tx)
    .await?;
    let mut candidate_rels = Vec::new();
    for val in rel_vals {
        for rel in decode::<Vec<super::news_discovery::StoredRelation>>(val)? {
            if (event_set.contains(rel.from_event.as_str())
                || event_set.contains(rel.to_event.as_str()))
                && rel.known_at <= day.as_of
                && rel.effective_at <= day.as_of
            {
                candidate_rels.push(rel);
            }
        }
    }
    candidate_rels.sort_by(|a, b| a.content_hash.cmp(&b.content_hash));
    candidate_rels.dedup_by(|a, b| a.content_hash == b.content_hash);
    if candidate_rels.len() > request.episode_rules.max_event_relations {
        return Err(capacity("history_event_relations").into());
    }
    for rel in candidate_rels {
        let ev_row =
            sqlx::query("SELECT published_at,first_read_at FROM article_evidence WHERE id=$1")
                .bind(rel.evidence_id)
                .fetch_optional(&mut **tx)
                .await?;
        let Some(ev_row) = ev_row else {
            continue;
        };
        let pub_at: DateTime<Utc> = ev_row.try_get("published_at")?;
        let first_read: DateTime<Utc> = ev_row.try_get("first_read_at")?;
        if pub_at > day.as_of {
            continue;
        }
        let relation = EventRelationRequest {
            from_event: rel.from_event,
            to_event: rel.to_event,
            kind: rel.kind,
            evidence_id: rel.evidence_id,
            effective_at: rel.effective_at,
            known_at: rel.known_at,
            reason: rel.reason,
        };
        relation.validate()?;
        if !digest(&relation.from_event)
            || !digest(&relation.to_event)
            || relation.evidence_id.is_nil()
            || content_hash(&relation)? != rel.content_hash
            || relation.known_at < first_read
        {
            return Err(conflict("history_relation_hash_or_time").into());
        }
        let sz = encoded_size(&relation)?;
        budget.charge(sz as i64)?;
        *input_bytes = input_bytes
            .checked_add(sz)
            .ok_or_else(|| capacity("history_day_input_bytes"))?;
        if *input_bytes > request.episode_rules.max_input_bytes {
            return Err(capacity("history_day_input_bytes").into());
        }
        metadata.charge(&rel.content_hash)?;
        day.relation_hashes.push(rel.content_hash);
    }
    Ok(())
}

async fn previous(
    tx: &mut Transaction<'_, Postgres>,
    id: Uuid,
    budget: &mut SourceBudget,
) -> Result<HistoryPreviousEpisode> {
    let size: i64 = sqlx::query_scalar(
        "SELECT octet_length((j.request_payload#>'{frozen_input,context}')::text)::bigint
              + octet_length((j.request_payload#>'{frozen_input,coverage}')::text)::bigint
         FROM episode_run r JOIN job j ON j.id=r.id WHERE r.id=$1 AND r.sealed",
    )
    .bind(id)
    .fetch_optional(&mut **tx)
    .await?
    .ok_or(AppError::NotFound)?;
    budget.charge(size)?;
    if size > 2 * crate::domain::episode_contract::EpisodeRules::baseline().max_input_bytes as i64 {
        return Err(capacity("history_previous_bytes").into());
    }
    let row = sqlx::query(
        "SELECT r.source_run_id,r.input_manifest_id,r.as_of,r.session_date,r.chain_id,r.sequence,
                r.policy_hash,r.build_fingerprint,r.prepared_hash,r.rule_hash,r.expected_frontier,
                j.request_payload#>>'{frozen_input,provenance}' AS provenance
         FROM episode_run r JOIN job j ON j.id=r.id WHERE r.id=$1 AND r.sealed",
    )
    .bind(id)
    .fetch_one(&mut **tx)
    .await?;
    let source = state_sources::source_day(
        tx,
        &StateSourceRequest {
            episode_run_id: id,
            as_of: row.try_get("as_of")?,
            member_run_id: None,
        },
        budget,
    )
    .await?;
    let context: EpisodeContext = source.context;
    if context.source_run_id != row.try_get::<Uuid, _>("source_run_id")?
        || context.input_manifest_id != row.try_get::<Uuid, _>("input_manifest_id")?
        || context.chain_id != row.try_get::<String, _>("chain_id")?
        || context.sequence != row.try_get::<i32, _>("sequence")? as u32
        || context.policy_hash != row.try_get::<String, _>("policy_hash")?
        || context.session_date != row.try_get::<NaiveDate, _>("session_date")?
        || source.hash != row.try_get::<String, _>("prepared_hash")?
        || row.try_get::<String, _>("rule_hash")?
            != crate::domain::episode_contract::EpisodeRules::baseline().content_hash()?
    {
        return Err(conflict("history_previous_metadata").into());
    }
    Ok(HistoryPreviousEpisode {
        run_id: id,
        context,
        content_hash: source.hash,
        provenance: decode(serde_json::Value::String(row.try_get("provenance")?))?,
        frontier: usize::try_from(row.try_get::<i32, _>("expected_frontier")?)
            .map_err(|_| conflict("history_previous_frontier"))?,
        calendar: source.report_request.calendar,
    })
}

async fn freeze(store: &PgStore, request: &HistoryRunRequest) -> Result<PreparedHistoryInput> {
    request.validate()?;
    let mut days: Vec<HistoryDaySource> = Vec::new();
    let mut projected_bytes = Vec::new();
    let mut calendar = request.calendar.days.clone();
    let mut metadata = MetadataBudget {
        remaining: request.rules.maximum_metadata_bytes,
    };
    let mut triggers = 0usize;
    for selected in &request.sources {
        let run = store.theme_run(selected.evidence_run_id).await?;
        if run.context.as_of != selected.as_of {
            return Err(conflict("history_source_as_of").into());
        }
        let source = store.episode_source(run.id, &run.context).await?;
        let context = source_context(&source, None)?;
        let projection = source.project(&context)?;
        merge_calendar(
            &mut calendar,
            &request.calendar.source,
            &source.report_request.calendar,
        )?;
        if days.first().is_some_and(|first| {
            first.policy_hash != context.policy_hash || first.mode != context.mode
        }) {
            return Err(conflict("history_source_policy").into());
        }
        triggers = triggers
            .checked_add(projection.len())
            .ok_or_else(|| capacity("history_triggers"))?;
        if triggers > request.rules.maximum_triggers {
            return Err(capacity("history_triggers").into());
        }
        let day = HistoryDaySource {
            evidence_run_id: run.id,
            evidence_hash: context.source_hash,
            evidence_business_hash: source.business_hash,
            report_id: source.report.id,
            report_hash: source.report.content_hash,
            input_manifest_id: source.report.input_manifest_id,
            input_manifest_hash: source.report.summary.input_content_hash,
            as_of: context.as_of,
            session_date: context.session_date,
            mode: context.mode,
            provenance: Provenance::Source,
            policy_hash: context.policy_hash,
            numeric_environment: source.report_request.numeric_environment,
            calendar_hash: content_hash(&source.report_request.calendar)?,
            return_policy_hash: content_hash(&source.report_request.return_policy)?,
            residual_contract_hash: residual_contract(&source.report_request.market_rules)?,
            calendar: source.report_request.calendar,
            observations: source.observations.len(),
            links: source.links.len(),
            projected_observations: projection.len(),
            projection_hash: content_hash(&projection)?,
            current_event_ids: projection
                .iter()
                .filter_map(|observation| observation.event_id().map(str::to_owned))
                .collect::<BTreeSet<_>>()
                .into_iter()
                .collect(),
            relation_hashes: vec![],
            members: vec![],
        };
        projected_bytes.push(encoded_size(&projection)?);
        metadata.charge(&day)?;
        days.push(day);
        // source and projection bodies are dropped before the next day.
    }
    // All pool-owned repository reads above have finished before taking this
    // connection. Relations and selected members share one consistent snapshot.
    let mut tx = store.pool.begin().await?;
    sqlx::query("SET TRANSACTION ISOLATION LEVEL REPEATABLE READ, READ ONLY")
        .execute(&mut *tx)
        .await?;
    sqlx::query("SET LOCAL statement_timeout='30s'")
        .execute(&mut *tx)
        .await?;
    let frozen_at: DateTime<Utc> = sqlx::query_scalar("SELECT clock_timestamp()")
        .fetch_one(&mut *tx)
        .await?;
    let mut budget = SourceBudget::new();
    for ((day, selected), bytes) in days
        .iter_mut()
        .zip(&request.sources)
        .zip(&mut projected_bytes)
    {
        relations(&mut tx, day, bytes, request, &mut budget, &mut metadata).await?;
        let mut ids = selected.member_run_ids.clone();
        ids.sort_unstable();
        for id in ids {
            let value = member(
                &mut tx,
                id,
                day,
                false,
                &mut budget,
                &mut calendar,
                &request.calendar.source,
            )
            .await?;
            metadata.charge(&value)?;
            day.members.push(value);
        }
    }
    let first = days.first().ok_or_else(|| conflict("history_days"))?;
    let mut prior_members = Vec::new();
    let mut ids = request.prior_member_run_ids.clone();
    ids.sort_unstable();
    for id in ids {
        let value = member(
            &mut tx,
            id,
            first,
            true,
            &mut budget,
            &mut calendar,
            &request.calendar.source,
        )
        .await?;
        metadata.charge(&value)?;
        prior_members.push(value);
    }
    let previous = if let Some(id) = request.previous_episode_run_id {
        let value = previous(&mut tx, id, &mut budget).await?;
        metadata.charge(&value)?;
        Some(value)
    } else {
        None
    };
    let mut prepared = PreparedHistoryInput {
        business_hash: "0".repeat(64),
        build_fingerprint: crate::BUILD_FINGERPRINT.into(),
        frozen_at,
        input_manifest_id: first.input_manifest_id,
        mode: first.mode,
        provenance: first.provenance,
        policy_hash: first.policy_hash.clone(),
        days,
        prior_members,
        previous,
    };
    crate::domain::state_inputs::bounded_encoding(&prepared, request.rules.maximum_metadata_bytes)
        .map_err(|_| capacity("history_metadata_bytes"))?;
    prepared.business_hash = prepared.fingerprint_business(request)?;
    prepared.validate(request)?;
    tx.commit().await?;
    Ok(prepared)
}

impl HistorySourceRepository for PgStore {
    async fn freeze_history_input(
        &self,
        request: &HistoryRunRequest,
    ) -> Result<PreparedHistoryInput> {
        tokio::time::timeout(std::time::Duration::from_secs(300), freeze(self, request))
            .await
            .map_err(|_| AppError::WorkTimeout)?
    }
}
