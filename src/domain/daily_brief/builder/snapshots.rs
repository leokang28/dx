//! Stage 1: Per-stock post-close snapshots, market pulse, and major index quotes.
use super::pulse::collect_major_indices;
use crate::domain::{
    anomaly::{
        approx_limit_threshold_on, benchmark_for_stock, compute_stock_anomaly,
        is_registration_ipo_no_limit, is_unopened_approval_ipo,
    },
    daily_brief::{
        MarketPulse, StockSnapshot, eval_historical_stage_at, finite_mean, finite_median,
        round_opt, round6,
    },
    market_catalog::{CompactDailyBar, IndexDailyBar, SecurityMeta},
    microstructure::StockMicrostructure,
};
use chrono::NaiveDate;
use std::collections::HashMap;

pub(super) struct MarketSnapshotsStage {
    pub stock_snaps: HashMap<String, StockSnapshot>,
    pub eq_mean: Option<f64>,
    pub eq_mean_5d: Option<f64>,
    pub bench_day_rets: HashMap<NaiveDate, f64>,
    pub recent5_start: usize,
    pub total_amount_cny: f64,
    pub csi_all_ret: Option<f64>,
    pub csi300_ret: Option<f64>,
    pub gz2000_ret: Option<f64>,
    pub dividend_ret: Option<f64>,
    pub previous_stage_opt: Option<&'static str>,
    pub market_pulse: MarketPulse,
}

#[allow(clippy::too_many_arguments)]
pub(super) fn compute_market_snapshots(
    market_session_date: NaiveDate,
    t0_pos: usize,
    open_days: &[NaiveDate],
    securities: &[SecurityMeta],
    bars_by_sec: &HashMap<String, HashMap<NaiveDate, CompactDailyBar>>,
    index_bars: &HashMap<String, HashMap<NaiveDate, IndexDailyBar>>,
    microstructures: &HashMap<String, StockMicrostructure>,
) -> MarketSnapshotsStage {
    // 1. Compute stock-level snapshots on `market_session_date` & full-market MarketPulse.
    let mut stock_snaps: HashMap<String, StockSnapshot> = HashMap::with_capacity(securities.len());
    let mut all_rets: Vec<f64> = Vec::with_capacity(securities.len());
    let mut all_rets_5d: Vec<f64> = Vec::with_capacity(securities.len());
    let recent5_start = t0_pos.saturating_sub(4);
    let mut recent5_day_rets: Vec<(NaiveDate, Vec<f64>)> = open_days[recent5_start..=t0_pos]
        .iter()
        .map(|&d| (d, Vec::with_capacity(securities.len())))
        .collect();
    let mut up_count = 0usize;
    let mut down_count = 0usize;
    let mut flat_count = 0usize;
    let mut limit_up_approx_count = 0usize;
    let mut limit_down_approx_count = 0usize;
    let mut strong_5pct_count = 0usize;
    let mut weak_5pct_count = 0usize;
    let mut total_amount_cny = 0.0;

    for m in securities {
        if m.list_date.is_some_and(|ld| ld > market_session_date)
            || m.delist_date.is_some_and(|dd| dd < market_session_date)
        {
            continue;
        }
        let Some(bars) = bars_by_sec.get(&m.code) else {
            continue;
        };
        // Collect recent 5-session equal-weight market daily returns (strictly PIT <= market_session_date).
        for (slot_idx, (d, bucket)) in recent5_day_rets.iter_mut().enumerate() {
            let pos = recent5_start + slot_idx;
            if pos > 0
                && let Some(b_now) = bars.get(d).filter(|b| b.is_traded())
                && let Some(c_now) = b_now.adj_close()
                && let Some(c_prev) = bars.get(&open_days[pos - 1]).and_then(|b| b.adj_close())
            {
                let r = (c_now / c_prev) - 1.0;
                if r.is_finite() && r > -0.5 && r < 2.0 {
                    bucket.push(r);
                }
            }
        }
        let Some(cur) = bars.get(&market_session_date) else {
            continue;
        };
        if !cur.is_traded() {
            continue;
        }
        let Some(ac_now) = cur.adj_close() else {
            continue;
        };
        let amt = if cur.amount.is_finite() && cur.amount > 0.0 {
            cur.amount
        } else {
            0.0
        };
        total_amount_cny += amt;

        let prev_ac = if t0_pos > 0 {
            bars.get(&open_days[t0_pos - 1]).and_then(|b| b.adj_close())
        } else {
            None
        };
        let daily_ret = prev_ac
            .map(|c0| (ac_now / c0) - 1.0)
            .filter(|r| r.is_finite() && *r > -0.5 && *r < 2.0);
        let ret_k = |k: usize| -> Option<f64> {
            if t0_pos < k {
                return None;
            }
            let base = bars.get(&open_days[t0_pos - k])?.adj_close()?;
            let r = (ac_now / base) - 1.0;
            if r.is_finite() { Some(r) } else { None }
        };
        let ret_3d = ret_k(3);
        let ret_5d = ret_k(5);
        let ret_20d = ret_k(20);
        if let Some(r5) = ret_5d {
            all_rets_5d.push(r5);
        }

        // 20-day amount ratio, MA20 position & 20-day closing-high breakout check
        let start = t0_pos.saturating_sub(20);
        let mut hist_amt = Vec::with_capacity(20);
        let mut hist_max_ac = 0.0_f64;
        let mut hist_ac_cnt = 0usize;
        let mut ma20_sum = ac_now;
        let mut ma20_cnt = 1usize;
        for &d in &open_days[start..t0_pos] {
            if let Some(b) = bars.get(&d)
                && b.is_traded()
            {
                if b.amount.is_finite() && b.amount > 0.0 {
                    hist_amt.push(b.amount);
                }
                if let Some(ac) = b.adj_close() {
                    if ac > hist_max_ac {
                        hist_max_ac = ac;
                    }
                    hist_ac_cnt += 1;
                    ma20_sum += ac;
                    ma20_cnt += 1;
                }
            }
        }
        let amount_ratio_20d = if hist_amt.len() >= 10 {
            finite_median(&hist_amt)
                .filter(|&med| med > 0.0)
                .map(|med| amt / med)
        } else {
            None
        };
        let is_20d_high = if hist_ac_cnt >= 10 && hist_max_ac > 0.0 {
            Some(ac_now >= 0.99 * hist_max_ac)
        } else {
            None
        };
        let above_ma20 = if ma20_cnt >= 12 {
            Some(ac_now >= (ma20_sum / (ma20_cnt as f64)))
        } else {
            None
        };
        let close_pos = if cur.high.is_finite() && cur.low.is_finite() && cur.close.is_finite() {
            if cur.high > cur.low {
                Some(((cur.close - cur.low) / (cur.high - cur.low)).clamp(0.0, 1.0))
            } else {
                daily_ret.map(|r| {
                    if r > 0.001 {
                        1.0
                    } else if r < -0.001 {
                        0.0
                    } else {
                        0.5
                    }
                })
            }
        } else {
            None
        };

        let is_st = m.name.contains("ST");
        let td_since_list = m.list_date.map(|ld| {
            open_days[..=t0_pos]
                .iter()
                .rev()
                .take_while(|&&d| d >= ld)
                .count()
        });
        let ipo_no_lim =
            is_registration_ipo_no_limit(&m.code, m.list_date, market_session_date, td_since_list)
                || is_unopened_approval_ipo(&m.code, &m.name, m.list_date, open_days, t0_pos, bars);
        let lim_th = approx_limit_threshold_on(&m.code, &m.name, market_session_date);
        let open_ret = prev_ac
            .zip(cur.adj_open())
            .map(|(c0, o1)| (o1 / c0) - 1.0)
            .filter(|r| r.is_finite() && *r > -0.5 && *r < 2.0);
        let intraday_drawdown = if cur.high.is_finite() && cur.high > 0.0 && cur.close.is_finite() {
            Some(((cur.close / cur.high) - 1.0).min(0.0))
        } else {
            None
        };
        let mut is_lu = false;
        let touched_limit_up = !ipo_no_lim
            && prev_ac.is_some_and(|c0| {
                cur.high.is_finite()
                    && cur.high > 0.0
                    && cur.adj_factor.is_finite()
                    && cur.adj_factor > 0.0
                    && ((cur.high * cur.adj_factor / c0) - 1.0) >= lim_th
            });
        if let Some(r) = daily_ret {
            all_rets.push(r);
            if r > 0.0001 {
                up_count += 1;
            } else if r < -0.0001 {
                down_count += 1;
            } else {
                flat_count += 1;
            }
            if !ipo_no_lim && r >= lim_th {
                is_lu = true;
                limit_up_approx_count += 1;
            } else if !ipo_no_lim && r <= -lim_th {
                limit_down_approx_count += 1;
            }
            if r >= 0.05 {
                strong_5pct_count += 1;
            } else if r <= -0.05 {
                weak_5pct_count += 1;
            }
        }
        let touched_limit_up_broken = touched_limit_up && !is_lu;
        let is_one_word_lu = is_lu
            && !is_st
            && prev_ac.is_some_and(|c0| {
                open_ret.is_some_and(|o| o >= lim_th - 0.005)
                    && cur.low.is_finite()
                    && cur.low > 0.0
                    && cur.adj_factor.is_finite()
                    && cur.adj_factor > 0.0
                    && ((cur.low * cur.adj_factor / c0) - 1.0) >= lim_th - 0.015
            });
        let is_fade_stock = touched_limit_up_broken
            || intraday_drawdown.is_some_and(|dd| dd <= -0.04)
            || (open_ret.is_some_and(|o| o >= 0.03) && cur.close < cur.open);
        let is_big_loss = daily_ret.is_some_and(|r| r <= -0.07)
            || intraday_drawdown.is_some_and(|dd| dd <= -0.07)
            || (open_ret.is_some_and(|o| o >= 0.03) && daily_ret.is_some_and(|r| r <= -0.03))
            || (touched_limit_up_broken && intraday_drawdown.is_some_and(|dd| dd <= -0.045));

        // Consecutive limit-up streak today & ending yesterday (for ladder & promotion rate)
        let count_streak_at = |end_pos: usize| -> usize {
            let mut st = 0usize;
            let mut p = end_pos;
            while p > 0 {
                let d_p = open_days[p];
                let td_p = m.list_date.map(|ld| {
                    open_days[..=p]
                        .iter()
                        .rev()
                        .take_while(|&&d| d >= ld)
                        .count()
                });
                if is_registration_ipo_no_limit(&m.code, m.list_date, d_p, td_p)
                    || is_unopened_approval_ipo(&m.code, &m.name, m.list_date, open_days, p, bars)
                {
                    break;
                }
                let day_lim = approx_limit_threshold_on(&m.code, &m.name, d_p);
                let cur_b = bars.get(&d_p).filter(|b| b.is_traded());
                let prev_b = bars.get(&open_days[p - 1]);
                let hit = match (
                    cur_b.and_then(|b| b.adj_close()),
                    prev_b.and_then(|b| b.adj_close()),
                ) {
                    (Some(c1), Some(c0)) => ((c1 / c0) - 1.0) >= day_lim,
                    _ => false,
                };
                if hit {
                    st += 1;
                    p -= 1;
                } else {
                    break;
                }
            }
            st
        };
        let streak_days = if is_lu { count_streak_at(t0_pos) } else { 0 };
        let prev_streak_days = if t0_pos > 0 {
            count_streak_at(t0_pos - 1)
        } else {
            0
        };
        let prev_bar = (t0_pos > 0)
            .then(|| bars.get(&open_days[t0_pos - 1]))
            .flatten();
        let amount_vs_prev = prev_bar
            .filter(|pb| pb.is_traded() && pb.amount.is_finite() && pb.amount > 0.0 && amt > 0.0)
            .map(|pb| amt / pb.amount);
        let turnover_pct = cur.turnover.filter(|t| t.is_finite() && *t >= 0.0);
        let float_cap_yi = cur
            .float_cap_cny
            .filter(|fc| fc.is_finite() && *fc > 0.0)
            .map(|fc| fc / 1e8);
        let prev2_ac = (t0_pos >= 2)
            .then(|| bars.get(&open_days[t0_pos - 2]).and_then(|b| b.adj_close()))
            .flatten();
        let prev_lim_th = if t0_pos > 0 {
            approx_limit_threshold_on(&m.code, &m.name, open_days[t0_pos - 1])
        } else {
            lim_th
        };
        let prev_ipo_exempt = t0_pos > 0
            && (is_unopened_approval_ipo(
                &m.code,
                &m.name,
                m.list_date,
                open_days,
                t0_pos - 1,
                bars,
            ) || is_registration_ipo_no_limit(
                &m.code,
                m.list_date,
                open_days[t0_pos - 1],
                m.list_date.map(|ld| {
                    open_days[..t0_pos]
                        .iter()
                        .rev()
                        .take_while(|&&d| d >= ld)
                        .count()
                }),
            ));
        let prev_touched_limit_up_broken = !is_st
            && !prev_ipo_exempt
            && prev_streak_days == 0
            && prev_bar.zip(prev2_ac).is_some_and(|(pb, c0)| {
                pb.is_traded()
                    && pb.high.is_finite()
                    && pb.high > 0.0
                    && pb.adj_factor.is_finite()
                    && pb.adj_factor > 0.0
                    && ((pb.high * pb.adj_factor / c0) - 1.0) >= prev_lim_th
            });
        let prev_was_high_broken =
            !is_st && prev_streak_days == 0 && t0_pos >= 2 && count_streak_at(t0_pos - 2) >= 2;
        let microstructure = microstructures.get(&m.code).cloned();

        // Official 10-day (+100%) / 30-day (+200%) severe abnormal fluctuation monitor
        let (bench_code, _) = benchmark_for_stock(&m.code);
        let b_map = index_bars.get(bench_code);
        let stock_at = |k: usize| -> Option<f64> {
            if t0_pos < k {
                return None;
            }
            bars.get(&open_days[t0_pos - k])?.adj_close()
        };
        let bench_at = |k: usize| -> Option<f64> {
            if t0_pos < k {
                return None;
            }
            b_map?.get(&open_days[t0_pos - k])?.valid_close()
        };
        let anomaly = compute_stock_anomaly(
            &m.code,
            &m.name,
            ac_now,
            stock_at(9),
            stock_at(10),
            stock_at(29),
            stock_at(30),
            bench_at(0),
            bench_at(9),
            bench_at(10),
            bench_at(29),
            bench_at(30),
        );

        stock_snaps.insert(
            m.code.clone(),
            StockSnapshot {
                code: m.code.clone(),
                name: m.name.clone(),
                sw_industry: m.industry.clone(),
                is_st,
                lim_th,
                close: round6(cur.close),
                daily_ret,
                open_ret,
                intraday_drawdown,
                excess_ret: None,
                ret_3d,
                ret_5d,
                ret_20d,
                above_ma20,
                amount_cny: amt,
                amount_vs_prev,
                amount_ratio_20d,
                turnover_pct,
                float_cap_yi,
                close_pos,
                is_20d_high,
                is_limit_up: is_lu,
                is_one_word_lu,
                touched_limit_up_broken,
                prev_touched_limit_up_broken,
                prev_was_high_broken,
                is_fade_stock,
                is_big_loss,
                streak_days,
                prev_streak_days,
                anomaly,
                microstructure,
            },
        );
    }

    let eq_mean = finite_mean(&all_rets);
    let med_ret = finite_median(&all_rets);
    let eq_mean_5d = finite_mean(&all_rets_5d);
    let bench_day_rets: HashMap<NaiveDate, f64> = recent5_day_rets
        .into_iter()
        .filter_map(|(d, vals)| finite_mean(&vals).map(|m| (d, m)))
        .collect();
    if let Some(bm) = eq_mean {
        for snap in stock_snaps.values_mut() {
            snap.excess_ret = snap.daily_ret.map(|r| r - bm);
        }
    }

    let idx_out =
        collect_major_indices(market_session_date, t0_pos, open_days, index_bars, eq_mean);
    let major_indices = idx_out.major_indices;
    let csi_all_ret = idx_out.csi_all_ret;
    let csi300_ret = idx_out.csi300_ret;
    let gz2000_ret = idx_out.gz2000_ret;
    let dividend_ret = idx_out.dividend_ret;

    // Evaluate yesterday's lightweight PIT stage before `securities` is moved into `EntityIndex`.
    let previous_stage_opt = (t0_pos >= 2)
        .then(|| eval_historical_stage_at(t0_pos - 1, open_days, securities, bars_by_sec))
        .flatten();

    let market_pulse = MarketPulse {
        traded_stocks: stock_snaps.len(),
        up_count,
        down_count,
        flat_count,
        limit_up_approx_count,
        limit_down_approx_count,
        strong_5pct_count,
        weak_5pct_count,
        equal_weight_mean_ret: round_opt(eq_mean),
        median_ret: round_opt(med_ret),
        total_amount_billion_cny: round6(total_amount_cny / 1e8),
        major_indices,
    };

    MarketSnapshotsStage {
        stock_snaps,
        eq_mean,
        eq_mean_5d,
        bench_day_rets,
        recent5_start,
        total_amount_cny,
        csi_all_ret,
        csi300_ret,
        gz2000_ret,
        dividend_ret,
        previous_stage_opt,
        market_pulse,
    }
}
