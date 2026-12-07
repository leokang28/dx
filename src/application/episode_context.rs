//! Calendar and policy compatibility is checked before matching any observations.
use super::{episode_inputs::FrozenEpisodeSource, error::Result};
use crate::domain::{
    daily_report::{DailyReportRequest, ReportSummary},
    episode_contract::{EpisodeContext, EpisodeRules, conflict},
    episode_inputs::{EpisodeCoverage, EpisodeCoverageStatus},
    market_rules::CalendarSnapshot,
    policy::content_hash,
    theme_business::BusinessProjectionStatus,
    theme_market::MarketProjectionStatus,
    theme_result::ThemeSummary,
};

pub struct EpisodePredecessor<'a> {
    pub context: &'a EpisodeContext,
    pub content_hash: &'a str,
    pub calendar: &'a CalendarSnapshot,
}

pub fn episode_policy_hash(request: &DailyReportRequest) -> Result<String> {
    Ok(content_hash(&(
        "episode-source-policies-v1",
        &request.news_rules,
        &request.market_rules,
        &request.return_policy,
        &request.numeric_environment,
        &request.calendar.source,
        "complete-overlapping-calendar-days-v1",
        EpisodeRules::baseline().content_hash()?,
    ))?)
}

pub fn source_context(
    source: &FrozenEpisodeSource,
    previous: Option<EpisodePredecessor<'_>>,
) -> Result<EpisodeContext> {
    source.report_request.calendar.validate()?;
    let report = &source.report;
    let policy_hash = episode_policy_hash(&source.report_request)?;
    let source_hash = source
        .run
        .content_hash
        .clone()
        .ok_or_else(|| conflict("episode_source"))?;
    let (chain_id, previous_run_hash, sequence) = if let Some(previous) = previous {
        previous.context.validate()?;
        previous.calendar.validate()?;
        let p = previous.context;
        let calendar = &source.report_request.calendar;
        let last_open = calendar
            .days
            .range(..report.session_date)
            .rev()
            .find_map(|(date, open)| open.then_some(*date));
        if p.policy_hash != policy_hash
            || p.build_fingerprint != crate::BUILD_FINGERPRINT
            || p.mode != report.mode
            || p.as_of >= report.as_of
            || p.session_date >= report.session_date
            || last_open != Some(p.session_date)
            || previous.calendar.days.get(&p.session_date) != Some(&true)
            || previous.calendar.days.iter().any(|(date, open)| {
                calendar
                    .days
                    .get(date)
                    .is_some_and(|current| current != open)
            })
        {
            return Err(conflict("episode_predecessor_calendar_or_policy").into());
        }
        (
            p.chain_id.clone(),
            Some(previous.content_hash.to_string()),
            p.sequence
                .checked_add(1)
                .ok_or_else(|| conflict("episode_sequence"))?,
        )
    } else {
        (
            content_hash(&(
                "episode-chain-v1",
                source.run.id,
                &source_hash,
                &policy_hash,
                crate::BUILD_FINGERPRINT,
            ))?,
            None,
            0,
        )
    };
    let context = EpisodeContext {
        chain_id,
        previous_run_hash,
        source_run_id: source.run.id,
        source_hash,
        input_manifest_id: report.input_manifest_id,
        as_of: report.as_of,
        mode: report.mode,
        session_date: report.session_date,
        sequence,
        policy_hash,
        build_fingerprint: crate::BUILD_FINGERPRINT.into(),
    };
    context.validate()?;
    Ok(context)
}

pub fn source_coverage(source: &FrozenEpisodeSource) -> Result<EpisodeCoverage> {
    let summary = source
        .run
        .summary
        .as_ref()
        .ok_or_else(|| conflict("episode_source_summary"))?;
    source_coverage_from_summaries(summary, &source.report.summary)
}

/// The original coverage rule, shared with read-only verification of archived inputs.
pub fn source_coverage_from_summaries(
    summary: &ThemeSummary,
    report: &ReportSummary,
) -> Result<EpisodeCoverage> {
    use EpisodeCoverageStatus::{Complete, Partial, Unavailable};
    let rejected = |kind: &str| {
        report
            .data_quality
            .reasons
            .iter()
            .any(|r| r.starts_with(kind))
    };
    Ok(EpisodeCoverage {
        news: if report.news_status.status == "complete" && !rejected("news_rejected:") {
            Complete
        } else {
            Partial
        },
        market: match summary.market.status {
            MarketProjectionStatus::Complete
                if !rejected("market_rejected:")
                    && report.graph_status.status == "complete"
                    && report.activity_status.status == "complete"
                    && report.return_status.status == "complete" =>
            {
                Complete
            }
            MarketProjectionStatus::Unavailable => Unavailable,
            _ => Partial,
        },
        business: match summary.business.status {
            BusinessProjectionStatus::Complete
                if summary.business.unavailable_evidence_relations == 0 =>
            {
                Complete
            }
            BusinessProjectionStatus::Complete | BusinessProjectionStatus::Partial => Partial,
            BusinessProjectionStatus::Unavailable => Unavailable,
        },
    })
}
