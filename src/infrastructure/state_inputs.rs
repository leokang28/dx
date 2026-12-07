//! Read one explicitly selected episode branch; never choose latest membership or refit M1 features.
use super::{facts::PgStore, state_sources::*};
use crate::{
    application::{
        error::{AppError, Result},
        state_inputs::{PreparedStateInput, StateSourceRepository},
    },
    domain::{
        episode_inputs::EpisodeCoverageStatus,
        member_result::{MemberCounts, MemberRun},
        member_rules::MemberRules,
        member_window::residual_contract,
        policy::content_hash,
        state_inputs::{StateDailyInput, StateInputs},
        state_projection::project_confirmed,
        state_request::StateRunRequest,
        state_tracking::StateSnapshot,
        theme_evidence::ThemeOrigin,
    },
};
use sqlx::Row;
fn validate_members(
    run: &MemberRun,
    rows: &[crate::domain::member_state::MemberState],
    source: &SourceDay,
    origin: &ThemeOrigin,
    current: bool,
) -> Result<()> {
    if run.frozen_context.origin != *origin
        || run.context.mode != source.context.mode
        || run.rule_hash != MemberRules::baseline().content_hash()?
        || run.frozen_context.window.return_policy_hash
            != content_hash(&source.report_request.return_policy)?
        || run.frozen_context.window.residual_contract_hash
            != residual_contract(&source.report_request.market_rules)?
        || run
            .summary
            .as_ref()
            .is_none_or(|s| s.counts != MemberCounts::from_rows(rows))
    {
        return Err(conflict("state_membership_source"));
    }
    if current {
        if run.context.as_of != source.context.as_of
            || run.evaluation_report_id != source.report.id
            || run.frozen_context.evaluation_report_hash != source.report.content_hash
        {
            return Err(conflict("state_current_members"));
        }
    } else if run.context.as_of >= source.context.as_of {
        return Err(conflict("state_prior_members"));
    }
    Ok(())
}
impl StateSourceRepository for PgStore {
    async fn freeze_state_input(&self, request: &StateRunRequest) -> Result<PreparedStateInput> {
        request.validate()?;
        // Immutable ancestry is bounded and branch-specific, so later unrelated runs cannot enter.
        let ancestry = self
            .state_ancestry(request.sources[0].episode_run_id)
            .await?;
        let mut tx = self.pool.begin().await?;
        sqlx::query("SET TRANSACTION ISOLATION LEVEL REPEATABLE READ, READ ONLY")
            .execute(&mut *tx)
            .await?;
        sqlx::query("SET LOCAL statement_timeout='30s'")
            .execute(&mut *tx)
            .await?;
        let mut budget = SourceBudget::new();
        let mut sources: Vec<SourceDay> = Vec::new();
        for selected in &request.sources {
            let mut source = source_day(&mut tx, selected, &mut budget).await?;
            if let Some(p) = sources.last()
                && (source.previous_run_id != Some(p.id)
                    || source.context.previous_run_hash.as_deref() != Some(p.hash.as_str())
                    || source.context.sequence != p.context.sequence + 1
                    || source.context.chain_id != p.context.chain_id
                    || source.context.policy_hash != p.context.policy_hash
                    || source.context.build_fingerprint != p.context.build_fingerprint
                    || p.report_request.calendar.days.iter().any(|(date, open)| {
                        source
                            .report_request
                            .calendar
                            .days
                            .get(date)
                            .is_some_and(|next| next != open)
                    }))
            {
                return Err(conflict("state_source_branch"));
            }
            if let Some(s) = snapshot(&mut tx, source.id, &request.episode_id, &mut budget).await? {
                if content_hash(&s.context)? != content_hash(&source.context)? {
                    return Err(conflict("state_episode_context"));
                }
                source.observation = Some(s.observation);
            }
            sources.push(source);
        }
        let first = &sources[0];
        let anchor = if let Some(observation) = &first.observation {
            observation.clone()
        } else {
            let row=sqlx::query("SELECT s.run_id FROM episode_snapshot s JOIN episode_run r ON r.id=s.run_id WHERE s.run_id=ANY($1) AND s.episode_id=$2 AND r.sealed AND r.as_of<=$3 ORDER BY r.sequence DESC LIMIT 1")
    .bind(&ancestry).bind(&request.episode_id).bind(first.context.as_of).fetch_optional(&mut *tx).await?.ok_or(AppError::NotFound)?;
            let s = snapshot(
                &mut tx,
                row.try_get("run_id")?,
                &request.episode_id,
                &mut budget,
            )
            .await?
            .ok_or(AppError::NotFound)?;
            if s.context.chain_id != first.context.chain_id
                || s.context.policy_hash != first.context.policy_hash
                || s.context.as_of > first.context.as_of
            {
                return Err(conflict("state_anchor"));
            }
            s.observation
        };
        let calendar = crate::domain::state_projection::merge_calendars(
            &sources
                .iter()
                .map(|s| &s.report_request.calendar)
                .collect::<Vec<_>>(),
        )?;
        let (pool, exclusions, prior_member_hash, prior_member_as_of) =
            if let Some(id) = request.prior_member_run_id {
                let (run, rows) = membership(&mut tx, id, &mut budget).await?;
                validate_members(&run, &rows, first, &anchor.origin, false)?;
                let (pool, exclusions) =
                    project_confirmed(&rows, run.context.as_of, first.context.as_of, &calendar)?;
                (pool, exclusions, run.content_hash, Some(run.context.as_of))
            } else {
                (vec![], vec![], None, None)
            };
        let previous = if let Some(previous) = &request.previous {
            let size:i64=sqlx::query_scalar("SELECT octet_length(s.content::text)::bigint FROM theme_state_snapshot s JOIN theme_state_run r ON r.id=s.run_id WHERE s.run_id=$1 AND s.as_of=$2 AND r.sealed")
    .bind(previous.run_id).bind(previous.snapshot_as_of).fetch_optional(&mut *tx).await?.ok_or(AppError::NotFound)?;
            budget.charge(size)?;
            if size > 2 * request.rules.maximum_output_bytes as i64 {
                return Err(conflict("state_previous_size"));
            }
            let row=sqlx::query("SELECT s.content,s.content_hash,s.source_episode_run_id,r.build_fingerprint FROM theme_state_snapshot s JOIN theme_state_run r ON r.id=s.run_id WHERE s.run_id=$1 AND s.as_of=$2 AND r.sealed")
    .bind(previous.run_id).bind(previous.snapshot_as_of).fetch_one(&mut *tx).await?;
            let snapshot: StateSnapshot = decode(row.try_get("content")?)?;
            snapshot.validate(&request.rules)?;
            if snapshot.content_hash != row.try_get::<String, _>("content_hash")?
                || row.try_get::<String, _>("build_fingerprint")? != crate::BUILD_FINGERPRINT
                || first.previous_run_id != Some(row.try_get("source_episode_run_id")?)
            {
                return Err(conflict("state_previous_branch"));
            }
            Some(snapshot)
        } else {
            None
        };
        let codes = pool
            .iter()
            .map(|m| m.security_id.clone())
            .collect::<Vec<_>>();
        let mut days = Vec::new();
        let mut origin = anchor.origin.clone();
        for (source, selected) in sources.iter().zip(&request.sources) {
            if let Some(o) = &source.observation {
                if o.provenance != anchor.provenance {
                    return Err(conflict("state_provenance"));
                }
                origin = o.origin.clone();
            }
            let complete = source.coverage.for_origin(&origin) == EpisodeCoverageStatus::Complete;
            let (confirmed, confirmation_hash) = if let Some(id) = selected.member_run_id {
                let (run, rows) = membership(&mut tx, id, &mut budget).await?;
                validate_members(&run, &rows, source, &origin, true)?;
                let (members, _) =
                    project_confirmed(&rows, run.context.as_of, source.context.as_of, &calendar)?;
                (members, run.content_hash)
            } else {
                (vec![], None)
            };
            let observations = features(&mut tx, source, &codes, &mut budget).await?;
            days.push(StateDailyInput {
                session_date: source.context.session_date,
                as_of: source.context.as_of,
                report_id: source.report.id,
                report_hash: source.report.content_hash.clone(),
                episode_run_id: source.id,
                episode_run_hash: source.hash.clone(),
                candidate: if source.observation.is_some() {
                    Some(true)
                } else if complete {
                    Some(false)
                } else {
                    None
                },
                independent_evidence: Some(!pool.is_empty() || !confirmed.is_empty()),
                discovery_complete: complete,
                confirmation_complete: selected.member_run_id.is_some(),
                confirmation_source_hash: confirmation_hash,
                discovery: source
                    .observation
                    .as_ref()
                    .map(|o| o.members.clone())
                    .unwrap_or_default(),
                confirmed,
                observations,
            });
        }
        let input = StateInputs {
            episode_id: request.episode_id.clone(),
            provenance: anchor.provenance,
            mode: first.context.mode,
            policy_hash: first.context.policy_hash.clone(),
            prior_member_hash,
            prior_member_as_of,
            calendar,
            pool,
            days,
        };
        let prepared = PreparedStateInput {
            business_hash: request.business_hash(crate::BUILD_FINGERPRINT)?,
            build_fingerprint: crate::BUILD_FINGERPRINT.into(),
            rule_hash: request.rules.content_hash()?,
            input_manifest_id: sources.last().expect("nonempty").context.input_manifest_id,
            input,
            previous,
            pool_exclusions: exclusions,
        };
        prepared.validate(request)?;
        tx.commit().await?;
        Ok(prepared)
    }
}
