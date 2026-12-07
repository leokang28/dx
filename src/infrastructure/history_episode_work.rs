//! Episode work uses the parent's frozen relation inventory and actual prior day.
use super::facts::PgStore;
use crate::{
    application::{
        error::Result,
        history_inputs::{PreparedHistoryInput, conflict},
        history_runs::HistoryRepository,
    },
    domain::{
        daily_report::ReportReadContext,
        episode_request::EpisodeRunRequest,
        history_request::HistoryRunRequest,
        history_work::{HistoryChildRequest, HistoryWork},
        policy::content_hash,
    },
};
use uuid::Uuid;

pub(crate) async fn episode_work(
    store: &PgStore,
    parent: Uuid,
    request: &HistoryRunRequest,
    input: &PreparedHistoryInput,
    day: usize,
) -> Result<HistoryWork> {
    input.validate(request)?;
    if parent.is_nil() || day >= input.days.len() {
        return Err(conflict("history_episode_coordinate").into());
    }
    let source = &input.days[day];
    let previous_run_id = if day == 0 {
        input.previous.as_ref().map(|previous| previous.run_id)
    } else {
        Some(
            store
                .history_day_plan(parent, day - 1)
                .await?
                .episode_run_id,
        )
    };
    let child = EpisodeRunRequest {
        intent_key: format!(
            "history-episode:{}",
            content_hash(&("history-episode-intent-v1", parent, day))?
        ),
        evidence_run_id: source.evidence_run_id,
        context: ReportReadContext {
            as_of: source.as_of,
            mode: source.mode,
            input_manifest_id: source.input_manifest_id,
        },
        previous_run_id,
        rules: request.episode_rules.clone(),
        retry: request.retry.clone(),
    };
    let work = HistoryWork::new(
        parent,
        day,
        HistoryChildRequest::Episode {
            request: Box::new(child),
            relation_hashes: source.relation_hashes.clone(),
        },
    )?;
    work.validate(request, parent)?;
    Ok(work)
}
