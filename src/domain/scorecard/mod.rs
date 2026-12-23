//! P1-5 Rolling Out-of-Sample Signal Post-Hoc Verification Scorecard ("昨日信号 → 次日/3日兑现").
//!
//! Strictly point-in-time (zero lookahead):
//! - Signals come strictly from sealed historical `DailyLinkageBrief` snapshots at day `T` (21:00).
//! - Realized outcomes come strictly from trading days `T+1 ..= T+3` (`outcome_date > T`).
//! - Preserves ALL failed samples, explicitly reports `sample_count`, downside tail risk
//!   (`big_drawdown_rate_1d`), and `small_sample_warning` when `n < 10`.
mod engine;
mod finalize;
mod guardian;
mod outcomes;
#[cfg(test)]
mod tests;
mod types;

pub use engine::compute_signal_scorecard_from_days_with_regime;
pub use guardian::evaluate_bucket_guardian;
pub use outcomes::{
    collect_scorecard_bar_keys, collect_scorecard_security_ids, extract_scorecard_day_summary,
};
pub use types::{
    BucketGuardianStatus, GuardianSliceStats, GuardianVerdict, RecentSignalCase, ScorecardBar,
    ScorecardBoardRef, ScorecardBucket, ScorecardCarrierRef, ScorecardDaySummary,
    ScorecardRegimeFilter, SignalScorecardResponse,
};

pub(super) fn round6(v: f64) -> f64 {
    if !v.is_finite() {
        0.0
    } else {
        let r = (v * 1_000_000.0).round() / 1_000_000.0;
        if r == 0.0 { 0.0 } else { r }
    }
}

pub(super) fn round_opt(v: Option<f64>) -> Option<f64> {
    v.filter(|x| x.is_finite()).map(round6)
}

pub(super) fn finite_median(vals: &[f64]) -> Option<f64> {
    let mut v: Vec<f64> = vals.iter().copied().filter(|x| x.is_finite()).collect();
    if v.is_empty() {
        return None;
    }
    v.sort_by(|a, b| a.total_cmp(b));
    let m = v.len();
    Some(if m % 2 == 1 {
        v[m / 2]
    } else {
        0.5 * (v[m / 2 - 1] + v[m / 2])
    })
}

pub(super) fn finite_mean(vals: &[f64]) -> Option<f64> {
    let mut sum = 0.0;
    let mut n = 0usize;
    for &x in vals {
        if x.is_finite() {
            sum += x;
            n += 1;
        }
    }
    if n == 0 { None } else { Some(sum / (n as f64)) }
}

pub(super) fn is_false(v: &bool) -> bool {
    !*v
}

pub fn compute_signal_scorecard(
    briefs_asc: &[crate::domain::daily_brief::DailyLinkageBrief],
    bars_by_sec: &std::collections::HashMap<
        String,
        std::collections::HashMap<chrono::NaiveDate, ScorecardBar>,
    >,
    window_days: usize,
) -> SignalScorecardResponse {
    let days_asc: Vec<ScorecardDaySummary> = briefs_asc
        .iter()
        .map(extract_scorecard_day_summary)
        .collect();
    compute_signal_scorecard_from_days(&days_asc, bars_by_sec, window_days)
}

/// Compute strictly-PIT out-of-sample post-hoc scorecard from compact `ScorecardDaySummary` rows.
pub fn compute_signal_scorecard_from_days(
    days_asc: &[ScorecardDaySummary],
    bars_by_sec: &std::collections::HashMap<
        String,
        std::collections::HashMap<chrono::NaiveDate, ScorecardBar>,
    >,
    window_days: usize,
) -> SignalScorecardResponse {
    compute_signal_scorecard_from_days_with_regime(
        days_asc,
        bars_by_sec,
        window_days,
        ScorecardRegimeFilter::All,
        None,
    )
}
