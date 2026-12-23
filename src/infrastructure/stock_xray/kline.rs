//! Pure K-line bar normalization, streak/broken-board detection, and 10d/30d anomaly computation.
use super::types::{StockKlinePoint, finite_median, round_opt, round6};
use crate::domain::{
    anomaly::{StockAnomalyMonitor, approx_limit_threshold, compute_stock_anomaly},
    market_catalog::CompactDailyBar,
};
use chrono::NaiveDate;
use std::collections::HashMap;

pub(super) struct ComputedKlineMetrics {
    pub kline_bars: Vec<StockKlinePoint>,
    pub kline_available: bool,
    pub streak_days: usize,
    pub touched_limit_up_broken: bool,
    pub anomaly: Option<StockAnomalyMonitor>,
    pub latest_session: Option<NaiveDate>,
    pub latest_close: Option<f64>,
    pub latest_daily_ret: Option<f64>,
    pub latest_ret_5d: Option<f64>,
    pub latest_ret_20d: Option<f64>,
    pub latest_amt_yi: Option<f64>,
    pub latest_ar20: Option<f64>,
    pub latest_turnover: Option<f64>,
}

pub(super) fn compute_xray_kline_metrics(
    security_id: &str,
    resolved_name: &str,
    window_days: usize,
    kline_rows: Vec<(NaiveDate, CompactDailyBar)>,
    bench_map: &HashMap<NaiveDate, f64>,
    open_days: &[NaiveDate],
) -> ComputedKlineMetrics {
    let mut kline_bars = Vec::new();
    let mut kline_available = false;
    let mut streak_days = 0usize;
    let mut touched_limit_up_broken = false;
    let mut anomaly = None;
    let mut latest_session = None;
    let mut latest_close = None;
    let mut latest_daily_ret = None;
    let mut latest_ret_5d = None;
    let mut latest_ret_20d = None;
    let mut latest_amt_yi = None;
    let mut latest_ar20 = None;
    let mut latest_turnover = None;

    if !kline_rows.is_empty() {
        struct RawBar {
            d: NaiveDate,
            open: f64,
            high: f64,
            low: f64,
            close: f64,
            adj_close: f64,
            volume: i64,
            amount: f64,
            turnover: Option<f64>,
        }
        let mut raw_bars = Vec::with_capacity(kline_rows.len());
        for (d, bar) in kline_rows {
            let close = bar.close;
            let volume = bar.volume;
            if !close.is_finite() || close <= 0.0 || volume <= 0 {
                continue;
            }
            let af = bar.adj_factor;
            let adj_close = if af.is_finite() && af > 0.0 {
                close * af
            } else {
                close
            };
            let open = bar.open;
            let high = bar.high;
            let low = bar.low;
            let amount = bar.amount;
            let turnover = bar.turnover;
            raw_bars.push(RawBar {
                d,
                open: if open.is_finite() && open > 0.0 {
                    open
                } else {
                    close
                },
                high: if high.is_finite() && high > 0.0 {
                    high
                } else {
                    close
                },
                low: if low.is_finite() && low > 0.0 {
                    low
                } else {
                    close
                },
                close,
                adj_close,
                volume,
                amount: if amount.is_finite() && amount > 0.0 {
                    amount
                } else {
                    0.0
                },
                turnover: turnover.filter(|x| x.is_finite() && *x >= 0.0),
            });
        }

        if !raw_bars.is_empty() {
            kline_available = true;
            let lim_th = approx_limit_threshold(security_id, resolved_name);
            let total = raw_bars.len();
            let keep_from = total.saturating_sub(window_days);
            let mut all_points = Vec::with_capacity(total - keep_from);
            let last_i = total - 1;
            let last_af = {
                let last_b = &raw_bars[last_i];
                if last_b.close > 0.0 && last_b.adj_close > 0.0 {
                    last_b.adj_close / last_b.close
                } else {
                    1.0
                }
            };
            for i in keep_from..total {
                let b = &raw_bars[i];
                let dret = if i > 0 && raw_bars[i - 1].adj_close > 0.0 {
                    let r = (b.adj_close / raw_bars[i - 1].adj_close) - 1.0;
                    if r.is_finite() && r > -0.5 && r < 2.0 {
                        Some(r)
                    } else {
                        None
                    }
                } else {
                    None
                };
                // Compute forward-adjusted (qfq) moving averages aligned to today's price scale
                // so ex-dividend / split events never create fake MA jumps.
                let ma_k = |k: usize| -> Option<f64> {
                    if i + 1 < k {
                        return None;
                    }
                    let sum: f64 = raw_bars[i + 1 - k..=i]
                        .iter()
                        .map(|x| x.adj_close / last_af)
                        .sum();
                    Some(sum / (k as f64))
                };
                all_points.push(StockKlinePoint {
                    session_date: b.d,
                    open: round6(b.open),
                    high: round6(b.high),
                    low: round6(b.low),
                    close: round6(b.close),
                    volume: b.volume,
                    amount_billion_cny: round6(b.amount / 1e8),
                    turnover: round_opt(b.turnover),
                    daily_ret: round_opt(dret),
                    ma5: round_opt(ma_k(5)),
                    ma20: round_opt(ma_k(20)),
                    is_limit_up_approx: dret.is_some_and(|r| r >= lim_th),
                    news_count: 0,
                });
            }
            let last_i = total - 1;
            let last = &raw_bars[last_i];
            latest_session = Some(last.d);
            latest_close = Some(round6(last.close));
            latest_daily_ret = all_points.last().and_then(|p| p.daily_ret);

            // Consecutive limit-up streak & broken-board detection on latest session
            let mut p = last_i;
            while p > 0 && raw_bars[p - 1].adj_close > 0.0 {
                let r = (raw_bars[p].adj_close / raw_bars[p - 1].adj_close) - 1.0;
                if r.is_finite() && r >= lim_th {
                    streak_days += 1;
                    p -= 1;
                } else {
                    break;
                }
            }
            if streak_days == 0 && last_i > 0 && raw_bars[last_i - 1].adj_close > 0.0 {
                let af = if last.close > 0.0 {
                    last.adj_close / last.close
                } else {
                    1.0
                };
                let high_ret = ((last.high * af) / raw_bars[last_i - 1].adj_close) - 1.0;
                if high_ret.is_finite() && high_ret >= lim_th {
                    touched_limit_up_broken = true;
                }
            }

            // 10-day (+100%) / 30-day (+200%) severe abnormal fluctuation monitor,
            // aligned to official exchange trading days (not stock-traded bars, so suspensions
            // do not shift the regulatory lookback window).
            let td_last_idx = open_days.iter().position(|&d| d == last.d);
            let s_at = |k: usize| -> Option<f64> {
                if let Some(ti) = td_last_idx {
                    let target_d = *open_days.get(ti.checked_sub(k)?)?;
                    raw_bars
                        .iter()
                        .rev()
                        .find(|rb| rb.d <= target_d)
                        .map(|rb| rb.adj_close)
                } else {
                    last_i.checked_sub(k).map(|idx| raw_bars[idx].adj_close)
                }
            };
            let b_at = |k: usize| -> Option<f64> {
                if let Some(ti) = td_last_idx {
                    let target_d = *open_days.get(ti.checked_sub(k)?)?;
                    bench_map.get(&target_d).copied()
                } else {
                    last_i
                        .checked_sub(k)
                        .and_then(|idx| bench_map.get(&raw_bars[idx].d).copied())
                }
            };
            anomaly = Some(compute_stock_anomaly(
                security_id,
                resolved_name,
                last.adj_close,
                s_at(9),
                s_at(10),
                s_at(29),
                s_at(30),
                b_at(0),
                b_at(9),
                b_at(10),
                b_at(29),
                b_at(30),
            ));
            if last_i >= 5 && raw_bars[last_i - 5].adj_close > 0.0 {
                latest_ret_5d = round_opt(Some(
                    (last.adj_close / raw_bars[last_i - 5].adj_close) - 1.0,
                ));
            }
            if last_i >= 20 && raw_bars[last_i - 20].adj_close > 0.0 {
                latest_ret_20d = round_opt(Some(
                    (last.adj_close / raw_bars[last_i - 20].adj_close) - 1.0,
                ));
            }
            latest_amt_yi = Some(round6(last.amount / 1e8));
            latest_turnover = round_opt(last.turnover);
            let hist_start = last_i.saturating_sub(20);
            let hist_amts: Vec<f64> = raw_bars[hist_start..last_i]
                .iter()
                .map(|x| x.amount)
                .filter(|&a| a > 0.0)
                .collect();
            if hist_amts.len() >= 10
                && let Some(med) = finite_median(&hist_amts)
                && med > 0.0
            {
                latest_ar20 = round_opt(Some(last.amount / med));
            }
            kline_bars = all_points;
        }
    }

    ComputedKlineMetrics {
        kline_bars,
        kline_available,
        streak_days,
        touched_limit_up_broken,
        anomaly,
        latest_session,
        latest_close,
        latest_daily_ret,
        latest_ret_5d,
        latest_ret_20d,
        latest_amt_yi,
        latest_ar20,
        latest_turnover,
    }
}
