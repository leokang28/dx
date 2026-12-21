//! Post-close intraday microstructure extractor (strictly completed session bars `09:30..=15:00`)
//! and hot-money turnover/role classifiers.
//!
//! Zero intraday lookahead: every bar consumed here belongs to an already closed trading session
//! (`time <= market_session_date 15:00:00`), and missing minute/turnover/float-cap observations
//! remain explicitly `None` (never zero-filled).
use serde::{Deserialize, Serialize};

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

fn format_minute_of_day(minute_of_day: u16) -> String {
    let h = minute_of_day / 60;
    let m = minute_of_day % 60;
    format!("{h:02}:{m:02}")
}

/// Compact 1-minute completed bar from `public.stock_minute` (`09:30..=15:00` Asia/Shanghai).
#[derive(Clone, Copy, Debug)]
pub struct MinuteBar {
    /// Minutes since midnight Shanghai time (e.g. `09:30` = `570`, `14:30` = `870`, `15:00` = `900`).
    pub minute_of_day: u16,
    pub open: f64,
    pub high: f64,
    pub low: f64,
    pub close: f64,
    pub amount: f64,
}

/// Post-close microstructure summary for one stock on `market_session_date`.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct StockMicrostructure {
    /// First sealed limit-up minute (`"HH:MM"` Shanghai time), if the stock ever sealed at limit.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub first_seal_time: Option<String>,
    /// Start minute (`"HH:MM"`) of the final sealed run (equals `first_seal_time` when never opened).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub last_seal_time: Option<String>,
    /// Number of times the stock broke out of limit-up after initially sealing.
    pub open_board_count: u16,
    /// Fraction of session turnover occurring in `14:30..=15:00` (`0.0..=1.0`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub late_session_amt_ratio: Option<f64>,
    /// Price return from the last bar at/before `14:30` to session close (`15:00`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub late_session_ret: Option<f64>,
    /// Intraday deep-V rebound amplitude `(session_close / session_min_low) - 1.0`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub intraday_rebound_amp: Option<f64>,
    /// `"one_word"` | `"early_iron"` | `"mid_steady"` | `"re_sealed_divergence"` | `"late_raid"`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub seal_quality: Option<String>,
    /// Fraction of session minutes where bar close held at or above running VWAP (`0.0..=1.0`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub vwap_support_ratio: Option<f64>,
    /// Fraction of session minutes where bar close traded below previous close (`0.0..=1.0`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub underwater_time_ratio: Option<f64>,
}

/// Compute strictly post-close microstructure metrics from chronologically sorted minute bars.
///
/// Returns `None` when no valid minute bars are available (preserving explicit missingness).
pub fn compute_stock_microstructure(
    bars: &[MinuteBar],
    adj_factor: f64,
    prev_adj_close: f64,
    lim_th: f64,
    is_limit_up: bool,
    is_one_word: bool,
) -> Option<StockMicrostructure> {
    if bars.is_empty()
        || !adj_factor.is_finite()
        || adj_factor <= 0.0
        || !prev_adj_close.is_finite()
        || prev_adj_close <= 0.0
    {
        return None;
    }

    let mut total_amt = 0.0_f64;
    let mut late_amt = 0.0_f64;
    let mut min_low = f64::INFINITY;
    let mut last_close = None;
    let mut close_1430 = None;

    let mut first_seal_min: Option<u16> = None;
    let mut last_seal_min: Option<u16> = None;
    let mut prev_sealed = false;
    let mut open_board_count = 0u16;
    let mut cum_amt = 0.0_f64;
    let mut cum_pv = 0.0_f64;
    let mut valid_bars = 0usize;
    let mut above_vwap_bars = 0usize;
    let mut underwater_bars = 0usize;

    for b in bars {
        // Guard strictly within A-share continuous + auction session `09:25..=15:05`.
        if b.minute_of_day < 565 || b.minute_of_day > 905 {
            continue;
        }
        if !b.close.is_finite() || b.close <= 0.0 {
            continue;
        }
        let amt = if b.amount.is_finite() && b.amount > 0.0 {
            b.amount
        } else {
            0.0
        };
        total_amt += amt;
        if b.minute_of_day >= 870 {
            late_amt += amt;
        }
        if b.minute_of_day <= 870 {
            close_1430 = Some(b.close);
        }
        if b.low.is_finite() && b.low > 0.0 && b.low < min_low {
            min_low = b.low;
        }
        last_close = Some(b.close);

        valid_bars += 1;
        if amt > 0.0 {
            // Amount-weighted price proxy for running VWAP (valid when volume column is absent).
            cum_pv += amt * b.close;
            cum_amt += amt;
        }
        if cum_amt > 0.0 && b.close >= (cum_pv / cum_amt) * 0.9995 {
            above_vwap_bars += 1;
        }
        let bar_ret = (b.close * adj_factor / prev_adj_close) - 1.0;
        if bar_ret.is_finite() && bar_ret < -0.0005 {
            underwater_bars += 1;
        }
        let is_sealed = bar_ret.is_finite() && bar_ret >= lim_th;
        let intra_min_break = prev_sealed
            && b.low.is_finite()
            && b.low > 0.0
            && ((b.low * adj_factor / prev_adj_close) - 1.0) < lim_th - 0.002;
        if is_sealed {
            if first_seal_min.is_none() {
                first_seal_min = Some(b.minute_of_day);
            }
            if !prev_sealed || intra_min_break {
                if intra_min_break {
                    open_board_count = open_board_count.saturating_add(1);
                }
                last_seal_min = Some(b.minute_of_day);
            }
        } else if prev_sealed {
            open_board_count = open_board_count.saturating_add(1);
        }
        prev_sealed = is_sealed;
    }

    let close_px = last_close?;
    let late_session_amt_ratio = if total_amt > 0.0 {
        Some((late_amt / total_amt).clamp(0.0, 1.0))
    } else {
        None
    };
    let late_session_ret = close_1430
        .filter(|&c| c > 0.0)
        .map(|c| (close_px / c) - 1.0)
        .filter(|r| r.is_finite() && *r > -0.5 && *r < 1.0);
    let intraday_rebound_amp = if min_low.is_finite() && min_low > 0.0 {
        Some(((close_px / min_low) - 1.0).max(0.0))
    } else {
        None
    };
    let vwap_support_ratio = (valid_bars > 0 && cum_amt > 0.0)
        .then(|| (above_vwap_bars as f64 / valid_bars as f64).clamp(0.0, 1.0));
    let underwater_time_ratio =
        (valid_bars > 0).then(|| (underwater_bars as f64 / valid_bars as f64).clamp(0.0, 1.0));

    let seal_quality = if is_limit_up {
        if is_one_word {
            Some("one_word".to_string())
        } else if first_seal_min.is_some_and(|m| m >= 855)
            || last_seal_min.is_some_and(|m| m >= 855)
        {
            // 14:15+ first seal or final re-seal -> late-day raid / tail-end arbitrage risk
            Some("late_raid".to_string())
        } else if open_board_count >= 2 {
            Some("re_sealed_divergence".to_string())
        } else if first_seal_min.is_some_and(|m| m <= 600) {
            // <= 10:00 with <= 1 brief open and final seal before 14:15 -> strong morning seal
            Some("early_iron".to_string())
        } else {
            Some("mid_steady".to_string())
        }
    } else {
        None
    };

    Some(StockMicrostructure {
        first_seal_time: first_seal_min.map(format_minute_of_day),
        last_seal_time: last_seal_min.map(format_minute_of_day),
        open_board_count,
        late_session_amt_ratio: round_opt(late_session_amt_ratio),
        late_session_ret: round_opt(late_session_ret),
        intraday_rebound_amp: round_opt(intraday_rebound_amp),
        seal_quality,
        vwap_support_ratio: round_opt(vwap_support_ratio),
        underwater_time_ratio: round_opt(underwater_time_ratio),
    })
}

/// Classify turnover & chip-exchange health (Zhao Laoge "爆量检验" + one-word lock caution).
pub fn classify_turnover_health(
    is_one_word: bool,
    is_limit_up: bool,
    turnover_pct: Option<f64>,
    amount_vs_prev: Option<f64>,
) -> Option<&'static str> {
    let t = turnover_pct.filter(|v| v.is_finite() && *v >= 0.0);
    let r = amount_vs_prev.filter(|v| v.is_finite() && *v >= 0.0);
    if is_one_word && t.is_some_and(|v| v < 4.0) {
        return Some("一字缩量");
    }
    // Split single-day volume explosion vs sustained high turnover (same thresholds, honest labels).
    if t.is_some_and(|v| v >= 18.0) && r.is_some_and(|v| v >= 2.8) {
        return Some("突发爆量");
    }
    if t.is_some_and(|v| v >= 35.0) {
        return Some("高位强换手");
    }
    if is_limit_up && !is_one_word && r.is_some_and(|v| v <= 0.65) && t.is_some_and(|v| v < 8.0) {
        return Some("缩量加速");
    }
    if is_limit_up && !is_one_word && t.is_some_and(|v| (6.0..=26.0).contains(&v)) {
        return Some("健康换手");
    }
    None
}

/// Assign a crisp hot-money echelon role badge for a stock inside its sector board.
#[allow(clippy::too_many_arguments)]
pub fn classify_stock_role(
    is_st: bool,
    streak_days: usize,
    max_board_streak: usize,
    is_limit_up: bool,
    lim_th: f64,
    daily_ret: Option<f64>,
    ret_5d: Option<f64>,
    float_cap_yi: Option<f64>,
    amount_yi: f64,
    first_seal_time: Option<&str>,
) -> Option<&'static str> {
    if is_st {
        return None;
    }
    if streak_days >= 2 && streak_days == max_board_streak {
        return Some("空间龙");
    }
    if streak_days >= 2 {
        return Some("连板梯队");
    }
    if lim_th >= 0.19 && (is_limit_up || daily_ret.is_some_and(|r| r >= 0.10)) {
        return Some("弹性先锋");
    }
    if float_cap_yi.is_some_and(|fc| fc >= 120.0)
        && amount_yi >= 15.0
        && ret_5d.is_none_or(|r5| r5 >= -0.02)
    {
        return Some("容量中军");
    }
    if is_limit_up {
        if first_seal_time.is_some_and(|t| t >= "14:15") {
            return Some("尾盘偷袭");
        }
        if first_seal_time.is_some_and(|t| t <= "10:00") {
            return Some("早盘首封");
        }
        return Some("首板助攻");
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn computes_early_iron_re_sealed_divergence_and_late_raid_accurately() {
        // Case 1: Early seal at 09:38, opens twice, re-seals at 13:42 -> re_sealed_divergence
        let bars = vec![
            MinuteBar {
                minute_of_day: 575, // 09:35
                open: 10.2,
                high: 10.6,
                low: 9.8,
                close: 10.5,
                amount: 1e8,
            },
            MinuteBar {
                minute_of_day: 578, // 09:38 sealed (+10%)
                open: 10.6,
                high: 11.0,
                low: 10.6,
                close: 11.0,
                amount: 2e8,
            },
            MinuteBar {
                minute_of_day: 585, // 09:45 opened #1
                open: 11.0,
                high: 11.0,
                low: 10.7,
                close: 10.8,
                amount: 1.5e8,
            },
            MinuteBar {
                minute_of_day: 590, // 09:50 re-sealed
                open: 10.8,
                high: 11.0,
                low: 10.8,
                close: 11.0,
                amount: 1e8,
            },
            MinuteBar {
                minute_of_day: 620, // 10:20 opened #2
                open: 10.9,
                high: 10.95,
                low: 10.6,
                close: 10.7,
                amount: 1.5e8,
            },
            MinuteBar {
                minute_of_day: 822, // 13:42 final seal
                open: 10.9,
                high: 11.0,
                low: 10.9,
                close: 11.0,
                amount: 1e8,
            },
            MinuteBar {
                minute_of_day: 870, // 14:30
                open: 11.0,
                high: 11.0,
                low: 11.0,
                close: 11.0,
                amount: 0.5e8,
            },
            MinuteBar {
                minute_of_day: 900, // 15:00
                open: 11.0,
                high: 11.0,
                low: 11.0,
                close: 11.0,
                amount: 0.5e8,
            },
        ];
        let ms = compute_stock_microstructure(&bars, 1.0, 10.0, 0.095, true, false).unwrap();
        assert_eq!(ms.first_seal_time.as_deref(), Some("09:38"));
        assert_eq!(ms.last_seal_time.as_deref(), Some("13:42"));
        assert_eq!(ms.open_board_count, 2);
        assert_eq!(ms.seal_quality.as_deref(), Some("re_sealed_divergence"));
        assert!((ms.intraday_rebound_amp.unwrap() - (11.0 / 9.8 - 1.0)).abs() < 1e-4);

        // Case 2: Late raid at 14:26 -> late_raid + high late_session_amt_ratio
        let raid = vec![
            MinuteBar {
                minute_of_day: 600,
                open: 10.0,
                high: 10.1,
                low: 9.9,
                close: 10.05,
                amount: 1e8,
            },
            MinuteBar {
                minute_of_day: 866, // 14:26
                open: 10.5,
                high: 11.0,
                low: 10.5,
                close: 11.0,
                amount: 1e8,
            },
            MinuteBar {
                minute_of_day: 875, // 14:35
                open: 11.0,
                high: 11.0,
                low: 11.0,
                close: 11.0,
                amount: 1.5e8,
            },
        ];
        let ms_raid = compute_stock_microstructure(&raid, 1.0, 10.0, 0.095, true, false).unwrap();
        assert_eq!(ms_raid.first_seal_time.as_deref(), Some("14:26"));
        assert_eq!(ms_raid.seal_quality.as_deref(), Some("late_raid"));
        assert!(ms_raid.late_session_amt_ratio.unwrap() > 0.40);
    }

    #[test]
    fn classifies_turnover_health_and_hot_money_roles() {
        assert_eq!(
            classify_turnover_health(true, true, Some(2.9), Some(0.5)),
            Some("一字缩量")
        );
        assert_eq!(
            classify_turnover_health(false, true, Some(14.5), Some(1.6)),
            Some("健康换手")
        );
        assert_eq!(
            classify_turnover_health(false, false, Some(38.0), Some(2.1)),
            Some("高位强换手")
        );
        assert_eq!(
            classify_turnover_health(false, false, Some(22.0), Some(3.1)),
            Some("突发爆量")
        );
        assert_eq!(
            classify_stock_role(
                false,
                5,
                5,
                true,
                0.095,
                Some(0.10),
                Some(0.61),
                Some(46.8),
                1.4,
                Some("09:30")
            ),
            Some("空间龙")
        );
        assert_eq!(
            classify_stock_role(
                false,
                0,
                5,
                false,
                0.095,
                Some(0.05),
                Some(0.12),
                Some(280.0),
                31.9,
                None
            ),
            Some("容量中军")
        );
        assert_eq!(
            classify_stock_role(
                false,
                1,
                5,
                true,
                0.095,
                Some(0.10),
                Some(0.10),
                Some(19.2),
                3.5,
                Some("14:26")
            ),
            Some("尾盘偷袭")
        );
    }

    #[test]
    fn early_seal_resealed_after_1415_is_late_raid_and_intramin_open_is_counted() {
        let bars = vec![
            MinuteBar {
                minute_of_day: 580, // 09:40 sealed
                open: 10.5,
                high: 11.0,
                low: 10.5,
                close: 11.0,
                amount: 2e8,
            },
            MinuteBar {
                minute_of_day: 585, // 09:45 intra-minute flash open & re-close at limit!
                open: 11.0,
                high: 11.0,
                low: 10.7,
                close: 11.0,
                amount: 1e8,
            },
            MinuteBar {
                minute_of_day: 600, // 10:00 opened across close
                open: 11.0,
                high: 11.0,
                low: 10.6,
                close: 10.8,
                amount: 1.5e8,
            },
            MinuteBar {
                minute_of_day: 890, // 14:50 final re-seal -> MUST be late_raid!
                open: 10.9,
                high: 11.0,
                low: 10.9,
                close: 11.0,
                amount: 1.5e8,
            },
        ];
        let ms = compute_stock_microstructure(&bars, 1.0, 10.0, 0.095, true, false).unwrap();
        assert_eq!(ms.first_seal_time.as_deref(), Some("09:40"));
        assert_eq!(ms.last_seal_time.as_deref(), Some("14:50"));
        assert_eq!(ms.open_board_count, 2);
        assert_eq!(ms.seal_quality.as_deref(), Some("late_raid"));
        assert!(ms.vwap_support_ratio.unwrap() >= 0.5);
        assert_eq!(ms.underwater_time_ratio, Some(0.0));
    }
}
