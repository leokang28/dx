//! Daily 21:00 Post-Close Stock-Sector-News Linkage Analysis Domain Engine.
//! Strictly point-in-time (`<= as_of`): split into focused submodules preserving
//! exact public exports and sealed `content_hash` compatibility.
mod builder;
mod compact;
mod heat_and_sentiment;
mod macro_lights;
mod markdown;
#[cfg(test)]
mod tests;
mod types;
mod watchlist;

pub use builder::{
    build_daily_linkage_brief, build_daily_linkage_brief_with_microstructure,
    build_daily_linkage_brief_with_policy,
};
pub use compact::{
    COMPACT_BRIEF_SCHEMA_VERSION, CompactDailyBriefSummary, CompactEmergingClue,
    CompactMacroLights, CompactMainlineItem, CompactMarketPulse, CompactWatchItem,
    NORMALIZED_BRIEF_SCHEMA_VERSION, NormalizedBriefEnvelope, build_compact_daily_brief_summary,
    build_compact_daily_brief_summary_with_policy, decode_stored_brief_json,
};
pub use heat_and_sentiment::classify_sentiment_stage;
use heat_and_sentiment::{
    RawHeatMetrics, StockSnapshot, attach_heat_scores_with_policy, build_mainline_families,
    eval_historical_stage_at, trading_days_since_publication,
};
pub use macro_lights::{
    CharterPositionGuidance, EmotionLight, MacroHistorySample, MacroLights, MainlineLight,
    VolumeLight, evaluate_charter_position_tier, evaluate_charter_position_tier_with_lights,
    evaluate_charter_position_tier_with_policy, evaluate_macro_lights,
    evaluate_macro_lights_with_policy,
};
pub use markdown::render_daily_brief_markdown;
pub use types::*;
pub use watchlist::{
    AestheticLight, MarketAnchorItem, NextDayWatchItem, PrevDayReconciliation,
    PrevDayWatchReconciliationItem, RecognitionProfile, build_market_anchors,
    build_next_day_watchlist, build_next_day_watchlist_full,
    build_next_day_watchlist_full_with_policy, build_next_day_watchlist_with_lights,
    build_next_day_watchlist_with_policy, compute_aesthetic_lights,
    select_board_low_first_board_candidates, select_board_watchlist,
    select_board_watchlist_with_policy,
};

use crate::domain::{error::Result, policy::content_hash};
use chrono::{DateTime, NaiveTime, TimeZone, Utc};

fn finite_mean(vals: &[f64]) -> Option<f64> {
    let mut s = 0.0;
    let mut n = 0usize;
    for &x in vals {
        if x.is_finite() {
            s += x;
            n += 1;
        }
    }
    if n == 0 { None } else { Some(s / (n as f64)) }
}

fn finite_median(vals: &[f64]) -> Option<f64> {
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

fn round6(v: f64) -> f64 {
    if !v.is_finite() {
        0.0
    } else {
        let r = (v * 1_000_000.0).round() / 1_000_000.0;
        if r == 0.0 { 0.0 } else { r }
    }
}

fn round_opt(v: Option<f64>) -> Option<f64> {
    v.filter(|x| x.is_finite()).map(round6)
}

/// Minimum character distance between any occurrence of `a` and `b` in `text` (UTF-8 safe).
fn min_char_distance(text: &str, a: &str, b: &str) -> Option<usize> {
    if a.is_empty() || b.is_empty() {
        return None;
    }
    let pos_a: Vec<usize> = text
        .match_indices(a)
        .map(|(byte_idx, _)| text[..byte_idx].chars().count())
        .collect();
    if pos_a.is_empty() {
        return None;
    }
    let pos_b: Vec<usize> = text
        .match_indices(b)
        .map(|(byte_idx, _)| text[..byte_idx].chars().count())
        .collect();
    if pos_b.is_empty() {
        return None;
    }
    let mut best = usize::MAX;
    for &pa in &pos_a {
        for &pb in &pos_b {
            let d = pa.abs_diff(pb);
            if d < best {
                best = d;
            }
        }
    }
    (best < usize::MAX).then_some(best)
}

pub fn compute_brief_hash(brief: &DailyLinkageBrief) -> Result<String> {
    let mut copy = brief.clone();
    copy.content_hash.clear();
    content_hash(&copy)
}

/// Pure deterministic next trigger calculation for daily `hour:minute` Asia/Shanghai schedule.
pub fn next_shanghai_trigger(now_utc: DateTime<Utc>, hour: u32, minute: u32) -> DateTime<Utc> {
    let sh_now = now_utc.with_timezone(&chrono_tz::Asia::Shanghai);
    let target_time = NaiveTime::from_hms_opt(hour, minute, 0).expect("valid schedule time");
    let today_target = chrono_tz::Asia::Shanghai
        .from_local_datetime(&sh_now.date_naive().and_time(target_time))
        .single()
        .expect("shanghai")
        .with_timezone(&Utc);
    if now_utc < today_target {
        today_target
    } else {
        let tomorrow = sh_now.date_naive().succ_opt().expect("next date");
        chrono_tz::Asia::Shanghai
            .from_local_datetime(&tomorrow.and_time(target_time))
            .single()
            .expect("shanghai")
            .with_timezone(&Utc)
    }
}
