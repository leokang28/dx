//! Explicit sealed sources are frozen once; no latest selector or live price refit is used.
use super::{
    calendar_source::CalendarWindow,
    facts::PgStore,
    outcome_context_sources::{MemberSelection, confirmed, future_state},
    outcome_sources::{analysis_policy_hash, compatible_calendar, daily_facts, manifest_receipt},
    state_sources::{SourceBudget, decode, market_parent, report_source, snapshot, source_day},
};
use crate::{
    application::{
        error::{AppError, Result},
        outcome_inputs::{OutcomeSourceLink, OutcomeSourceRepository, PreparedOutcomeInput},
    },
    domain::{
        episode_inputs::EpisodeCoverageStatus,
        outcome_context::{OutcomeContexts, OutcomeDynamicInput},
        outcome_inputs::OutcomeInputs,
        outcome_plan::{
            AvailableClose, OutcomeBenchmark, OutcomeCandidate, OutcomeCore, OutcomePlan, conflict,
            session_close,
        },
        outcome_request::{OutcomeRunRequest, OutcomeSourceRequest},
        outcome_result::OutcomeResult,
        outcome_version::{OutcomeData, OutcomePrevious, OutcomeRevisionKind, OutcomeVersion},
        policy::content_hash,
        record::Provenance,
        state_request::StateSourceRequest,
        time::{TimeEvidence, VersionTimes},
    },
};
use chrono::{Timelike, Utc};
use sqlx::{Postgres, Row, Transaction};
use uuid::Uuid;

async fn previous(
    tx: &mut Transaction<'_, Postgres>,
    id: Uuid,
    budget: &mut SourceBudget,
) -> Result<(OutcomeData, OutcomePlan, OutcomePrevious)> {
    let sizes = sqlx::query(
        "SELECT octet_length((j.request_payload->'request')::text)::bigint AS request_bytes,
                octet_length((j.request_payload->'frozen_input')::text)::bigint AS input_bytes,
                octet_length(r.result::text)::bigint AS result_bytes
         FROM job j JOIN outcome_run r ON r.id=j.id
         WHERE r.id=$1 AND r.sealed",
    )
    .bind(id)
    .fetch_optional(&mut **tx)
    .await?
    .ok_or(AppError::NotFound)?;
    for (key, maximum) in [
        ("request_bytes", 2 * 1024 * 1024),
        ("input_bytes", 256 * 1024 * 1024),
        ("result_bytes", 128 * 1024 * 1024),
    ] {
        let size: i64 = sizes.try_get(key)?;
        budget.charge(size)?;
        if size > maximum {
            return Err(conflict("outcome_previous_size").into());
        }
    }
    let row = sqlx::query(
        "SELECT j.request_payload->'request' AS payload,
                j.request_payload->'frozen_input' AS frozen_input,
                j.request_payload->>'input_hash' AS input_hash,
                r.content_hash,r.result
         FROM job j JOIN outcome_run r ON r.id=j.id
         WHERE r.id=$1 AND r.sealed",
    )
    .bind(id)
    .fetch_one(&mut **tx)
    .await?;
    let request: OutcomeRunRequest = decode(row.try_get("payload")?)?;
    let input: PreparedOutcomeInput = decode(row.try_get("frozen_input")?)?;
    let result: OutcomeResult = decode(row.try_get("result")?)?;
    if input.content_hash(&request)? != row.try_get::<String, _>("input_hash")?
        || result.content_hash != row.try_get::<String, _>("content_hash")?
        || result.content_hash != result.fingerprint()?
        || result.input_hash != input.data.fingerprint(&request.rules)?
        || result.version != input.version
        || result.evaluation_as_of != input.data.input.evaluation_as_of
        || result.plan.content_hash != input.data.input.plan.content_hash
    {
        return Err(conflict("outcome_previous_hash").into());
    }
    let previous = OutcomePrevious {
        run_id: id,
        result_hash: result.content_hash,
        plan_hash: result.plan.content_hash.clone(),
        evaluation_as_of: result.evaluation_as_of,
        visible_from: result.version.visible_from,
        correction_floor: result.version.knowledge_floor(),
    };
    Ok((input.data, result.plan, previous))
}

impl OutcomeSourceRepository for PgStore {
    async fn freeze_outcome_input(
        &self,
        request: &OutcomeRunRequest,
    ) -> Result<PreparedOutcomeInput> {
        request.validate()?;
        let mut tx = self.pool.begin().await?;
        sqlx::query("SET TRANSACTION ISOLATION LEVEL REPEATABLE READ, READ ONLY")
            .execute(&mut *tx)
            .await?;
        sqlx::query("SET LOCAL statement_timeout='30s'")
            .execute(&mut *tx)
            .await?;
        let mut budget = SourceBudget::new();
        let prior = if let Some(prior) = &request.previous {
            Some(previous(&mut tx, prior.run_id, &mut budget).await?)
        } else {
            None
        };
        let trigger = source_day(
            &mut tx,
            &StateSourceRequest {
                episode_run_id: request.episode_run_id,
                as_of: request.trigger_as_of,
                member_run_id: None,
            },
            &mut budget,
        )
        .await?;
        let anchor = snapshot(&mut tx, trigger.id, &request.episode_id, &mut budget)
            .await?
            .ok_or(AppError::NotFound)?;
        if content_hash(&anchor.context)? != content_hash(&trigger.context)? {
            return Err(conflict("outcome_trigger_context").into());
        }
        compatible_calendar(&request.calendar, &trigger.report_request)?;
        let trigger_context = trigger.context.clone();
        let trigger_report = trigger.report.clone();
        let policy = analysis_policy_hash(&trigger.report_request)?;
        let core = if let Some(id) = request.core_member_run_id {
            let (run, members) = confirmed(
                &mut tx,
                MemberSelection {
                    id,
                    as_of: request.trigger_as_of,
                    current: false,
                },
                &trigger,
                &anchor.observation.origin,
                &request.calendar,
                &mut budget,
            )
            .await?;
            Some(OutcomeCore {
                member_run_id: id,
                source_hash: run
                    .content_hash
                    .ok_or_else(|| conflict("outcome_core_hash"))?,
                as_of: run.context.as_of,
                securities: members
                    .into_iter()
                    .filter(|m| {
                        m.core
                            && anchor
                                .observation
                                .members
                                .binary_search(&m.security_id)
                                .is_ok()
                    })
                    .map(|m| m.security_id)
                    .collect(),
            })
        } else {
            None
        };
        let mut selected = request.sources.clone();
        if let Some(selected) = selected.iter().find(|s| s.as_of == request.trigger_as_of) {
            if selected.report_id != trigger_report.id
                || selected.episode_run_id != Some(trigger.id)
            {
                return Err(conflict("outcome_trigger_selection").into());
            }
        } else {
            selected.insert(
                0,
                OutcomeSourceRequest {
                    report_id: trigger_report.id,
                    as_of: request.trigger_as_of,
                    episode_run_id: Some(trigger.id),
                    member_run_id: None,
                    state_run_id: None,
                },
            );
        }
        if selected.len() > request.rules.maximum_source_days {
            return Err(crate::domain::outcome_plan::capacity("outcome_sources").into());
        }
        let mut trigger = Some(trigger);
        let mut days = Vec::new();
        let mut links = Vec::new();
        let mut contexts = OutcomeContexts::default();
        let mut last_episode = request.episode_run_id;
        let mut current_origin = anchor.observation.origin.clone();
        for selected in &selected {
            let episode = if let Some(id) = selected.episode_run_id {
                let source = if id == request.episode_run_id {
                    trigger
                        .take()
                        .ok_or_else(|| conflict("outcome_duplicate_trigger"))?
                } else {
                    // Resolve episode ancestry inside the SAME REPEATABLE READ transaction
                    // (fixes pool-starvation deadlock & RR snapshot violation).
                    let is_descendant: bool = sqlx::query_scalar(
                        "WITH RECURSIVE chain AS (
                            SELECT id,previous_run_id,0 AS depth FROM episode_run WHERE id=$1 AND sealed
                            UNION ALL
                            SELECT p.id,p.previous_run_id,c.depth+1 FROM episode_run p
                            JOIN chain c ON p.id=c.previous_run_id
                            WHERE p.sealed AND c.depth<$2
                         ) SELECT EXISTS(SELECT 1 FROM chain WHERE id=$3)",
                    )
                    .bind(id)
                    .bind(super::episode_history::MAX_HISTORY_SESSIONS as i32)
                    .bind(last_episode)
                    .fetch_one(&mut *tx)
                    .await?;
                    if !is_descendant {
                        return Err(conflict("outcome_episode_branch").into());
                    }
                    source_day(
                        &mut tx,
                        &StateSourceRequest {
                            episode_run_id: id,
                            as_of: selected.as_of,
                            member_run_id: selected.member_run_id,
                        },
                        &mut budget,
                    )
                    .await?
                };
                if source.context.chain_id != trigger_context.chain_id
                    || source.context.policy_hash != trigger_context.policy_hash
                    || source.context.sequence < trigger_context.sequence
                    || source.report.id != selected.report_id
                {
                    return Err(conflict("outcome_episode_branch").into());
                }
                Some(source)
            } else {
                None
            };
            let (report, report_request) = if let Some(episode) = &episode {
                (episode.report.clone(), episode.report_request.clone())
            } else {
                let (report, request) =
                    report_source(&mut tx, selected.report_id, &mut budget).await?;
                market_parent(&mut tx, &report, &request).await?;
                (report, request)
            };
            if report.as_of != selected.as_of
                || report.mode != trigger_report.mode
                || analysis_policy_hash(&report_request)? != policy
            {
                return Err(conflict("outcome_report_policy").into());
            }
            compatible_calendar(&request.calendar, &report_request)?;
            let day = daily_facts(
                &mut tx,
                &report,
                &report_request,
                &anchor.observation.members,
                &mut budget,
            )
            .await?;
            if let Some(source) = episode {
                last_episode = source.id;
                let discovered =
                    snapshot(&mut tx, source.id, &request.episode_id, &mut budget).await?;
                if let Some(discovered) = &discovered
                    && content_hash(&discovered.context)? != content_hash(&source.context)?
                {
                    return Err(conflict("outcome_discovery_context").into());
                }
                if let Some(discovered) = &discovered {
                    if discovered.observation.provenance != anchor.observation.provenance {
                        return Err(conflict("outcome_discovery_provenance").into());
                    }
                    current_origin = discovered.observation.origin.clone();
                }
                let (confirmed_members, member_hash) = if let Some(id) = selected.member_run_id {
                    let (run, rows) = confirmed(
                        &mut tx,
                        MemberSelection {
                            id,
                            as_of: source.context.as_of,
                            current: true,
                        },
                        &source,
                        &current_origin,
                        &request.calendar,
                        &mut budget,
                    )
                    .await?;
                    (
                        rows.into_iter().map(|m| m.security_id).collect(),
                        run.content_hash,
                    )
                } else {
                    (vec![], None)
                };
                contexts.dynamic.push(OutcomeDynamicInput {
                    session_date: report.session_date,
                    as_of: report.as_of,
                    episode_id: request.episode_id.clone(),
                    episode_run_id: source.id,
                    episode_run_hash: source.hash,
                    discovery_complete: source.coverage.for_origin(&current_origin)
                        == EpisodeCoverageStatus::Complete,
                    discovered: discovered
                        .map(|s| s.observation.members)
                        .unwrap_or_default(),
                    member_run_id: selected.member_run_id,
                    member_source_hash: member_hash,
                    confirmation_complete: selected.member_run_id.is_some(),
                    confirmed: confirmed_members,
                });
                if let Some(id) = selected.state_run_id {
                    contexts.states.push(
                        future_state(&mut tx, id, selected.as_of, source.id, &mut budget).await?,
                    );
                }
            }
            links.push(OutcomeSourceLink {
                report_id: report.id,
                report_hash: report.content_hash.clone(),
                as_of: report.as_of,
                episode_run_id: selected.episode_run_id,
                member_run_id: selected.member_run_id,
                state_run_id: selected.state_run_id,
            });
            days.push(day);
        }
        let trigger_day = days
            .first()
            .ok_or_else(|| conflict("outcome_trigger_day"))?;
        let receipt = manifest_receipt(&mut tx, trigger_report.input_manifest_id).await?;
        let complete = trigger_day
            .observations
            .iter()
            .filter(|r| r.quote.is_some())
            .count()
            == anchor.observation.members.len();
        let snapshot_hash = content_hash(&anchor)?;
        let plan = if let Some((_, plan, _)) = &prior {
            plan.clone()
        } else {
            OutcomePlan::new(OutcomeCandidate {
                episode_run_id: request.episode_run_id, snapshot_id: anchor.snapshot_id, snapshot_hash,
                episode_id: request.episode_id.clone(), report_id: trigger_report.id, report_hash: trigger_report.content_hash.clone(), input_manifest_id: trigger_report.input_manifest_id,
                trigger_at: request.trigger_as_of, session_date: trigger_report.session_date, mode: trigger_report.mode, provenance: anchor.observation.provenance,
                policy_hash: trigger_context.policy_hash, analysis_policy_hash: policy, benchmark: OutcomeBenchmark::Unavailable { reason: "source_has_no_total_return_index_benchmark".into() },
                state_hash: contexts.states.iter().find(|s| s.snapshot.frame.as_of == request.trigger_as_of).map(|s| s.snapshot.content_hash.clone()), core, securities: anchor.observation.members,
            }, request.calendar.clone(), vec![AvailableClose { session_date: trigger_report.session_date, times: VersionTimes { version_published_at: TimeEvidence::Unverified { at: session_close(trigger_report.session_date)?, reason: "stable final daily exploratory close anchor; publication unverified".into() }, version_first_seen_at: TimeEvidence::Missing { reason: "original first publication observation unavailable".into() }, ingested_at: receipt }, source_hash: trigger_report.content_hash, complete_prices: complete }], &request.rules)?
        };
        let mut input = OutcomeInputs {
            plan,
            evaluation_as_of: request.evaluation_as_of,
            days,
        };
        let dates = input.path_dates(&request.rules)?;
        contexts.dynamic.retain(|d| dates.contains(&d.session_date));
        contexts
            .states
            .retain(|s| dates.contains(&s.snapshot.frame.session_date));
        if input.plan.candidate.provenance == Provenance::Source {
            for date in &dates {
                CalendarWindow {
                    from: *date,
                    to: date
                        .succ_opt()
                        .ok_or_else(|| conflict("outcome_calendar_range"))?,
                }
                .validate()?;
            }
        }
        tx.commit().await?;
        let now = Utc::now();
        let frozen_at = now
            .with_nanosecond(now.timestamp_subsec_micros() * 1000)
            .ok_or_else(|| conflict("outcome_freeze_time"))?;
        let kind = request
            .previous
            .as_ref()
            .map_or(OutcomeRevisionKind::Initial, |p| p.kind);
        if kind == OutcomeRevisionKind::Correction {
            input.evaluation_as_of = input.evaluation_as_of.max(frozen_at);
        }
        let data = OutcomeData { input, contexts };
        let version = OutcomeVersion {
            kind,
            previous: prior.as_ref().map(|(_, _, previous)| previous.clone()),
            visible_from: data.input.evaluation_as_of,
            correction_known_at: (kind == OutcomeRevisionKind::Correction).then_some(frozen_at),
            reason: request.revision_reason.clone(),
        };
        if let Some((prior, _, _)) = &prior {
            version.validate_transition(prior, &data, &request.rules)?;
        }
        let prepared = PreparedOutcomeInput {
            input_manifest_id: data.input.plan.candidate.input_manifest_id,
            build_fingerprint: crate::BUILD_FINGERPRINT.into(),
            source_as_of: request.evaluation_as_of,
            frozen_at,
            data,
            version,
            sources: links,
        };
        prepared.validate(request)?;
        Ok(prepared)
    }
}
