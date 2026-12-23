//! Board heat percentile scoring, sentiment stage classification, and mainline family grouping.
use super::*;
use crate::domain::{
    anomaly::{
        StockAnomalyMonitor, approx_limit_threshold_on, is_registration_ipo_no_limit,
        is_unopened_approval_ipo,
    },
    market_catalog::{CompactDailyBar, SecurityMeta},
    microstructure::StockMicrostructure,
    news_scoring::POLICY_BACKING_LOOKBACK_DAYS,
    policy_config::HeatWeightsPolicy,
};
use chrono::{DateTime, NaiveDate, Timelike, Utc};
use std::collections::{BTreeSet, HashMap};

pub(super) struct StockSnapshot {
    pub(super) code: String,
    pub(super) name: String,
    pub(super) sw_industry: String,
    pub(super) is_st: bool,
    pub(super) lim_th: f64,
    pub(super) close: f64,
    pub(super) daily_ret: Option<f64>,
    pub(super) open_ret: Option<f64>,
    pub(super) intraday_drawdown: Option<f64>,
    pub(super) excess_ret: Option<f64>,
    pub(super) ret_3d: Option<f64>,
    pub(super) ret_5d: Option<f64>,
    pub(super) ret_20d: Option<f64>,
    pub(super) above_ma20: Option<bool>,
    pub(super) amount_cny: f64,
    pub(super) amount_vs_prev: Option<f64>,
    pub(super) amount_ratio_20d: Option<f64>,
    pub(super) turnover_pct: Option<f64>,
    pub(super) float_cap_yi: Option<f64>,
    pub(super) close_pos: Option<f64>,
    pub(super) is_20d_high: Option<bool>,
    pub(super) is_limit_up: bool,
    pub(super) is_one_word_lu: bool,
    pub(super) touched_limit_up_broken: bool,
    pub(super) prev_touched_limit_up_broken: bool,
    pub(super) prev_was_high_broken: bool,
    pub(super) is_fade_stock: bool,
    pub(super) is_big_loss: bool,
    pub(super) streak_days: usize,
    pub(super) prev_streak_days: usize,
    pub(super) anomaly: StockAnomalyMonitor,
    pub(super) microstructure: Option<StockMicrostructure>,
}

pub(super) struct RawHeatMetrics {
    pub(super) weighted_board_ret: Option<f64>,
    pub(super) weighted_excess_ret: Option<f64>,
    pub(super) excess_ret_5d: Option<f64>,
    pub(super) down_day_alpha_5d: Option<f64>,
    pub(super) breadth_raw: Option<f64>,
    pub(super) amount_ratio_20d: Option<f64>,
    pub(super) amount_ratio_3d_avg: Option<f64>,
    pub(super) market_amount_share: f64,
    pub(super) cont_lu_non_st_n: usize,
    pub(super) active_big_cap_count: usize,
    pub(super) top3_ret_5d: Option<f64>,
    pub(super) limit_up_strength: f64,
    pub(super) streak_strength: f64,
    pub(super) high_20d_amt_ratio: Option<f64>,
    pub(super) core_close_pos: Option<f64>,
    pub(super) high_pos_support_ratio: Option<f64>,
    pub(super) big_loss_amt_ratio: f64,
    pub(super) catalyst_raw: f64,
    pub(super) policy_backing_score: f64,
}

/// Cross-sectional percentile `[0.0, 100.0]` for continuous signed metrics (`None` preserved).
fn signed_percentiles(vals: &[Option<f64>]) -> Vec<Option<f64>> {
    let finite: Vec<f64> = vals
        .iter()
        .filter_map(|v| v.filter(|x| x.is_finite()))
        .collect();
    let n = finite.len();
    if n == 0 {
        return vec![None; vals.len()];
    }
    vals.iter()
        .map(|opt| {
            let x = (*opt).filter(|v| v.is_finite())?;
            if n == 1 {
                return Some(50.0);
            }
            let mut below = 0usize;
            let mut equal = 0usize;
            for &y in &finite {
                if y < x {
                    below += 1;
                } else if y == x {
                    equal += 1;
                }
            }
            let pct = ((below as f64) + 0.5 * (equal as f64)) / (n as f64) * 100.0;
            Some(pct.clamp(0.0, 100.0))
        })
        .collect()
}

/// Cross-sectional percentile for sparse non-negative event/intensity metrics:
/// `<= 0` maps strictly to `0.0`; positive observations map smoothly to `(15.0..=100.0]`.
fn sparse_positive_percentiles(vals: &[Option<f64>]) -> Vec<Option<f64>> {
    let positives: Vec<f64> = vals
        .iter()
        .filter_map(|v| v.filter(|x| x.is_finite() && *x > 0.0))
        .collect();
    let n_pos = positives.len();
    vals.iter()
        .map(|opt| {
            let x = (*opt).filter(|v| v.is_finite())?;
            if x <= 0.0 {
                return Some(0.0);
            }
            if n_pos <= 1 {
                return Some(80.0);
            }
            let mut below = 0usize;
            let mut equal = 0usize;
            for &y in &positives {
                if y < x {
                    below += 1;
                } else if y == x {
                    equal += 1;
                }
            }
            let rank_frac = ((below as f64) + 0.5 * (equal as f64)) / (n_pos as f64);
            Some((15.0 + 85.0 * rank_frac).clamp(0.0, 100.0))
        })
        .collect()
}

/// Weighted mean strictly over observed (`Some`) components without zero-filling missing values.
fn weighted_observed(parts: &[(Option<f64>, f64)], fallback: f64) -> f64 {
    let mut num = 0.0;
    let mut den = 0.0;
    for &(val, w) in parts {
        if let Some(x) = val.filter(|v| v.is_finite())
            && w > 0.0
        {
            num += x * w;
            den += w;
        }
    }
    if den > 0.0 {
        (num / den).clamp(0.0, 100.0)
    } else {
        fallback
    }
}

pub(super) fn attach_heat_scores_with_policy(
    snaps: &mut [BoardLinkageSnapshot],
    raw: &[RawHeatMetrics],
    total_market_amount_yi: f64,
    heat_policy: &HeatWeightsPolicy,
) {
    if snaps.is_empty() || snaps.len() != raw.len() {
        return;
    }
    let p_w_ex = signed_percentiles(
        &raw.iter()
            .map(|r| r.weighted_excess_ret)
            .collect::<Vec<_>>(),
    );
    let p_ex_5d = signed_percentiles(&raw.iter().map(|r| r.excess_ret_5d).collect::<Vec<_>>());
    let p_dn_alpha =
        signed_percentiles(&raw.iter().map(|r| r.down_day_alpha_5d).collect::<Vec<_>>());
    let p_breadth = signed_percentiles(&raw.iter().map(|r| r.breadth_raw).collect::<Vec<_>>());

    let p_ar_3d = signed_percentiles(
        &raw.iter()
            .map(|r| r.amount_ratio_3d_avg)
            .collect::<Vec<_>>(),
    );
    let p_ar_20d = signed_percentiles(&raw.iter().map(|r| r.amount_ratio_20d).collect::<Vec<_>>());
    let p_share = signed_percentiles(
        &raw.iter()
            .map(|r| Some(r.market_amount_share))
            .collect::<Vec<_>>(),
    );
    let p_big_cap = sparse_positive_percentiles(
        &raw.iter()
            .map(|r| Some(r.active_big_cap_count as f64))
            .collect::<Vec<_>>(),
    );

    let p_top3_5d = signed_percentiles(&raw.iter().map(|r| r.top3_ret_5d).collect::<Vec<_>>());
    let p_lu = sparse_positive_percentiles(
        &raw.iter()
            .map(|r| Some(r.limit_up_strength))
            .collect::<Vec<_>>(),
    );
    let p_streak = sparse_positive_percentiles(
        &raw.iter()
            .map(|r| Some(r.streak_strength))
            .collect::<Vec<_>>(),
    );
    let p_h20 =
        sparse_positive_percentiles(&raw.iter().map(|r| r.high_20d_amt_ratio).collect::<Vec<_>>());

    let p_cpos = signed_percentiles(&raw.iter().map(|r| r.core_close_pos).collect::<Vec<_>>());
    let p_hsup = sparse_positive_percentiles(
        &raw.iter()
            .map(|r| r.high_pos_support_ratio)
            .collect::<Vec<_>>(),
    );

    let p_cat =
        sparse_positive_percentiles(&raw.iter().map(|r| Some(r.catalyst_raw)).collect::<Vec<_>>());

    let full_market_mode = total_market_amount_yi >= 2000.0;
    for i in 0..snaps.len() {
        let r = &raw[i];
        let deviation_score = weighted_observed(
            &[
                (p_w_ex[i], 0.38),
                (p_ex_5d[i], 0.30),
                (p_dn_alpha[i], 0.17),
                (p_breadth[i], 0.15),
            ],
            50.0,
        );
        let capital_score = weighted_observed(
            &[
                (p_ar_3d[i], 0.35),
                (p_ar_20d[i], 0.25),
                (p_share[i], 0.25),
                (p_big_cap[i], 0.15),
            ],
            50.0,
        );
        // Bounded 20% share inside leader_score (= 5% of total composite_score) prevents single-stock overfit
        // while acknowledging consecutive-board height alongside 5d trend and limit-up breadth.
        let leader_base = weighted_observed(
            &[
                (p_top3_5d[i], 0.35),
                (p_lu[i], 0.25),
                (p_streak[i], 0.20),
                (p_h20[i], 0.20),
            ],
            50.0,
        );
        let leader_score = (leader_base - 30.0 * r.big_loss_amt_ratio).clamp(0.0, 100.0);
        let resilience_score = weighted_observed(&[(p_cpos[i], 0.55), (p_hsup[i], 0.45)], 50.0);
        let catalyst_score = p_cat[i].unwrap_or(0.0);
        // Empirical capacity guardrail on full A-share sessions (>=2000亿):
        // sub-capacity_floor_share market-turnover-share concepts without >=3 consecutive-board
        // depth lag in T+1 persistence -> smoothly dampens micro hijacking across regimes.
        let floor_share = heat_policy.capacity_floor_share.clamp(0.0, 0.5);
        let min_damper = heat_policy.capacity_min_damper.clamp(0.01, 1.0);
        let cap_scale = if full_market_mode
            && floor_share > 0.0
            && r.market_amount_share < floor_share
            && r.cont_lu_non_st_n < 3
        {
            let ref_unit = (floor_share / 4.0).max(1e-6);
            let frac = (1.0 + (r.market_amount_share.max(0.0) / ref_unit)).ln()
                / (1.0 + floor_share / ref_unit).ln();
            (min_damper + (1.0 - min_damper) * frac).clamp(min_damper, 1.0)
        } else {
            1.0
        };
        let composite_score = ((heat_policy.weighted_excess * deviation_score
            + heat_policy.volume_liquidity * capital_score
            + heat_policy.leader_echelon * leader_score
            + heat_policy.close_resilience * resilience_score
            + heat_policy.news_catalyst * catalyst_score)
            * cap_scale)
            .clamp(0.0, 100.0);

        snaps[i].heat = Some(BoardHeatBreakdown {
            composite_score: round6(composite_score),
            deviation_score: round6(deviation_score),
            capital_score: round6(capital_score),
            leader_score: round6(leader_score),
            resilience_score: round6(resilience_score),
            catalyst_score: round6(catalyst_score),
            weighted_board_ret: round_opt(r.weighted_board_ret),
            weighted_excess_ret: round_opt(r.weighted_excess_ret),
            excess_ret_5d: round_opt(r.excess_ret_5d),
            down_day_alpha_5d: round_opt(r.down_day_alpha_5d),
            amount_ratio_3d_avg: round_opt(r.amount_ratio_3d_avg),
            market_amount_share: round6(r.market_amount_share),
            active_big_cap_count: r.active_big_cap_count,
            top3_ret_5d: round_opt(r.top3_ret_5d),
            high_20d_amt_ratio: round_opt(r.high_20d_amt_ratio),
            core_close_pos: round_opt(r.core_close_pos),
            high_pos_support_ratio: round_opt(r.high_pos_support_ratio),
            big_loss_amt_ratio: round6(r.big_loss_amt_ratio),
            catalyst_weighted_raw: (r.catalyst_raw > 0.0).then(|| round6(r.catalyst_raw)),
            policy_backing_score: (r.policy_backing_score > 0.0)
                .then(|| round6(r.policy_backing_score)),
        });
    }
}

/// Pure, market-size-normalized 6-stage short-term sentiment classifier.
/// Orders extreme ice-point and high-tide divergence BEFORE panic-ebb so broad 5,000-stock
/// sessions do not mislabel healthy high-volume divergence (+4% prev-LU) as `退潮核按钮`.
#[allow(clippy::too_many_arguments)]
pub fn classify_sentiment_stage(
    traded_stocks: usize,
    up_count: usize,
    non_st_lu: usize,
    max_streak: usize,
    broken_board_rate: Option<f64>,
    big_loss_count: usize,
    prev_limit_up_close_ret: Option<f64>,
    prev_continuous_close_ret: Option<f64>,
    broken_high_streak_avg_ret: Option<f64>,
    first_to_second_rate: Option<f64>,
) -> (&'static str, String) {
    let market_up_ratio = if traded_stocks > 0 {
        (up_count as f64) / (traded_stocks as f64)
    } else {
        0.5
    };
    let big_loss_ratio = if traded_stocks > 0 {
        (big_loss_count as f64) / (traded_stocks as f64)
    } else {
        0.0
    };
    let full_mkt = traded_stocks >= 500;
    let fmt_pct = |v: Option<f64>| {
        v.map(|r| format!("{:+.1}%", r * 100.0))
            .unwrap_or_else(|| "-".into())
    };
    let fmt_rate = |v: Option<f64>| {
        v.map(|r| format!("{:.0}%", r * 100.0))
            .unwrap_or_else(|| "-".into())
    };

    // 1. Extreme Ice Point (`冰点`): MUST exhibit genuine limit-up breadth contraction (`<= 45`)
    //    AND weak profitability (`prev_lu < +0.8%`), so a high-volume post-climax churn session
    //    with 60+ limit-ups and a denominator-depressed 1->2 rate (e.g. 12-01) never mislabels as ice!
    let ice_breadth = full_mkt
        && non_st_lu <= 45
        && prev_limit_up_close_ret.is_none_or(|r| r < 0.008)
        && (prev_limit_up_close_ret.is_some_and(|r| r <= -0.015)
            || (market_up_ratio < 0.30
                && (non_st_lu <= 38 || first_to_second_rate.is_some_and(|r| r <= 0.12)))
            || (non_st_lu <= 35 && max_streak <= 4));
    if ice_breadth {
        return (
            "冰点",
            format!(
                "非ST涨停仅{non_st_lu}家、1进2{}、昨涨停{}、红盘率{:.0}%，情绪冰点留意破局拐点",
                fmt_rate(first_to_second_rate),
                fmt_pct(prev_limit_up_close_ret),
                market_up_ratio * 100.0
            ),
        );
    }

    // 2. High-Tide Divergence (`高潮分歧`): strong yesterday profitability (+2%+) WITH active limit-ups
    //    AND elevated broken-board / big-loss churn — must precede `退潮核按钮`!
    //    Covers both broad high-tide churn (`>=65` LU + `>=34%` broken / `>=3.5%` big-loss)
    //    and severe climax washout where heavy broken boards cut sealed count to `50..64`
    //    (e.g. 11-24: 57 sealed + 94 broken = 62% broken, 463 big-loss, +4.1% prev-LU).
    let high_tide_div = prev_limit_up_close_ret.is_some_and(|r| r >= 0.020)
        && (((!full_mkt || non_st_lu >= 65)
            && (broken_board_rate.is_some_and(|b| b >= 0.34)
                || (full_mkt && big_loss_ratio >= 0.035)))
            || ((!full_mkt || non_st_lu >= 50)
                && (broken_board_rate.is_some_and(|b| b >= 0.48)
                    || (full_mkt && big_loss_ratio >= 0.05))));
    if high_tide_div {
        return (
            "高潮分歧",
            format!(
                "昨涨停{}、涨停{non_st_lu}家但伴随炸板率{}与大面{big_loss_count}家，前排强但盘中分歧加大",
                fmt_pct(prev_limit_up_close_ret),
                fmt_rate(broken_board_rate)
            ),
        );
    }

    // 3. Panic Ebb (`退潮核按钮`): genuine negative feedback across relay/high-streak stocks.
    let panic_ebb = prev_limit_up_close_ret.is_some_and(|r| r <= -0.012)
        || (prev_continuous_close_ret.is_some_and(|r| r <= -0.020)
            && (!full_mkt || big_loss_ratio >= 0.04))
        || (broken_high_streak_avg_ret.is_some_and(|r| r <= -0.045)
            && (!full_mkt || big_loss_ratio >= 0.04))
        || (broken_board_rate.is_some_and(|b| b >= 0.45)
            && (!full_mkt || big_loss_ratio >= 0.05)
            && prev_limit_up_close_ret.is_none_or(|r| r <= 0.005));
    if panic_ebb {
        return (
            "退潮核按钮",
            format!(
                "昨涨停{}、昨连板{}、炸板率{}、大面{big_loss_count}家，短线接力负反馈显著",
                fmt_pct(prev_limit_up_close_ret),
                fmt_pct(prev_continuous_close_ret),
                fmt_rate(broken_board_rate)
            ),
        );
    }

    // 4. Main Rally (`主升活跃`): broad limit-up participation, positive relay profit, contained fade.
    if (!full_mkt || non_st_lu >= 60)
        && prev_limit_up_close_ret.is_some_and(|r| r >= 0.012)
        && broken_board_rate.is_none_or(|b| b < 0.33)
        && (!full_mkt || big_loss_ratio < 0.035)
    {
        return (
            "主升活跃",
            format!(
                "涨停{non_st_lu}家、最高{max_streak}板、昨涨停{}且炸板可控（{}）",
                fmt_pct(prev_limit_up_close_ret),
                fmt_rate(broken_board_rate)
            ),
        );
    }

    // 5. Recovery Warming (`修复升温`): clearly positive relay profitability or broad red market,
    //    guarded against extreme broken-board/big-loss churn sessions.
    let severe_churn = broken_board_rate.is_some_and(|b| b >= 0.48)
        || (full_mkt && big_loss_ratio >= 0.06 && broken_board_rate.is_some_and(|b| b >= 0.42));
    if !severe_churn
        && (prev_limit_up_close_ret.is_some_and(|r| r >= 0.008)
            || (market_up_ratio >= 0.58 && prev_limit_up_close_ret.is_none_or(|r| r > 0.0)))
    {
        return (
            "修复升温",
            format!(
                "红盘率{:.0}%、昨涨停{}、炸板率{}，短线赚钱效应回暖",
                market_up_ratio * 100.0,
                fmt_pct(prev_limit_up_close_ret),
                fmt_rate(broken_board_rate)
            ),
        );
    }

    // 6. Sideways Rotation (`震荡轮动`): neither broad panic nor strong rally.
    (
        "震荡轮动",
        format!(
            "非ST涨停{non_st_lu}家、最高{max_streak}板、昨涨停{}、大面{big_loss_count}家，局部题材轮动",
            fmt_pct(prev_limit_up_close_ret)
        ),
    )
}

/// Lightweight strictly-PIT sentiment stage evaluation for an earlier session (`pos < t0_pos`)
/// using the already-loaded `bars_by_sec` window (zero extra DB queries).
pub(super) fn eval_historical_stage_at(
    pos: usize,
    open_days: &[NaiveDate],
    securities: &[SecurityMeta],
    bars_by_sec: &HashMap<String, HashMap<NaiveDate, CompactDailyBar>>,
) -> Option<&'static str> {
    if pos < 2 || pos >= open_days.len() {
        return None;
    }
    let d_cur = open_days[pos];
    let d_prev = open_days[pos - 1];
    let d_prev2 = open_days[pos - 2];

    let mut traded = 0usize;
    let mut up_n = 0usize;
    let mut non_st_lu = 0usize;
    let mut max_streak = 0usize;
    let mut broken_lu = 0usize;
    let mut big_loss = 0usize;
    let mut prev_lu_rets = Vec::new();
    let mut prev_cont_rets = Vec::new();
    let mut broken_high_rets = Vec::new();
    let mut prev_first_n = 0usize;
    let mut prev_first_up = 0usize;

    for m in securities {
        let Some(bars) = bars_by_sec.get(&m.code) else {
            continue;
        };
        let Some(cur) = bars.get(&d_cur).filter(|b| b.is_traded()) else {
            continue;
        };
        let Some(ac_now) = cur.adj_close() else {
            continue;
        };
        traded += 1;
        let is_st = m.name.contains("ST");
        let td_since_list = m.list_date.map(|ld| {
            open_days[..=pos]
                .iter()
                .rev()
                .take_while(|&&d| d >= ld)
                .count()
        });
        let ipo_no_lim = is_registration_ipo_no_limit(&m.code, m.list_date, d_cur, td_since_list)
            || is_unopened_approval_ipo(&m.code, &m.name, m.list_date, open_days, pos, bars);
        let lim_th = approx_limit_threshold_on(&m.code, &m.name, d_cur);
        let prev_ac = bars.get(&d_prev).and_then(|b| b.adj_close());
        let dret = prev_ac
            .map(|c0| (ac_now / c0) - 1.0)
            .filter(|r| r.is_finite() && *r > -0.5 && *r < 2.0);
        if dret.is_some_and(|r| r > 0.0001) {
            up_n += 1;
        }
        if is_st || ipo_no_lim {
            continue;
        }
        let is_lu = dret.is_some_and(|r| r >= lim_th);
        let touched = prev_ac.is_some_and(|c0| {
            cur.high.is_finite()
                && cur.high > 0.0
                && cur.adj_factor.is_finite()
                && cur.adj_factor > 0.0
                && ((cur.high * cur.adj_factor / c0) - 1.0) >= lim_th
        });
        let dd = (cur.high.is_finite() && cur.high > 0.0 && cur.close.is_finite())
            .then(|| ((cur.close / cur.high) - 1.0).min(0.0));
        let open_r = prev_ac
            .zip(cur.adj_open())
            .map(|(c0, o1)| (o1 / c0) - 1.0)
            .filter(|r| r.is_finite());
        let is_bl = dret.is_some_and(|r| r <= -0.07)
            || dd.is_some_and(|x| x <= -0.07)
            || (open_r.is_some_and(|o| o >= 0.03) && dret.is_some_and(|r| r <= -0.03))
            || (touched && !is_lu && dd.is_some_and(|x| x <= -0.045));
        if is_bl {
            big_loss += 1;
        }
        if is_lu {
            non_st_lu += 1;
            let mut st = 1usize;
            let mut p = pos - 1;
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
                let b1 = bars.get(&d_p).and_then(|b| b.adj_close());
                let b0 = bars.get(&open_days[p - 1]).and_then(|b| b.adj_close());
                if let (Some(c1), Some(c0)) = (b1, b0)
                    && ((c1 / c0) - 1.0) >= day_lim
                {
                    st += 1;
                    p -= 1;
                } else {
                    break;
                }
            }
            if st > max_streak {
                max_streak = st;
            }
        } else if touched {
            broken_lu += 1;
        }

        // Yesterday limit-up check (d_prev vs d_prev2)
        let prev_ipo_exempt =
            is_unopened_approval_ipo(&m.code, &m.name, m.list_date, open_days, pos - 1, bars)
                || is_registration_ipo_no_limit(
                    &m.code,
                    m.list_date,
                    d_prev,
                    m.list_date.map(|ld| {
                        open_days[..pos]
                            .iter()
                            .rev()
                            .take_while(|&&d| d >= ld)
                            .count()
                    }),
                );
        let prev_lim_th = approx_limit_threshold_on(&m.code, &m.name, d_prev);
        if !prev_ipo_exempt
            && let (Some(c1), Some(c0)) = (
                bars.get(&d_prev).and_then(|b| b.adj_close()),
                bars.get(&d_prev2).and_then(|b| b.adj_close()),
            )
            && ((c1 / c0) - 1.0) >= prev_lim_th
        {
            if let Some(r) = dret {
                prev_lu_rets.push(r);
            }
            let prev2_lim_th = approx_limit_threshold_on(&m.code, &m.name, d_prev2);
            let prev2_ipo_exempt = pos >= 2
                && is_unopened_approval_ipo(
                    &m.code,
                    &m.name,
                    m.list_date,
                    open_days,
                    pos - 2,
                    bars,
                );
            let prev2_lu = pos >= 3
                && !prev2_ipo_exempt
                && bars
                    .get(&open_days[pos - 3])
                    .and_then(|b| b.adj_close())
                    .is_some_and(|c_old| ((c0 / c_old) - 1.0) >= prev2_lim_th);
            if prev2_lu {
                if let Some(r) = dret {
                    prev_cont_rets.push(r);
                    if !is_lu {
                        broken_high_rets.push(r);
                    }
                }
            } else {
                prev_first_n += 1;
                if is_lu {
                    prev_first_up += 1;
                }
            }
        }
    }
    if traded == 0 {
        return None;
    }
    let brk_rate = if non_st_lu + broken_lu > 0 {
        Some((broken_lu as f64) / ((non_st_lu + broken_lu) as f64))
    } else {
        None
    };
    let f2s = (prev_first_n > 0).then(|| (prev_first_up as f64) / (prev_first_n as f64));
    let (st, _) = classify_sentiment_stage(
        traded,
        up_n,
        non_st_lu,
        max_streak,
        brk_rate,
        big_loss,
        finite_mean(&prev_lu_rets),
        finite_mean(&prev_cont_rets),
        finite_mean(&broken_high_rets),
        f2s,
    );
    Some(st)
}

/// Group overlapping top-hot CLS concept boards into independent mainline families
/// by shared limit-up leaders / top-gainer overlap (removes sub-concept double-counting).
pub(super) fn build_mainline_families(top_hot: &[BoardLinkageSnapshot]) -> Vec<MainlineFamily> {
    struct Acc {
        family_name: String,
        anchor_board_code: String,
        anchor_heat: f64,
        anchor_amount_yi: f64,
        lu_codes: BTreeSet<String>,
        lead_codes: BTreeSet<String>,
        top_streak_codes: BTreeSet<String>,
        max_streak: usize,
        member_boards: Vec<String>,
        member_board_codes: Vec<String>,
        leader_labels: Vec<(usize, f64, String)>,
    }

    let mut families: Vec<Acc> = Vec::new();
    for b in top_hot.iter().take(18) {
        let lu_set: BTreeSet<String> = b
            .top_stocks
            .iter()
            .filter(|s| s.is_limit_up_approx)
            .map(|s| s.security_id.clone())
            .collect();
        let lead_set: BTreeSet<String> = b
            .top_stocks
            .iter()
            .take(5)
            .map(|s| s.security_id.clone())
            .collect();
        let streak_set: BTreeSet<String> = b
            .top_stocks
            .iter()
            .filter(|s| s.streak_days.is_some_and(|st| st >= 2))
            .map(|s| s.security_id.clone())
            .collect();
        let b_max_streak = b
            .top_stocks
            .iter()
            .filter_map(|s| s.streak_days)
            .max()
            .unwrap_or(usize::from(b.limit_up_count > 0));

        let mut best_match: Option<usize> = None;
        for (fi, fam) in families.iter().enumerate() {
            let shared_streak = streak_set.intersection(&fam.top_streak_codes).count();
            let shared_lu = lu_set.intersection(&fam.lu_codes).count();
            let shared_lead = lead_set.intersection(&fam.lead_codes).count();
            let union_lead = lead_set.union(&fam.lead_codes).count().max(1);
            let jaccard = (shared_lead as f64) / (union_lead as f64);
            if shared_streak >= 2 || shared_lu >= 2 || shared_lead >= 2 || jaccard >= 0.35 {
                best_match = Some(fi);
                break;
            }
        }

        if let Some(fi) = best_match {
            let fam = &mut families[fi];
            fam.lu_codes.extend(lu_set);
            fam.lead_codes.extend(lead_set);
            fam.top_streak_codes.extend(streak_set);
            if b_max_streak > fam.max_streak {
                fam.max_streak = b_max_streak;
            }
            fam.member_boards.push(b.board_name.clone());
            fam.member_board_codes.push(b.board_code.clone());
            for s in b.top_stocks.iter().take(4) {
                let st = s.streak_days.unwrap_or(usize::from(s.is_limit_up_approx));
                let lbl = if let Some(sd) = s.streak_days {
                    format!("{}({sd}板)", s.security_name)
                } else {
                    s.security_name.clone()
                };
                if !fam.leader_labels.iter().any(|(_, _, x)| x == &lbl) {
                    fam.leader_labels.push((st, s.amount_billion_cny, lbl));
                }
            }
        } else {
            let mut leader_labels = Vec::new();
            for s in b.top_stocks.iter().take(4) {
                let st = s.streak_days.unwrap_or(usize::from(s.is_limit_up_approx));
                let lbl = if let Some(sd) = s.streak_days {
                    format!("{}({sd}板)", s.security_name)
                } else {
                    s.security_name.clone()
                };
                leader_labels.push((st, s.amount_billion_cny, lbl));
            }
            families.push(Acc {
                family_name: b.board_name.clone(),
                anchor_board_code: b.board_code.clone(),
                anchor_heat: b.heat.as_ref().map(|h| h.composite_score).unwrap_or(0.0),
                anchor_amount_yi: b.board_amount_billion_cny,
                lu_codes: lu_set,
                lead_codes: lead_set,
                top_streak_codes: streak_set,
                max_streak: b_max_streak,
                member_boards: vec![b.board_name.clone()],
                member_board_codes: vec![b.board_code.clone()],
                leader_labels,
            });
        }
    }

    families
        .into_iter()
        .take(6)
        .map(|mut f| {
            f.leader_labels
                .sort_by(|a, b| b.0.cmp(&a.0).then_with(|| b.1.total_cmp(&a.1)));
            MainlineFamily {
                family_name: f.family_name,
                anchor_board_code: f.anchor_board_code,
                anchor_heat: round6(f.anchor_heat),
                anchor_amount_yi: round6(f.anchor_amount_yi),
                unique_limit_up_count: f.lu_codes.len(),
                max_streak: f.max_streak,
                member_boards: f.member_boards,
                member_board_codes: f.member_board_codes,
                top_leaders: f
                    .leader_labels
                    .into_iter()
                    .take(4)
                    .map(|(_, _, l)| l)
                    .collect(),
            }
        })
        .collect()
}

/// Trading-day distance (`1..=POLICY_BACKING_LOOKBACK_DAYS`) between a historical news timestamp
/// (strictly before current session's `prev_close_start`) and `open_days[t0_pos]`.
pub(super) fn trading_days_since_publication(
    published_at: DateTime<Utc>,
    open_days: &[NaiveDate],
    t0_pos: usize,
) -> Option<usize> {
    let sh = published_at.with_timezone(&chrono_tz::Asia::Shanghai);
    let pub_date = sh.date_naive();
    let eff_pos = if sh.hour() >= 15 {
        open_days.iter().position(|&d| d > pub_date)?
    } else {
        open_days.iter().position(|&d| d >= pub_date)?
    };
    if eff_pos >= t0_pos {
        return None;
    }
    let delta = t0_pos - eff_pos;
    (1..=POLICY_BACKING_LOOKBACK_DAYS)
        .contains(&delta)
        .then_some(delta)
}
