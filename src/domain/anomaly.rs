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

/// Approximate daily limit-up threshold by A-share board & ST status.
pub fn approx_limit_threshold(code: &str, name: &str) -> f64 {
    if name.contains("ST") {
        0.047
    } else if code.ends_with(".BJ") {
        0.295
    } else if code.starts_with("300") || code.starts_with("301") || code.starts_with("688") {
        0.195
    } else {
        0.095
    }
}

/// Select the closest available benchmark index in `index_daily` for a given A-share security.
/// Returns `(benchmark_code, is_approximate)`.
/// - STAR (`688xxx.SH`): `000680.SH` (科创综指, official SSE STAR composite -> exact!)
/// - SH Main (`60xxxx.SH`): `000001.SH` (上证指数, proxy for 上证A指)
/// - ChiNext (`300/301xxx.SZ`): `399006.SZ` (创业板指, proxy for 创业板综)
/// - SZ Main / BSE: `000985.CSI` (中证全指, proxy for 深证A指 / 北证50)
pub fn benchmark_for_stock(code: &str) -> (&'static str, bool) {
    if code.starts_with("688") && code.ends_with(".SH") {
        ("000680.SH", false)
    } else if code.ends_with(".SH") {
        ("000001.SH", true)
    } else if code.starts_with("300") || code.starts_with("301") {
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
}
