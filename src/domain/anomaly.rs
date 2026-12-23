//! A-share 10-day (+100%) / 30-day (+200%) severe abnormal fluctuation (严重异常波动)
//! deviation monitor & news catalyst quality classifier (pure domain logic).
use super::news_enrichment::is_recap_or_digest_title;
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

/// Date when ChiNext (`300/301/302`) switched from 10% (ST 5%) approval-system limits
/// to 20% registration-reform limits (including ST) and 5-day no-limit IPO rules.
const CHINEXT_REFORM_DATE: chrono::NaiveDate = match chrono::NaiveDate::from_ymd_opt(2020, 8, 24) {
    Some(d) => d,
    None => unreachable!(),
};

/// Date when Main Board (`00/60`) registration-reform 5-day no-limit IPO rules took effect.
const MAIN_BOARD_REFORM_DATE: chrono::NaiveDate = match chrono::NaiveDate::from_ymd_opt(2023, 4, 10)
{
    Some(d) => d,
    None => unreachable!(),
};

fn is_chinext_code(code: &str) -> bool {
    code.starts_with("300") || code.starts_with("301") || code.starts_with("302")
}

fn is_star_code(code: &str) -> bool {
    code.starts_with("688") || code.starts_with("689")
}

/// Date-aware approximate daily limit-up threshold by A-share board, ST status & historical regime.
/// - BSE (`.BJ`): 30% (including ST)
/// - STAR (`688/689`): 20% (including ST, launched 2019-07-22)
/// - ChiNext (`300/301/302`): 20% (including ST) on/after `2020-08-24`; prior to `2020-08-24`, 10% (ST 5%)
/// - Main board ST (`00/60` with `ST`): 5%
/// - Main board non-ST: 10%
pub fn approx_limit_threshold_on(code: &str, name: &str, session_date: chrono::NaiveDate) -> f64 {
    if code.ends_with(".BJ") {
        0.295
    } else if is_star_code(code) || (is_chinext_code(code) && session_date >= CHINEXT_REFORM_DATE) {
        0.195
    } else if name.contains("ST") {
        0.047
    } else {
        0.095
    }
}

/// Approximate daily limit-up threshold under the current post-reform A-share regime.
pub fn approx_limit_threshold(code: &str, name: &str) -> f64 {
    approx_limit_threshold_on(code, name, CHINEXT_REFORM_DATE)
}

/// Official statutory daily price-limit ratio (`0.05` / `0.10` / `0.20` / `0.30`).
pub fn statutory_limit_ratio(code: &str, name: &str) -> f64 {
    if code.ends_with(".BJ") {
        0.30
    } else if code.starts_with("300")
        || code.starts_with("301")
        || code.starts_with("302")
        || code.starts_with("688")
        || code.starts_with("689")
    {
        0.20
    } else if name.contains("ST") {
        0.05
    } else {
        0.10
    }
}

/// Tick-rounded (0.01 CNY) next-session limit-up and limit-down reference prices.
pub fn limit_price_band(prev_close: f64, code: &str, name: &str) -> Option<(f64, f64)> {
    if !prev_close.is_finite() || prev_close <= 0.0 {
        return None;
    }
    let ratio = statutory_limit_ratio(code, name);
    let up = ((prev_close * (1.0 + ratio)) * 100.0).round() / 100.0;
    let dn = ((prev_close * (1.0 - ratio)) * 100.0).round() / 100.0;
    Some((up, dn))
}

/// Registration-reform IPO exemption: first 5 trading sessions have no daily price limit
/// (STAR since 2019-07-22, ChiNext IPOs listed >= 2020-08-24, BSE, and Main Board IPOs >= 2023-04-10).
pub fn is_registration_ipo_no_limit(
    code: &str,
    list_date: Option<chrono::NaiveDate>,
    session_date: chrono::NaiveDate,
    trading_days_since_list: Option<usize>,
) -> bool {
    let Some(ld) = list_date else {
        return false;
    };
    let is_reg_board = is_star_code(code)
        || code.ends_with(".BJ")
        || (is_chinext_code(code) && ld >= CHINEXT_REFORM_DATE)
        || ld >= MAIN_BOARD_REFORM_DATE;
    if !is_reg_board || session_date < ld {
        return false;
    }
    match trading_days_since_list {
        Some(n) => (1..=5).contains(&n),
        None => (session_date - ld).num_days() < 7,
    }
}

/// Detect pre-registration approval-system unopened IPOs (`未开板核准制新股`), whose IPO day-1
/// (+44% cap) and consecutive unopened one-word 10% boards (`low >= high * 0.998`) are lottery
/// price-discovery boards rather than tradable secondary-market relay sentiment.
///
/// Applies strictly to Main Board IPOs listed before `2023-04-10` and ChiNext IPOs listed before
/// `2020-08-24`. Once the stock opens its board on any session (`low < high * 0.998`), this
/// returns `false` on that session and every subsequent session.
pub fn is_unopened_approval_ipo(
    code: &str,
    name: &str,
    list_date: Option<chrono::NaiveDate>,
    open_days: &[chrono::NaiveDate],
    pos: usize,
    bars: &std::collections::HashMap<chrono::NaiveDate, super::market_catalog::CompactDailyBar>,
) -> bool {
    let Some(ld) = list_date else {
        return false;
    };
    let Some(&session_date) = open_days.get(pos) else {
        return false;
    };
    if session_date < ld || is_star_code(code) || code.ends_with(".BJ") {
        return false;
    }
    let is_approval_ipo = if is_chinext_code(code) {
        ld < CHINEXT_REFORM_DATE
    } else {
        ld < MAIN_BOARD_REFORM_DATE
    };
    if !is_approval_ipo {
        return false;
    }
    if session_date == ld {
        return true;
    }
    // Only consider stocks whose listing date falls inside the active lookback window (~36 sessions);
    // stocks listed earlier than `open_days[0]` are well past any unopened IPO phase.
    let Some(&first_open) = open_days.first() else {
        return false;
    };
    if ld < first_open {
        return false;
    }
    let ld_pos = open_days[..=pos].partition_point(|&d| d < ld);
    if ld_pos >= pos {
        return true;
    }
    for k in (ld_pos + 1)..=pos {
        let d_cur = open_days[k];
        let d_prev = open_days[k - 1];
        let Some(cur) = bars.get(&d_cur).filter(|b| b.is_traded()) else {
            return false;
        };
        let (Some(ac_now), Some(prev_ac)) = (
            cur.adj_close(),
            bars.get(&d_prev).and_then(|b| b.adj_close()),
        ) else {
            return false;
        };
        let lim_th = approx_limit_threshold_on(code, name, d_cur);
        let is_one_word_lu = cur.high.is_finite()
            && cur.high > 0.0
            && cur.low.is_finite()
            && cur.low >= cur.high * 0.998
            && ((ac_now / prev_ac) - 1.0) >= lim_th;
        if !is_one_word_lu {
            return false;
        }
    }
    true
}

/// Select the closest available benchmark index in `index_daily` for a given A-share security.
/// Returns `(benchmark_code, is_approximate)`.
/// - STAR (`688/689xxx.SH`): `000680.SH` (科创综指, official SSE STAR composite -> exact!)
/// - SH Main (`60xxxx.SH`): `000001.SH` (上证指数, proxy for 上证A指)
/// - ChiNext (`300/301/302xxx.SZ`): `399006.SZ` (创业板指, proxy for 创业板综)
/// - SZ Main / BSE: `000985.CSI` (中证全指, proxy for 深证A指 / 北证50)
pub fn benchmark_for_stock(code: &str) -> (&'static str, bool) {
    if (code.starts_with("688") || code.starts_with("689")) && code.ends_with(".SH") {
        ("000680.SH", false)
    } else if code.ends_with(".SH") {
        ("000001.SH", true)
    } else if code.starts_with("300") || code.starts_with("301") || code.starts_with("302") {
        ("399006.SZ", true)
    } else {
        ("000985.CSI", true)
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct StockAnomalyMonitor {
    pub benchmark_code: String,
    pub benchmark_approx: bool,
    /// Cumulative 10-trading-day return minus benchmark 10-day return (threshold `+1.00`).
    pub dev_10d: Option<f64>,
    /// Cumulative 30-trading-day return minus benchmark 30-day return (threshold `+2.00`).
    pub dev_30d: Option<f64>,
    /// Max next-day return from today's close before hitting 10d `+100%` (rolling base `t-9`, assuming flat benchmark).
    pub next_day_headroom_10d: Option<f64>,
    /// Max next-day return from today's close before hitting 30d `+200%` (rolling base `t-29`, assuming flat benchmark).
    pub next_day_headroom_30d: Option<f64>,
    /// Minimum of `next_day_headroom_10d` and `next_day_headroom_30d`.
    pub next_day_min_headroom: Option<f64>,
    /// `"safe"` | `"watch"` | `"imminent"` | `"triggered"`
    pub status: String,
    /// Short Chinese badge, e.g. `"已触红线"` | `"明日涨停触线"` | `"高位预警"` | `"安全"`.
    pub status_label: String,
}

/// Compute 10-trading-day (+100%) and 30-trading-day (+200%) severe abnormal fluctuation
/// metrics from ordered adjusted closes (stock & benchmark aligned by trading session).
///
/// `stock_adj_closes` and `bench_closes` end on the current session `t` (index `last = len - 1`).
/// Missing benchmark entries fall back to `0.0` benchmark return (explicitly flagged approximate).
#[allow(clippy::too_many_arguments)]
pub fn compute_stock_anomaly(
    code: &str,
    name: &str,
    stock_now: f64,
    stock_t_minus_9: Option<f64>,
    stock_t_minus_10: Option<f64>,
    stock_t_minus_29: Option<f64>,
    stock_t_minus_30: Option<f64>,
    bench_now: Option<f64>,
    bench_t_minus_9: Option<f64>,
    bench_t_minus_10: Option<f64>,
    bench_t_minus_29: Option<f64>,
    bench_t_minus_30: Option<f64>,
) -> StockAnomalyMonitor {
    let (bench_code, mut bench_approx) = benchmark_for_stock(code);
    let lim_th = approx_limit_threshold(code, name);

    let bench_ret = |prev: Option<f64>| -> (f64, bool) {
        match (bench_now, prev) {
            (Some(b1), Some(b0)) if b1.is_finite() && b0.is_finite() && b0 > 0.0 => {
                ((b1 / b0) - 1.0, false)
            }
            _ => (0.0, true),
        }
    };

    let (b_ret_10, miss10) = bench_ret(bench_t_minus_10);
    let (b_ret_9, miss9) = bench_ret(bench_t_minus_9);
    let (b_ret_30, miss30) = bench_ret(bench_t_minus_30);
    let (b_ret_29, miss29) = bench_ret(bench_t_minus_29);
    if miss10 || miss9 || miss30 || miss29 {
        bench_approx = true;
    }

    let dev_10d = stock_t_minus_10
        .filter(|&p0| p0.is_finite() && p0 > 0.0 && stock_now.is_finite() && stock_now > 0.0)
        .map(|p0| ((stock_now / p0) - 1.0) - b_ret_10);

    let dev_30d = stock_t_minus_30
        .filter(|&p0| p0.is_finite() && p0 > 0.0 && stock_now.is_finite() && stock_now > 0.0)
        .map(|p0| ((stock_now / p0) - 1.0) - b_ret_30);

    // Tomorrow (t+1) rolls the 10-day window anchor from t-10 to t-9.
    // Threshold is stock_ret_10(t+1) - bench_ret_10(t+1) >= 1.00.
    // Assuming B_{t+1} ≈ B_t, target close P_lim = P_{t-9} * (2.00 + b_ret_9).
    let headroom_10d = stock_t_minus_9
        .filter(|&p9| p9.is_finite() && p9 > 0.0 && stock_now.is_finite() && stock_now > 0.0)
        .map(|p9| {
            let target_px = p9 * (2.0 + b_ret_9);
            (target_px / stock_now) - 1.0
        });

    let headroom_30d = stock_t_minus_29
        .filter(|&p29| p29.is_finite() && p29 > 0.0 && stock_now.is_finite() && stock_now > 0.0)
        .map(|p29| {
            let target_px = p29 * (3.0 + b_ret_29);
            (target_px / stock_now) - 1.0
        });

    let min_headroom = match (headroom_10d, headroom_30d) {
        (Some(a), Some(b)) => Some(a.min(b)),
        (Some(a), None) => Some(a),
        (None, Some(b)) => Some(b),
        (None, None) => None,
    };

    let triggered = dev_10d.is_some_and(|d| d >= 1.0) || dev_30d.is_some_and(|d| d >= 2.0);
    // Use standard board limit + slight buffer (+0.5% for rounding/index drift)
    let imminent_cap = lim_th + 0.008;
    let imminent = !triggered && min_headroom.is_some_and(|h| h <= imminent_cap);
    let watch = !triggered
        && !imminent
        && (dev_10d.is_some_and(|d| d >= 0.65)
            || dev_30d.is_some_and(|d| d >= 1.35)
            || min_headroom.is_some_and(|h| h <= (lim_th * 2.2).max(0.22)));

    let (status, status_label) = if triggered {
        ("triggered", "已触红线")
    } else if imminent {
        ("imminent", "明日涨停触线")
    } else if watch {
        ("watch", "高位预警")
    } else {
        ("safe", "安全")
    };

    StockAnomalyMonitor {
        benchmark_code: bench_code.into(),
        benchmark_approx: bench_approx,
        dev_10d: round_opt(dev_10d),
        dev_30d: round_opt(dev_30d),
        next_day_headroom_10d: round_opt(headroom_10d),
        next_day_headroom_30d: round_opt(headroom_30d),
        next_day_min_headroom: round_opt(min_headroom),
        status: status.into(),
        status_label: status_label.into(),
    }
}

/// Classify a news headline/snippet as `"risk"` (clarification/reduction/inquiry),
/// `"soft"` (research report commentary, interactive Q&A, recap, framework MOU),
/// or `"hard"` (first-hand concrete policy, order, price hike, earnings, or B-level breaking news).
pub fn classify_news_catalyst_quality(title: &str, content: &str, level: &str) -> &'static str {
    const RISK_TOKENS: &[&str] = &[
        "澄清",
        "减持",
        "问询函",
        "立案调查",
        "警示函",
        "风险提示",
        "无实质影响",
        "暂未形成收入",
        "停牌核查",
        "严重异常波动",
        "退市风险",
        "不涉及",
    ];
    for tok in RISK_TOKENS {
        if title.contains(tok) {
            return "risk";
        }
    }
    if is_recap_or_digest_title(title) {
        return "soft";
    }
    const SOFT_TITLE_TOKENS: &[&str] = &[
        "研报",
        "风口研报",
        "点评",
        "互动易",
        "互动平台",
        "在互动",
        "异动拉升",
        "震荡拉升",
        "午后拉升",
        "早间新闻精选",
        "框架协议",
        "战略合作意向",
        "概念股活跃",
        "板块异动",
    ];
    for tok in SOFT_TITLE_TOKENS {
        if title.contains(tok) {
            return "soft";
        }
    }
    if !level.eq_ignore_ascii_case("A")
        && !level.eq_ignore_ascii_case("B")
        && (content.contains("在互动平台表示")
            || content.contains("暂未形成营收")
            || content.contains("分析师看好"))
    {
        return "soft";
    }
    "hard"
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn anomaly_monitor_computes_exact_10d_30d_deviation_and_rolling_headroom() {
        // Suppose P_{t-10} = 10.0, P_{t-9} = 11.0 (jumped +10% 10 days ago!), P_t = 19.5.
        // Bench flat (100 -> 100).
        // Today's 10d dev = (19.5/10.0 - 1) - 0 = +95% (< 100%, not triggered).
        // Tomorrow's window drops P_{t-10}=10.0 and anchors on P_{t-9}=11.0:
        // Target close for +100% is 11.0 * 2.0 = 22.0 -> headroom = 22.0/19.5 - 1 = +12.82%!
        // On a 10% main board stock (lim_th=0.095), tomorrow's +10% limit up stays SAFE (watch, not imminent)!
        let m1 = compute_stock_anomaly(
            "600410.SH",
            "华胜天成",
            19.5,
            Some(11.0),
            Some(10.0),
            Some(9.0),
            Some(9.0),
            Some(3400.0),
            Some(3400.0),
            Some(3400.0),
            Some(3400.0),
            Some(3400.0),
        );
        assert_eq!(m1.status, "watch");
        assert!((m1.dev_10d.unwrap() - 0.95).abs() < 1e-4);
        assert!((m1.next_day_headroom_10d.unwrap() - (22.0 / 19.5 - 1.0)).abs() < 1e-4);

        // Now suppose P_{t-9} = 10.0 (flat!), P_t = 19.0 -> today dev_10d = +90%,
        // tomorrow target = 20.0 -> headroom = 20.0/19.0 - 1 = +5.26% <= 10.3% => IMMINENT!
        let m2 = compute_stock_anomaly(
            "600410.SH",
            "华胜天成",
            19.0,
            Some(10.0),
            Some(10.0),
            Some(10.0),
            Some(10.0),
            Some(3400.0),
            Some(3400.0),
            Some(3400.0),
            Some(3400.0),
            Some(3400.0),
        );
        assert_eq!(m2.status, "imminent");
        assert!((m2.next_day_headroom_10d.unwrap() - (20.0 / 19.0 - 1.0)).abs() < 1e-4);

        // STAR stock uses exact official 000680.SH benchmark (benchmark_approx = false)
        let m3 = compute_stock_anomaly(
            "688111.SH",
            "金山办公",
            220.0,
            Some(105.0),
            Some(100.0),
            Some(80.0),
            Some(70.0),
            Some(1050.0),
            Some(1020.0),
            Some(1000.0),
            Some(1000.0),
            Some(1000.0),
        );
        assert_eq!(m3.benchmark_code, "000680.SH");
        assert!(!m3.benchmark_approx);
        // dev_10d = 120% - 5% = 115% >= 100% => triggered!
        assert_eq!(m3.status, "triggered");
    }

    #[test]
    fn catalyst_quality_distinguishes_hard_soft_and_risk() {
        assert_eq!(
            classify_news_catalyst_quality("某公司：控股股东拟减持不超过3%股份", "", "B"),
            "risk"
        );
        assert_eq!(
            classify_news_catalyst_quality(
                "【风口研报·洞察】政治局会议定调努力稳住房地产市场",
                "",
                "C"
            ),
            "soft"
        );
        assert_eq!(
            classify_news_catalyst_quality(
                "房地产板块异动拉升 我爱我家、华发股份双双涨停",
                "",
                "C"
            ),
            "soft"
        );
        assert_eq!(
            classify_news_catalyst_quality("中共中央政治局：完善资本市场稳市机制", "", "B"),
            "hard"
        );
    }

    #[test]
    fn limit_thresholds_cover_302_689_st_20cm_30cm_and_ipo_exemption() {
        assert_eq!(approx_limit_threshold("302001.SZ", "创业板新股"), 0.195);
        assert_eq!(approx_limit_threshold("689009.SH", "九号公司-WD"), 0.195);
        assert_eq!(benchmark_for_stock("689009.SH"), ("000680.SH", false));
        assert_eq!(benchmark_for_stock("302001.SZ"), ("399006.SZ", true));
        // Registration-reform ST on ChiNext / STAR / BSE retain 20% / 30% limits!
        assert_eq!(approx_limit_threshold("300001.SZ", "ST特锐德"), 0.195);
        assert_eq!(approx_limit_threshold("688001.SH", "*ST华兴"), 0.195);
        assert_eq!(approx_limit_threshold("920001.BJ", "ST北交"), 0.295);
        // Main board ST remains 5%
        assert_eq!(approx_limit_threshold("600001.SH", "*ST样例"), 0.047);
        assert_eq!(
            limit_price_band(10.0, "600001.SH", "华胜"),
            Some((11.0, 9.0))
        );
        assert_eq!(
            limit_price_band(10.0, "300001.SZ", "创例"),
            Some((12.0, 8.0))
        );
        // First 5 trading days of registration IPO are exempt; day 6 is not.
        let ld = chrono::NaiveDate::from_ymd_opt(2026, 12, 1).unwrap();
        let d1 = chrono::NaiveDate::from_ymd_opt(2026, 12, 1).unwrap();
        let d6 = chrono::NaiveDate::from_ymd_opt(2026, 12, 8).unwrap();
        assert!(is_registration_ipo_no_limit(
            "603999.SH",
            Some(ld),
            d1,
            Some(5)
        ));
        assert!(!is_registration_ipo_no_limit(
            "603999.SH",
            Some(ld),
            d6,
            Some(6)
        ));
    }

    #[test]
    fn historical_chinext_reform_date_and_unopened_approval_ipo_rules() {
        use crate::domain::market_catalog::CompactDailyBar;
        use chrono::NaiveDate;
        use std::collections::HashMap;

        let pre_reform = NaiveDate::from_ymd_opt(2020, 8, 21).unwrap();
        let on_reform = NaiveDate::from_ymd_opt(2020, 8, 24).unwrap();
        assert_eq!(
            approx_limit_threshold_on("300001.SZ", "特锐德", pre_reform),
            0.095
        );
        assert_eq!(
            approx_limit_threshold_on("300001.SZ", "*ST特锐", pre_reform),
            0.047
        );
        assert_eq!(
            approx_limit_threshold_on("300001.SZ", "特锐德", on_reform),
            0.195
        );
        assert_eq!(
            approx_limit_threshold_on("300001.SZ", "*ST特锐", on_reform),
            0.195
        );
        // STAR was 20% even before ChiNext reform.
        assert_eq!(
            approx_limit_threshold_on("688001.SH", "华兴源创", pre_reform),
            0.195
        );
        // Pre-reform ChiNext IPO is NOT a 5-day no-limit registration IPO.
        assert!(!is_registration_ipo_no_limit(
            "300860.SZ",
            Some(pre_reform),
            pre_reform,
            Some(1)
        ));
        assert!(is_registration_ipo_no_limit(
            "300861.SZ",
            Some(on_reform),
            on_reform,
            Some(1)
        ));

        // Approval-system Main Board IPO: day 1 (+44%), days 2-3 unopened one-word 10%,
        // day 4 opens board (low < high) and re-seals -> secondary-market tradable from day 4!
        let days = vec![
            NaiveDate::from_ymd_opt(2023, 3, 2).unwrap(),
            NaiveDate::from_ymd_opt(2023, 3, 3).unwrap(), // list_date
            NaiveDate::from_ymd_opt(2023, 3, 6).unwrap(), // day 2 one-word
            NaiveDate::from_ymd_opt(2023, 3, 7).unwrap(), // day 3 one-word
            NaiveDate::from_ymd_opt(2023, 3, 8).unwrap(), // day 4 opens & re-seals
            NaiveDate::from_ymd_opt(2023, 3, 9).unwrap(), // day 5 re-seals one-word
        ];
        let mk = |o: f64, h: f64, l: f64, c: f64| CompactDailyBar {
            open: o,
            high: h,
            low: l,
            close: c,
            adj_factor: 1.0,
            volume: 100_000,
            amount: 10_000_000.0,
            turnover: Some(1.0),
            float_cap_cny: Some(1e9),
        };
        let mut bars = HashMap::new();
        bars.insert(days[1], mk(12.0, 14.4, 12.0, 14.4));
        bars.insert(days[2], mk(15.84, 15.84, 15.84, 15.84));
        bars.insert(days[3], mk(17.42, 17.42, 17.42, 17.42));
        bars.insert(days[4], mk(18.50, 19.16, 18.10, 19.16));
        bars.insert(days[5], mk(21.08, 21.08, 21.08, 21.08));

        let ld = Some(days[1]);
        assert!(is_unopened_approval_ipo(
            "001337.SZ",
            "四川黄金",
            ld,
            &days,
            1,
            &bars
        ));
        assert!(is_unopened_approval_ipo(
            "001337.SZ",
            "四川黄金",
            ld,
            &days,
            2,
            &bars
        ));
        assert!(is_unopened_approval_ipo(
            "001337.SZ",
            "四川黄金",
            ld,
            &days,
            3,
            &bars
        ));
        assert!(!is_unopened_approval_ipo(
            "001337.SZ",
            "四川黄金",
            ld,
            &days,
            4,
            &bars
        ));
        assert!(!is_unopened_approval_ipo(
            "001337.SZ",
            "四川黄金",
            ld,
            &days,
            5,
            &bars
        ));
    }
}
