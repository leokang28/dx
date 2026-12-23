//! Next-day watchlist selector, white-box 4-light aesthetic checks, recognition profiles,
//! market anchors (watch-only), and previous-day reconciliation types.
mod anchors;
mod assemble;
mod selector;

pub use anchors::{
    MarketAnchorItem, NextDayWatchItem, PrevDayReconciliation, PrevDayWatchReconciliationItem,
    build_market_anchors,
};
pub use assemble::{
    build_next_day_watchlist, build_next_day_watchlist_full,
    build_next_day_watchlist_full_with_policy, build_next_day_watchlist_with_lights,
    build_next_day_watchlist_with_policy, select_board_low_first_board_candidates,
};
pub use selector::{select_board_watchlist, select_board_watchlist_with_policy};

use crate::domain::daily_brief::{BoardLinkageSnapshot, BoardStockRankRow};
use serde::{Deserialize, Serialize};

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
