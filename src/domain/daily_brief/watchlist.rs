//! Next-day watchlist selector, white-box 4-light aesthetic checks, recognition profiles,
//! market anchors (watch-only), and previous-day reconciliation types.
use super::*;
use crate::domain::{
    anomaly,
    policy_config::{DxPolicyConfig, WatchlistPolicy},
};
use chrono::NaiveDate;
use serde::{Deserialize, Serialize};
use std::collections::{BTreeSet, HashMap};

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct AestheticLight {
    /// `"resonance"` | `"initiative"` | `"support"` | `"clean_chips"`
    pub key: &'static str,
    pub label: &'static str,
    /// `"pass"` | `"warn"` | `"unknown"` (never fake-zero missing observations).
    pub status: &'static str,
    pub detail: String,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct RecognitionProfile {
    pub security_id: String,
    pub mainline_hits_20d: usize,
    pub mainline_hits_60d: usize,
    pub limit_up_days_60d: usize,
    pub max_streak_60d: usize,
    /// Objective label derived from past 60 trading sessions: `"高记忆老龙"` | `"近期熟脸"` | `"新面孔"`.
    pub badge: String,
}

impl RecognitionProfile {
    pub fn from_counts(
        security_id: String,
        mainline_hits_20d: usize,
        mainline_hits_60d: usize,
        limit_up_days_60d: usize,
        max_streak_60d: usize,
    ) -> Self {
        let badge = if max_streak_60d >= 3 || limit_up_days_60d >= 5 {
            "高记忆老龙"
        } else if mainline_hits_20d >= 3 || limit_up_days_60d >= 2 || mainline_hits_60d >= 5 {
            "近期熟脸"
        } else {
            "新面孔"
        }
        .to_string();
        Self {
            security_id,
            mainline_hits_20d,
            mainline_hits_60d,
            limit_up_days_60d,
            max_streak_60d,
            badge,
        }
    }
}

/// Transparent 4-light white-box aesthetic checklist (zero summed black-box score):
///   1) 主线共振 (`resonance`)
///   2) 早盘主动 (`initiative`)
///   3) 承接健康 (`support`)
///   4) 筹码无雷 (`clean_chips`)
pub fn compute_aesthetic_lights(
    board: &BoardLinkageSnapshot,
    s: &BoardStockRankRow,
) -> Vec<AestheticLight> {
    let is_indep = s.theme_evidence.as_deref() == Some("independent")
        || s.primary_theme.as_deref() == Some("独立逻辑");
    let belongs = !is_indep
        && match s.primary_theme_code.as_deref() {
            None => true,
            Some(code) => {
                code == board.board_code || s.co_themes.iter().any(|t| t == &board.board_name)
            }
        };
    let res_light = if belongs && board.limit_up_count >= 2 && s.primary_theme_code.is_some() {
        AestheticLight {
            key: "resonance",
            label: "共振",
            status: "pass",
            detail: format!(
                "主驱归属{}，板内涨停{}家",
                board.board_name, board.limit_up_count
            ),
        }
    } else if is_indep || !belongs {
        AestheticLight {
            key: "resonance",
            label: "共振",
            status: "warn",
            detail: if is_indep {
                "独立逻辑（无明显同板块资金共振）".into()
            } else {
                format!(
                    "跨界归属（主驱:{}）",
                    s.primary_theme.as_deref().unwrap_or("其他主线")
                )
            },
        }
    } else {
        AestheticLight {
            key: "resonance",
            label: "共振",
            status: "unknown",
            detail: format!("板块涨停{}家，待确认同侪合力", board.limit_up_count),
        }
    };

    let init_light = if !s.is_limit_up_approx {
        AestheticLight {
            key: "initiative",
            label: "主动",
            status: "unknown",
            detail: "未涨停（首板备选，待明早09:30-09:45确认主动上板）".into(),
        }
    } else if let Some(fs) = s.first_seal_time.as_deref() {
        let late_re = s.last_seal_time.as_deref().is_some_and(|t| t >= "14:15")
            || s.seal_quality.as_deref() == Some("late_raid");
        if late_re || fs >= "14:15" {
            AestheticLight {
                key: "initiative",
                label: "主动",
                status: "warn",
                detail: format!(
                    "尾盘/回封偏弱（首封{fs}{}）",
                    s.last_seal_time
                        .as_deref()
                        .filter(|t| *t != fs)
                        .map(|t| format!("·终封{t}"))
                        .unwrap_or_default()
                ),
            }
        } else if fs <= "10:00" {
            AestheticLight {
                key: "initiative",
                label: "主动",
                status: "pass",
                detail: format!("早盘强封（首封{fs}）"),
            }
        } else {
            AestheticLight {
                key: "initiative",
                label: "主动",
                status: "unknown",
                detail: format!("盘中封板（首封{fs}）"),
            }
        }
    } else {
        AestheticLight {
            key: "initiative",
            label: "主动",
            status: "unknown",
            detail: "无分钟线封板时点数据".into(),
        }
    };

    let is_messy = s.open_board_count.is_some_and(|n| n >= 2)
        || matches!(
            s.turnover_health.as_deref(),
            Some("爆量分歧" | "突发爆量" | "高位强换手")
        );
    let sup_light = if is_messy {
        AestheticLight {
            key: "support",
            label: "承接",
            status: "warn",
            detail: format!(
                "分歧偏大（开板{}次 · {}）",
                s.open_board_count.unwrap_or(0),
                s.turnover_health.as_deref().unwrap_or("—")
            ),
        }
    } else if s.vwap_support_ratio.is_some_and(|r| r >= 0.65)
        || (s.open_board_count == Some(0) && s.turnover_health.as_deref() == Some("健康换手"))
    {
        AestheticLight {
            key: "support",
            label: "承接",
            status: "pass",
            detail: format!(
                "承接稳健（开板{}次 · VWAP线上{}）",
                s.open_board_count.unwrap_or(0),
                s.vwap_support_ratio
                    .map(|r| format!("{:.0}%", r * 100.0))
                    .unwrap_or_else(|| "—".into())
            ),
        }
    } else {
        AestheticLight {
            key: "support",
            label: "承接",
            status: "unknown",
            detail: "换手/VWAP承接数据有限".into(),
        }
    };

    let anom_risk = matches!(s.anomaly_status.as_deref(), Some("imminent" | "triggered"));
    let high_ow = s.is_one_word && s.streak_days.unwrap_or(1) >= 3;
    let chips_light = if anom_risk || high_ow || s.touched_limit_up_broken {
        let mut reasons = Vec::new();
        if anom_risk {
            reasons.push("临近/已触异动红线");
        }
        if high_ow {
            reasons.push("≥3板高位一字");
        }
        if s.touched_limit_up_broken {
            reasons.push("今日炸板");
        }
        AestheticLight {
            key: "clean_chips",
            label: "无雷",
            status: "warn",
            detail: reasons.join(" · "),
        }
    } else {
        AestheticLight {
            key: "clean_chips",
            label: "无雷",
            status: "pass",
            detail: "无异动红线、无高位一字锁筹、无当日炸板".into(),
        }
    };

    vec![res_light, init_light, sup_light, chips_light]
}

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

fn fill_watch_item_execution(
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

/// Pure first-principles next-day watchlist selector for a single hot board (strictly quality-first,
/// no low-win-rate non-limit-up padding):
///   1) `风向锚` (max 1): `>=2`-board one-word or anomaly-risk `>=3`-board space anchor (watch order book only)
///   2) `主力盯盘` (max 2): clean actionable turnover limit-ups (excludes `>=14:15` first/last re-seal,
///      `>=3` open-board blows, `爆量分歧`, anomaly-risk, and prefers 10cm主板 so 20cm doesn't crowd out
///      10cm early seals; ordered strictly by streak DESC -> early seal `<=10:00` -> seal time ASC -> core -> amount DESC)
///   3) `20cm弹性` (max 1): clean non-late, non-messy 20cm/30cm limit-up vanguard.
pub fn select_board_watchlist(board: &BoardLinkageSnapshot) -> Vec<NextDayWatchItem> {
    select_board_watchlist_with_policy(board, &WatchlistPolicy::default())
}

/// Policy-parameterized per-board watchlist selector honoring `dx-policy.toml` thresholds.
pub fn select_board_watchlist_with_policy(
    board: &BoardLinkageSnapshot,
    wl_policy: &WatchlistPolicy,
) -> Vec<NextDayWatchItem> {
    let mut out: Vec<NextDayWatchItem> = Vec::with_capacity(4);
    let mut used: BTreeSet<&str> = BTreeSet::new();
    let late_cutoff = wl_policy.late_raid_cutoff.as_str();
    let early_cutoff = wl_policy.early_seal_cutoff.as_str();
    let messy_open_min = wl_policy.max_open_board_count.saturating_add(1);
    let min_primary_amt = wl_policy.min_primary_amount_yi;

    let is_late = |s: &BoardStockRankRow| -> bool {
        s.seal_quality.as_deref() == Some("late_raid")
            || s.first_seal_time
                .as_deref()
                .is_some_and(|t| t >= late_cutoff)
            || s.last_seal_time
                .as_deref()
                .is_some_and(|t| t >= late_cutoff)
    };
    let is_messy = |s: &BoardStockRankRow| -> bool {
        s.open_board_count.is_some_and(|n| n >= messy_open_min)
            || matches!(
                s.turnover_health.as_deref(),
                Some("爆量分歧" | "突发爆量" | "高位强换手")
            )
    };
    let morning_seal_bucket = |s: &BoardStockRankRow| -> u8 {
        match s.first_seal_time.as_deref() {
            Some(t) if t <= "09:40" => 0,
            Some(t) if t <= early_cutoff => 1,
            Some(_) => 2,
            None => 3,
        }
    };
    let is_pure_primary = |s: &BoardStockRankRow| -> bool {
        s.primary_theme_code.as_deref() == Some(board.board_code.as_str())
    };
    let is_early = |s: &BoardStockRankRow| -> bool {
        !is_late(s)
            && !is_messy(s)
            && s.first_seal_time
                .as_deref()
                .is_some_and(|t| t <= early_cutoff)
    };
    let is_anom_risk = |s: &BoardStockRankRow| -> bool {
        matches!(s.anomaly_status.as_deref(), Some("imminent" | "triggered"))
    };
    let is_20cm = |s: &BoardStockRankRow| -> bool {
        s.security_id.starts_with("30")
            || s.security_id.starts_with("68")
            || s.security_id.ends_with(".BJ")
    };
    let streak_of = |s: &BoardStockRankRow| -> usize {
        s.streak_days
            .unwrap_or(if s.is_limit_up_approx { 1 } else { 0 })
    };
    let non_st = |s: &BoardStockRankRow| -> bool { !s.security_name.contains("ST") };
    // Exclude cross-board "borrowed" stocks whose primary intraday driving funds belong to another
    // theme (unless genuine dual-line resonance includes this board).
    // Exclude cross-board "borrowed" stocks whose primary intraday driving funds belong to another
    // theme (unless genuine dual-line resonance includes this board) AND exclude "独立逻辑" stocks.
    let belongs_to_board_drive = |s: &BoardStockRankRow| -> bool {
        if s.theme_evidence.as_deref() == Some("independent")
            || s.primary_theme.as_deref() == Some("独立逻辑")
        {
            return false;
        }
        match s.primary_theme_code.as_deref() {
            None => true,
            Some(code) => {
                code == board.board_code || s.co_themes.iter().any(|t| t == &board.board_name)
            }
        }
    };
    let resonance_suffix = |s: &BoardStockRankRow| -> String {
        if s.co_themes.is_empty() {
            return String::new();
        }
        if s.primary_theme.as_deref() == Some(board.board_name.as_str()) {
            format!(" · 双线共振+{}", s.co_themes.join("+"))
        } else if let Some(pt) = s.primary_theme.as_deref() {
            format!(" · 双线共振(主:{pt})")
        } else {
            String::new()
        }
    };

    // Slot 1: 风向锚 / 分歧高标 (max 1) — >=2-board one-word anchor, >=3-board anomaly-risk
    // space anchor, or >=2-board high-streak messy/divergence turnover leader (never hide real
    // space leaders; surface them honestly with objective risk flags for watch-only reference).
    let mut ow_anchors: Vec<&BoardStockRankRow> = board
        .top_stocks
        .iter()
        .filter(|s| non_st(s) && belongs_to_board_drive(s) && s.is_one_word && streak_of(s) >= 2)
        .collect();
    ow_anchors.sort_by(|a, b| {
        streak_of(b)
            .cmp(&streak_of(a))
            .then_with(|| b.amount_billion_cny.total_cmp(&a.amount_billion_cny))
    });
    let anchor_pick = ow_anchors
        .first()
        .copied()
        .or_else(|| {
            board
                .top_stocks
                .iter()
                .filter(|s| {
                    non_st(s)
                        && belongs_to_board_drive(s)
                        && s.is_limit_up_approx
                        && streak_of(s) >= 3
                        && is_anom_risk(s)
                })
                .max_by(|a, b| {
                    streak_of(a)
                        .cmp(&streak_of(b))
                        .then_with(|| a.amount_billion_cny.total_cmp(&b.amount_billion_cny))
                })
        })
        .or_else(|| {
            board
                .top_stocks
                .iter()
                .filter(|s| {
                    non_st(s)
                        && belongs_to_board_drive(s)
                        && s.is_limit_up_approx
                        && !s.is_one_word
                        && !is_late(s)
                        && !s.touched_limit_up_broken
                        && streak_of(s) >= 2
                        && is_messy(s)
                })
                .max_by(|a, b| {
                    streak_of(a)
                        .cmp(&streak_of(b))
                        .then_with(|| a.amount_billion_cny.total_cmp(&b.amount_billion_cny))
                })
        });
    let has_anchor = anchor_pick.is_some();
    if let Some(s) = anchor_pick {
        used.insert(s.security_id.as_str());
        let st = streak_of(s);
        let (slot_lbl, note) = if s.is_one_word && st >= 3 {
            (
                "风向锚",
                format!("{st}板高位一字锚·明早看封单防一致分歧（只看风向不追买）"),
            )
        } else if s.is_one_word {
            (
                "风向锚",
                "2板启动一字锚·明早看封单强度定板块高度（只看风向不追买）".to_string(),
            )
        } else if is_anom_risk(s) {
            (
                "风向锚",
                format!("{st}板触异动高标·只作板块高度锚（防异动核按钮）"),
            )
        } else {
            let mut flags = Vec::new();
            if let Some(ob) = s.open_board_count
                && ob >= 3
            {
                flags.push(format!("{ob}炸"));
            }
            if let Some(th) = s.turnover_health.as_deref() {
                flags.push(th.to_string());
            }
            let f_txt = if flags.is_empty() {
                "分歧换手".to_string()
            } else {
                flags.join("·")
            };
            (
                "分歧高标",
                format!("{st}板分歧高标({f_txt})·明早观察弱转强承接与风向（高波动防核按钮）"),
            )
        };
        out.push(fill_watch_item_execution(
            "anchor",
            slot_lbl,
            board,
            s,
            st,
            s.first_seal_time.clone(),
            note,
        ));
    }

    // Shared clean turnover limit-up pool: excludes late/re-sealed-after-14:15, >=3 blows, 爆量分歧,
    // anomaly risk, and cross-board borrowed stocks driven by another theme.
    let clean_limit_ups: Vec<&BoardStockRankRow> = board
        .top_stocks
        .iter()
        .filter(|s| {
            non_st(s)
                && belongs_to_board_drive(s)
                && !used.contains(s.security_id.as_str())
                && s.is_limit_up_approx
                && !s.is_one_word
                && !is_late(s)
                && !is_messy(s)
                && !is_anom_risk(s)
                && !s.touched_limit_up_broken
        })
        .collect();

    // Slot 2: 主力盯盘 (max 2) — clean 10cm strong turnover seals first (falling back to 20cm only if no 10cm exists)
    let mut primaries: Vec<&BoardStockRankRow> = clean_limit_ups
        .iter()
        .copied()
        .filter(|s| !is_20cm(s))
        .collect();
    if primaries.is_empty() {
        primaries = clean_limit_ups.clone();
    }
    if primaries
        .iter()
        .any(|s| s.amount_billion_cny >= min_primary_amt)
    {
        primaries.retain(|s| s.amount_billion_cny >= min_primary_amt);
    }
    primaries.sort_by(|a, b| {
        let sa = streak_of(a);
        let sb = streak_of(b);
        let a_cont = sa >= 2;
        let b_cont = sb >= 2;
        let a_core = a.is_core
            || !a.co_themes.is_empty()
            || a.news_relevance_score.is_some_and(|v| v >= 0.72);
        let b_core = b.is_core
            || !b.co_themes.is_empty()
            || b.news_relevance_score.is_some_and(|v| v >= 0.72);
        b_cont
            .cmp(&a_cont)
            .then_with(|| sb.cmp(&sa))
            .then_with(|| is_early(b).cmp(&is_early(a)))
            // Bucket ONLY morning seals (<=09:40, 09:41-10:00) so 1-min opening resonance noise
            // doesn't override pure primary-theme ownership and capacity; after 10:00, restore strict
            // seal-time order so late afternoon giants don't displace earlier seals.
            .then_with(|| morning_seal_bucket(a).cmp(&morning_seal_bucket(b)))
            .then_with(|| is_pure_primary(b).cmp(&is_pure_primary(a)))
            .then_with(|| {
                if morning_seal_bucket(a) <= 1 {
                    b_core
                        .cmp(&a_core)
                        .then_with(|| b.amount_billion_cny.total_cmp(&a.amount_billion_cny))
                        .then_with(|| {
                            a.first_seal_time
                                .as_deref()
                                .unwrap_or("99:99")
                                .cmp(b.first_seal_time.as_deref().unwrap_or("99:99"))
                        })
                } else {
                    a.first_seal_time
                        .as_deref()
                        .unwrap_or("99:99")
                        .cmp(b.first_seal_time.as_deref().unwrap_or("99:99"))
                        .then_with(|| b_core.cmp(&a_core))
                        .then_with(|| b.amount_billion_cny.total_cmp(&a.amount_billion_cny))
                }
            })
    });
    for s in primaries.into_iter().take(2) {
        used.insert(s.security_id.as_str());
        let st = streak_of(s);
        let base_note = if st >= 2 {
            format!(
                "盯{st}进{}·看早盘承接或换手封板（忌09:25无量虚高追单）",
                st + 1
            )
        } else if has_anchor {
            "盯1进2·看风向锚封单 + 开盘承接转强/扫板确认".to_string()
        } else {
            "盯1进2·看早盘承接/换手封板确认".to_string()
        };
        let note = format!("{base_note}{}", resonance_suffix(s));
        out.push(fill_watch_item_execution(
            "primary",
            "主力盯盘",
            board,
            s,
            st,
            s.first_seal_time.clone(),
            note,
        ));
    }

    // Slot 3: Complementary clean 20cm/30cm elastic limit-up (max 1; no non-limit-up padding)
    let mut elastics: Vec<&BoardStockRankRow> = clean_limit_ups
        .into_iter()
        .filter(|s| !used.contains(s.security_id.as_str()) && is_20cm(s))
        .collect();
    elastics.sort_by(|a, b| {
        let a_core = a.is_core
            || !a.co_themes.is_empty()
            || a.news_relevance_score.is_some_and(|v| v >= 0.72);
        let b_core = b.is_core
            || !b.co_themes.is_empty()
            || b.news_relevance_score.is_some_and(|v| v >= 0.72);
        a.first_seal_time
            .as_deref()
            .unwrap_or("99:99")
            .cmp(b.first_seal_time.as_deref().unwrap_or("99:99"))
            .then_with(|| b_core.cmp(&a_core))
            .then_with(|| b.amount_billion_cny.total_cmp(&a.amount_billion_cny))
    });
    if let Some(s) = elastics.first().copied() {
        used.insert(s.security_id.as_str());
        out.push(fill_watch_item_execution(
            "elastic",
            "20cm弹性",
            board,
            s,
            streak_of(s),
            s.first_seal_time.clone(),
            format!(
                "创业/科创高弹性先锋·看早盘承接或板块共振套利{}",
                resonance_suffix(s)
            ),
        ));
    }

    out
}

/// Trading Charter v1.0 complementary selector: surfaces up to 2 clean `10cm` main-board
/// core/capacity candidates per active mainline board that have NOT yet hit limit-up today,
/// so early-session (`09:30-09:45`) first-board leaders (like `鸣志电器` / `东方通信` on their
/// pre-limit-up day) are never missed. Displays trailing 5-day return factually without hard cutoffs.
pub fn select_board_low_first_board_candidates(
    board: &BoardLinkageSnapshot,
    exclude_ids: &BTreeSet<&str>,
) -> Vec<NextDayWatchItem> {
    let is_10cm = |s: &BoardStockRankRow| -> bool {
        !s.security_id.starts_with("30")
            && !s.security_id.starts_with("68")
            && !s.security_id.ends_with(".BJ")
    };
    // Exclude cross-board "borrowed" stocks whose primary intraday driving funds belong to another
    // theme (unless genuine dual-line resonance includes this board) AND exclude "独立逻辑" stocks.
    let belongs_to_board_drive = |s: &BoardStockRankRow| -> bool {
        if s.theme_evidence.as_deref() == Some("independent")
            || s.primary_theme.as_deref() == Some("独立逻辑")
        {
            return false;
        }
        match s.primary_theme_code.as_deref() {
            None => true,
            Some(code) => {
                code == board.board_code || s.co_themes.iter().any(|t| t == &board.board_name)
            }
        }
    };
    let is_high_rec = |s: &BoardStockRankRow| -> bool {
        s.is_core
            || s.role_tag.as_deref() == Some("容量中军")
            || s.news_relevance_score.is_some_and(|v| v >= 0.65)
            || s.amount_billion_cny >= 10.0
    };

    let mut cands: Vec<&BoardStockRankRow> = board
        .top_stocks
        .iter()
        .filter(|s| {
            !s.security_name.contains("ST")
                && is_10cm(s)
                && !exclude_ids.contains(s.security_id.as_str())
                && belongs_to_board_drive(s)
                && !s.is_limit_up_approx
                && !s.is_one_word
                && !s.touched_limit_up_broken
                && !matches!(s.anomaly_status.as_deref(), Some("imminent" | "triggered"))
                && !matches!(
                    s.turnover_health.as_deref(),
                    Some("爆量分歧" | "突发爆量" | "高位强换手")
                )
                && s.daily_ret.is_some_and(|r| (0.01..0.095).contains(&r))
                && s.amount_billion_cny >= 3.0
                && is_high_rec(s)
        })
        .collect();

    cands.sort_by(|a, b| {
        let ca = a.is_core || a.role_tag.as_deref() == Some("容量中军");
        let cb = b.is_core || b.role_tag.as_deref() == Some("容量中军");
        cb.cmp(&ca)
            .then_with(|| {
                b.daily_ret
                    .unwrap_or(0.0)
                    .total_cmp(&a.daily_ret.unwrap_or(0.0))
            })
            .then_with(|| b.amount_billion_cny.total_cmp(&a.amount_billion_cny))
    });

    cands
        .into_iter()
        .take(2)
        .map(|s| {
            let r5_txt = s
                .ret_5d
                .map(|r| format!("5日{:+.1}%", r * 100.0))
                .unwrap_or_else(|| "5日—".to_string());
            let role_hint = if s.role_tag.as_deref() == Some("容量中军") {
                "10cm容量中军"
            } else if s.is_core {
                "10cm核心标的"
            } else {
                "10cm高流动性标的"
            };
            fill_watch_item_execution(
                "core_cap",
                "首板备选",
                board,
                s,
                0,
                None,
                format!("{role_hint}({r5_txt})·明早09:30-09:45看板块龙头表态后主动走强/首板确认"),
            )
        })
        .collect()
}

/// Build focused market-wide next-day watchlist (<= 6 deduped strong-seal stocks across up to 2
/// independent clean core mainline families within Top 8 hot boards; strictly NO forced fallback
/// stuffing when no board qualifies, and NO speculative non-limit-up first-board guessing).
pub fn build_next_day_watchlist_full(brief: &DailyLinkageBrief) -> Vec<NextDayWatchItem> {
    build_next_day_watchlist_full_with_policy(brief, &WatchlistPolicy::default())
}

/// Policy-parameterized market-wide next-day watchlist builder honoring `dx-policy.toml`.
pub fn build_next_day_watchlist_full_with_policy(
    brief: &DailyLinkageBrief,
    wl_policy: &WatchlistPolicy,
) -> Vec<NextDayWatchItem> {
    let mut code_to_family: HashMap<&str, usize> = HashMap::new();
    for (idx, fam) in brief.mainline_families.iter().enumerate() {
        code_to_family.insert(fam.anchor_board_code.as_str(), idx);
        for cd in &fam.member_board_codes {
            code_to_family.insert(cd.as_str(), idx);
        }
    }

    let total_mkt = brief.market_pulse.total_amount_billion_cny;
    let min_share = wl_policy.min_board_mkt_share;
    let max_families = wl_policy.max_families.max(1);
    let max_total = wl_policy.max_total_stocks.max(1);
    let clean_boards: Vec<&BoardLinkageSnapshot> = brief
        .top_hot_concepts
        .iter()
        .take(8)
        .filter(|b| {
            let tv = b
                .trap
                .as_ref()
                .map(|t| t.verdict.as_str())
                .unwrap_or("clean");
            let share_ok =
                total_mkt <= 0.0 || (b.board_amount_billion_cny / total_mkt) >= min_share;
            tv != "trap_warning" && share_ok
        })
        .collect();
    if clean_boards.is_empty() {
        return Vec::new();
    }

    let mut out = Vec::new();
    let mut seen: BTreeSet<String> = BTreeSet::new();
    let mut used_families: BTreeSet<usize> = BTreeSet::new();
    let mut picked_boards = 0usize;

    for b in clean_boards {
        if let Some(&fi) = code_to_family.get(b.board_code.as_str())
            && used_families.contains(&fi)
        {
            continue;
        }
        let picks: Vec<NextDayWatchItem> = select_board_watchlist_with_policy(b, wl_policy)
            .into_iter()
            .filter(|item| !seen.contains(&item.security_id))
            .collect();
        if !picks.iter().any(|p| p.slot_kind != "anchor") {
            continue;
        }
        if let Some(&fi) = code_to_family.get(b.board_code.as_str()) {
            used_families.insert(fi);
        }
        picked_boards += 1;
        let seal_take: Vec<NextDayWatchItem> = picks
            .into_iter()
            .take(3.min(max_total.saturating_sub(out.len())))
            .collect();
        for item in seal_take {
            if out.len() >= max_total {
                break;
            }
            if seen.insert(item.security_id.clone()) {
                out.push(item);
            }
        }
        if picked_boards >= max_families || out.len() >= max_total {
            break;
        }
    }
    out
}

/// Macro-gated next-day watchlist: enforces strict empty buyable list (`[]`) on chaos days
/// (`mainline == none`) or defense days (`0成空仓`), preserving discipline over forced picks.
pub fn build_next_day_watchlist_with_lights(
    brief: &DailyLinkageBrief,
    lights: Option<&MacroLights>,
) -> Vec<NextDayWatchItem> {
    build_next_day_watchlist_with_policy(brief, lights, &DxPolicyConfig::default())
}

/// Policy-parameterized macro-gated next-day watchlist builder.
pub fn build_next_day_watchlist_with_policy(
    brief: &DailyLinkageBrief,
    lights: Option<&MacroLights>,
    policy: &DxPolicyConfig,
) -> Vec<NextDayWatchItem> {
    if let Some(ml) = lights {
        if ml.mainline.code == "none" {
            return Vec::new();
        }
        if evaluate_charter_position_tier_with_policy(brief, Some(ml), policy).tier_code
            == "defense"
        {
            return Vec::new();
        }
    }
    build_next_day_watchlist_full_with_policy(brief, &policy.watchlist)
}

/// Core strong-seal next-day watchlist (<= 6 deduped stocks across up to 2 independent clean
/// mainline families).
pub fn build_next_day_watchlist(brief: &DailyLinkageBrief) -> Vec<NextDayWatchItem> {
    build_next_day_watchlist_full(brief)
        .into_iter()
        .filter(|item| item.slot_kind != "core_cap")
        .take(6)
        .collect()
}
