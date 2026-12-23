//! Board heat percentile scoring, sentiment stage classification, and mainline family grouping.
mod families;
mod sentiment;

pub(in crate::domain::daily_brief) use families::{
    build_mainline_families, trading_days_since_publication,
};
pub use sentiment::classify_sentiment_stage;
pub(in crate::domain::daily_brief) use sentiment::eval_historical_stage_at;

use crate::domain::{
    anomaly::StockAnomalyMonitor,
    daily_brief::{BoardHeatBreakdown, BoardLinkageSnapshot, round_opt, round6},
    microstructure::StockMicrostructure,
    policy_config::HeatWeightsPolicy,
};

pub(in crate::domain::daily_brief) struct StockSnapshot {
    pub(in crate::domain::daily_brief) code: String,
    pub(in crate::domain::daily_brief) name: String,
    pub(in crate::domain::daily_brief) sw_industry: String,
    pub(in crate::domain::daily_brief) is_st: bool,
    pub(in crate::domain::daily_brief) lim_th: f64,
    pub(in crate::domain::daily_brief) close: f64,
    pub(in crate::domain::daily_brief) daily_ret: Option<f64>,
    pub(in crate::domain::daily_brief) open_ret: Option<f64>,
    pub(in crate::domain::daily_brief) intraday_drawdown: Option<f64>,
    pub(in crate::domain::daily_brief) excess_ret: Option<f64>,
    pub(in crate::domain::daily_brief) ret_3d: Option<f64>,
    pub(in crate::domain::daily_brief) ret_5d: Option<f64>,
    pub(in crate::domain::daily_brief) ret_20d: Option<f64>,
    pub(in crate::domain::daily_brief) above_ma20: Option<bool>,
    pub(in crate::domain::daily_brief) amount_cny: f64,
    pub(in crate::domain::daily_brief) amount_vs_prev: Option<f64>,
    pub(in crate::domain::daily_brief) amount_ratio_20d: Option<f64>,
    pub(in crate::domain::daily_brief) turnover_pct: Option<f64>,
    pub(in crate::domain::daily_brief) float_cap_yi: Option<f64>,
    pub(in crate::domain::daily_brief) close_pos: Option<f64>,
    pub(in crate::domain::daily_brief) is_20d_high: Option<bool>,
    pub(in crate::domain::daily_brief) is_limit_up: bool,
    pub(in crate::domain::daily_brief) is_one_word_lu: bool,
    pub(in crate::domain::daily_brief) touched_limit_up_broken: bool,
    pub(in crate::domain::daily_brief) prev_touched_limit_up_broken: bool,
    pub(in crate::domain::daily_brief) prev_was_high_broken: bool,
    pub(in crate::domain::daily_brief) is_fade_stock: bool,
    pub(in crate::domain::daily_brief) is_big_loss: bool,
    pub(in crate::domain::daily_brief) streak_days: usize,
    pub(in crate::domain::daily_brief) prev_streak_days: usize,
    pub(in crate::domain::daily_brief) anomaly: StockAnomalyMonitor,
    pub(in crate::domain::daily_brief) microstructure: Option<StockMicrostructure>,
}

pub(in crate::domain::daily_brief) struct RawHeatMetrics {
    pub(in crate::domain::daily_brief) weighted_board_ret: Option<f64>,
    pub(in crate::domain::daily_brief) weighted_excess_ret: Option<f64>,
    pub(in crate::domain::daily_brief) excess_ret_5d: Option<f64>,
    pub(in crate::domain::daily_brief) down_day_alpha_5d: Option<f64>,
    pub(in crate::domain::daily_brief) breadth_raw: Option<f64>,
    pub(in crate::domain::daily_brief) amount_ratio_20d: Option<f64>,
    pub(in crate::domain::daily_brief) amount_ratio_3d_avg: Option<f64>,
    pub(in crate::domain::daily_brief) market_amount_share: f64,
    pub(in crate::domain::daily_brief) cont_lu_non_st_n: usize,
    pub(in crate::domain::daily_brief) active_big_cap_count: usize,
    pub(in crate::domain::daily_brief) top3_ret_5d: Option<f64>,
    pub(in crate::domain::daily_brief) limit_up_strength: f64,
    pub(in crate::domain::daily_brief) streak_strength: f64,
    pub(in crate::domain::daily_brief) high_20d_amt_ratio: Option<f64>,
    pub(in crate::domain::daily_brief) core_close_pos: Option<f64>,
    pub(in crate::domain::daily_brief) high_pos_support_ratio: Option<f64>,
    pub(in crate::domain::daily_brief) big_loss_amt_ratio: f64,
    pub(in crate::domain::daily_brief) catalyst_raw: f64,
    pub(in crate::domain::daily_brief) policy_backing_score: f64,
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

pub(in crate::domain::daily_brief) fn attach_heat_scores_with_policy(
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
