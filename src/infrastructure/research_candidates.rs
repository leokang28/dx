//! Complete candidate bodies from one fixed M3 day, before any outcome selection.
use super::history_queries::day_detail;
use crate::{
    application::{
        error::{AppError, Result},
        history_inputs::HistoryDaySource,
        history_queries::HistoryView,
    },
    domain::{
        episode_contract::EpisodeRules,
        error::DomainError,
        history_state_plan::state_targets,
        policy::content_hash,
        research_candidates::{
            ResearchCandidateDay, ResearchCandidateSource, ResearchRawObservation,
            register_day_candidates,
        },
        research_rules::ResearchRules,
    },
};
use sqlx::{Postgres, Transaction};

pub(super) fn conflict(field: &str) -> AppError {
    DomainError::new(
        "context_conflict",
        field,
        "research source body or inventory differs",
    )
    .into()
}
fn capacity() -> AppError {
    DomainError::new(
        "capacity_exceeded",
        "research_source_bytes",
        "research source transfer exceeds the registered budget",
    )
    .into()
}

/// Check before transferring a body, including PostgreSQL's JSON whitespace.
pub(super) fn charge(remaining: &mut usize, bytes: i64, per_document: usize) -> Result<()> {
    let bytes = usize::try_from(bytes).map_err(|_| capacity())?;
    if bytes > per_document {
        return Err(capacity());
    }
    *remaining = remaining.checked_sub(bytes).ok_or_else(capacity)?;
    Ok(())
}

pub(super) async fn raw_observations(
    tx: &mut Transaction<'_, Postgres>,
    source: &HistoryDaySource,
    remaining: &mut usize,
) -> Result<Vec<ResearchRawObservation>> {
    super::research_theme_source::raw_observations(tx, &source.into(), remaining).await
}

pub(super) async fn candidate_day(
    tx: &mut Transaction<'_, Postgres>,
    view: &HistoryView,
    day: usize,
    rules: &ResearchRules,
    remaining: &mut usize,
) -> Result<ResearchCandidateDay> {
    let detail = day_detail(tx, view, day, remaining).await?;
    let source = &detail.source;
    let step = super::research_episode_rows::episode_step(
        tx,
        detail.plan.episode_run_id,
        &source.into(),
        &detail.plan.episode_hash,
        &view.build_fingerprint,
        remaining,
    )
    .await?;
    let targets = state_targets(&step, source.observations, &EpisodeRules::baseline())?;
    if content_hash(&targets)? != content_hash(&detail.plan.targets)? {
        return Err(conflict("research_day_targets"));
    }
    let raw = raw_observations(tx, source, remaining).await?;
    register_day_candidates(
        &ResearchCandidateSource {
            episode_run_id: detail.plan.episode_run_id,
            episode_hash: detail.plan.episode_hash,
            evidence_run_id: source.evidence_run_id,
            evidence_hash: source.evidence_hash.clone(),
            report_id: source.report_id,
            report_hash: source.report_hash.clone(),
            input_manifest_id: source.input_manifest_id,
            as_of: source.as_of,
            session_date: source.session_date,
            projection_hash: source.projection_hash.clone(),
            raw_observation_count: source.observations,
            projected_observation_count: source.projected_observations,
            provenance: source.provenance,
        },
        &raw,
        &step,
        rules,
    )
    .map_err(Into::into)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn transfer_budget_checks_negative_row_and_cumulative_limits_before_consumption() {
        let mut left = 10;
        charge(&mut left, 6, 6).unwrap();
        charge(&mut left, 4, 6).unwrap();
        assert_eq!(left, 0);
        for (initial, bytes, limit) in [(10, -1, 10), (10, 7, 6), (3, 4, 6)] {
            let mut left = initial;
            assert_eq!(
                charge(&mut left, bytes, limit).unwrap_err().code(),
                "capacity_exceeded"
            );
            assert_eq!(left, initial);
        }
    }
}
