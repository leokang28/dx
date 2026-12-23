//! Execution anchor enrichment, watch-only market anchors, and prev-day reconciliation DTOs.
use super::{AestheticLight, RecognitionProfile, compute_aesthetic_lights};
use crate::domain::{
    anomaly,
    daily_brief::{BoardLinkageSnapshot, BoardStockRankRow, DailyLinkageBrief},
};
use chrono::NaiveDate;
use serde::Serialize;
use std::collections::BTreeSet;

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct NextDayWatchItem {
    /// `"anchor"` | `"primary"` | `"elastic"` | `"core_cap"` | `"trend"`
    pub slot_kind: &'static str,
    pub slot_label: &'static str,
    pub security_id: String,
    pub security_name: String,
    pub board_name: String,
    pub streak_days: usize,
    pub first_seal_time: Option<String>,
    pub amount_billion_cny_x10: i64,
    /// Trailing 5-day return in basis points (e.g. `1500` == `+15.0%`), for fish-tail warning checks.
    pub ret_5d_bps: Option<i64>,
    pub watch_note: String,
    /// Pre-market execution card anchors (derived, zero schema change on sealed `DailyLinkageBrief`).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub close_px: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub next_limit_up_px: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub next_limit_down_px: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub anomaly_trigger_px: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub anomaly_next_headroom: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub turnover_pct: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub ma5_px: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub today_low_px: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub vwap_support_ratio: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub underwater_time_ratio: Option<f64>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub aesthetic_lights: Vec<AestheticLight>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub recognition: Option<RecognitionProfile>,
}

pub(super) fn fill_watch_item_execution(
    slot_kind: &'static str,
    slot_label: &'static str,
    board: &BoardLinkageSnapshot,
    s: &BoardStockRankRow,
    streak_days: usize,
    first_seal_time: Option<String>,
    watch_note: String,
) -> NextDayWatchItem {
    let close_px =
        (s.close.is_finite() && s.close > 0.0).then_some((s.close * 100.0).round() / 100.0);
    let (next_limit_up_px, next_limit_down_px) = close_px
        .and_then(|c| anomaly::limit_price_band(c, &s.security_id, &s.security_name))
        .map(|(u, d)| (Some(u), Some(d)))
        .unwrap_or((None, None));
    let anomaly_trigger_px = match (close_px, s.anomaly_next_headroom) {
        (Some(c), Some(hr)) if hr.is_finite() && hr > -0.9 && hr < 5.0 => {
            Some(((c * (1.0 + hr)) * 100.0).round() / 100.0)
        }
        _ => None,
    };
    NextDayWatchItem {
        slot_kind,
        slot_label,
        security_id: s.security_id.clone(),
        security_name: s.security_name.clone(),
        board_name: board.board_name.clone(),
        streak_days,
        first_seal_time,
        amount_billion_cny_x10: (s.amount_billion_cny * 10.0).round() as i64,
        ret_5d_bps: s.ret_5d.map(|r| (r * 10_000.0).round() as i64),
        watch_note,
        close_px,
        next_limit_up_px,
        next_limit_down_px,
        anomaly_trigger_px,
        anomaly_next_headroom: s.anomaly_next_headroom,
        turnover_pct: s.turnover_pct,
        ma5_px: None,
        today_low_px: None,
        vwap_support_ratio: s.vwap_support_ratio,
        underwater_time_ratio: s.underwater_time_ratio,
        aesthetic_lights: compute_aesthetic_lights(board, s),
        recognition: None,
    }
}

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct MarketAnchorItem {
    /// `"space_leader"` (market-wide highest non-ST streak) | `"bombed_bellwether"` (high-amount bombed leader)
    pub kind: &'static str,
    pub label: &'static str,
    pub security_id: String,
    pub security_name: String,
    pub theme_name: String,
    pub summary: String,
    pub caution: bool,
}

/// Pure derived observation anchors that MUST stay visible regardless of whether a stock passes
/// buy-point cleanliness filters (separates "don't buy" from "don't hide from the screen").
pub fn build_market_anchors(
    brief: &DailyLinkageBrief,
    watchlist_ids: &BTreeSet<&str>,
) -> Vec<MarketAnchorItem> {
    let mut out = Vec::new();
    let mut seen: BTreeSet<String> = BTreeSet::new();

    // 1. Market-wide highest non-ST streak leader (always visible even if messy/high-turnover)
    if let Some(sent) = brief.sentiment.as_ref()
        && let Some(top_leader) = sent
            .ladder_stocks
            .iter()
            .filter(|s| !s.security_name.contains("ST"))
            .max_by(|a, b| {
                a.streak_days
                    .cmp(&b.streak_days)
                    .then_with(|| a.amount_billion_cny.total_cmp(&b.amount_billion_cny))
            })
        && !watchlist_ids.contains(top_leader.security_id.as_str())
    {
        let mut notes = vec![format!("{}板", top_leader.streak_days)];
        if top_leader.is_one_word {
            notes.push("一字".into());
        } else if let Some(ob) = top_leader.open_board_count
            && ob > 0
        {
            notes.push(format!("{ob}炸"));
        }
        if let Some(th) = top_leader.turnover_health.as_deref() {
            notes.push(th.into());
        }
        let caution = top_leader.open_board_count.is_some_and(|n| n >= 3)
            || matches!(
                top_leader.turnover_health.as_deref(),
                Some("爆量分歧" | "突发爆量" | "高位强换手")
            )
            || matches!(top_leader.anomaly_status.as_str(), "imminent" | "triggered");
        seen.insert(top_leader.security_id.clone());
        out.push(MarketAnchorItem {
            kind: "space_leader",
            label: "全场最高标",
            security_id: top_leader.security_id.clone(),
            security_name: top_leader.security_name.clone(),
            theme_name: top_leader
                .primary_theme
                .clone()
                .or_else(|| top_leader.concepts.first().cloned())
                .unwrap_or_default(),
            summary: notes.join("·"),
            caution,
        });
    }

    // 2. Top-3 clean mainline bellwether capacity stocks that touched limit-up & bombed today
    for b in brief.top_hot_concepts.iter().take(5) {
        if let Some(bw) = b
            .top_stocks
            .iter()
            .filter(|s| {
                !s.security_name.contains("ST")
                    && !seen.contains(&s.security_id)
                    && !watchlist_ids.contains(s.security_id.as_str())
                    && s.touched_limit_up_broken
                    && s.amount_billion_cny >= 25.0
                    && s.primary_theme_code.as_deref() == Some(b.board_code.as_str())
            })
            .max_by(|a, c| a.amount_billion_cny.total_cmp(&c.amount_billion_cny))
        {
            let ret_s = bw
                .daily_ret
                .map(|r| format!("{:+.1}%", r * 100.0))
                .unwrap_or_else(|| "—".into());
            seen.insert(bw.security_id.clone());
            out.push(MarketAnchorItem {
                kind: "bombed_bellwether",
                label: "中军炸板",
                security_id: bw.security_id.clone(),
                security_name: bw.security_name.clone(),
                theme_name: b.board_name.clone(),
                summary: format!("{:.1}亿·{ret_s}", bw.amount_billion_cny),
                caution: true,
            });
            if out.len() >= 4 {
                break;
            }
        }
    }

    out
}

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct PrevDayWatchReconciliationItem {
    pub security_id: String,
    pub security_name: String,
    pub board_name: String,
    pub slot_label: String,
    pub today_open_ret: Option<f64>,
    pub today_close_ret: Option<f64>,
    pub status: String,
}

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct PrevDayReconciliation {
    pub prev_report_date: NaiveDate,
    pub items: Vec<PrevDayWatchReconciliationItem>,
}
