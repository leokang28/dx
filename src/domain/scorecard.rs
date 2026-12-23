//! P1-5 Rolling Out-of-Sample Signal Post-Hoc Verification Scorecard ("昨日信号 → 次日/3日兑现").
//!
//! Strictly point-in-time (zero lookahead):
//! - Signals come strictly from sealed historical `DailyLinkageBrief` snapshots at day `T` (21:00).
//! - Realized outcomes come strictly from trading days `T+1 ..= T+3` (`outcome_date > T`).
//! - Preserves ALL failed samples, explicitly reports `sample_count`, downside tail risk
//!   (`big_drawdown_rate_1d`), and `small_sample_warning` when `n < 10`.
use super::{
    anomaly::approx_limit_threshold_on,
    daily_brief::{BoardLinkageSnapshot, DailyLinkageBrief},
    news_scoring::AuthorityTier,
};
use chrono::NaiveDate;
use serde::{Deserialize, Serialize};
use std::collections::{HashMap, HashSet};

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

fn finite_median(vals: &[f64]) -> Option<f64> {
    let mut v: Vec<f64> = vals.iter().copied().filter(|x| x.is_finite()).collect();
    if v.is_empty() {
        return None;
    }
    v.sort_by(|a, b| a.total_cmp(b));
    let m = v.len();
    Some(if m % 2 == 1 {
        v[m / 2]
    } else {
        0.5 * (v[m / 2 - 1] + v[m / 2])
    })
}

fn finite_mean(vals: &[f64]) -> Option<f64> {
    let mut sum = 0.0;
    let mut n = 0usize;
    for &x in vals {
        if x.is_finite() {
            sum += x;
            n += 1;
        }
    }
    if n == 0 { None } else { Some(sum / (n as f64)) }
}

fn is_false(v: &bool) -> bool {
    !*v
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct ScorecardBoardRef {
    pub board_code: String,
    pub board_name: String,
    pub rank: usize,
    pub board_amount_billion_cny: f64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub trap_verdict: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub trap_label: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub top_authority_tier: Option<AuthorityTier>,
    #[serde(default, skip_serializing_if = "is_false")]
    pub front_run_risk: bool,
    /// Deduped `(security_id, security_name)` pairs (`top_stocks[..12]` + `weak_stocks[..4]`).
    pub members: Vec<(String, String)>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct ScorecardCarrierRef {
    pub security_id: String,
    pub security_name: String,
    pub board_name: String,
    pub board_rank: usize,
    #[serde(default, skip_serializing_if = "is_false")]
    pub board_has_one_word: bool,
    #[serde(default, skip_serializing_if = "is_false")]
    pub is_one_word: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub streak_days: Option<usize>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub first_seal_time: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub last_seal_time: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub open_board_count: Option<u16>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub turnover_health: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub primary_theme_code: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub seal_quality: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub carrier_note: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub role_tag: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub anomaly_status: Option<String>,
    pub amount_billion_cny: f64,
}

/// Compact (~4-6 KB/day) inline summary stored inside `daily_brief.sentiment_summary["scorecard"]`
/// so 2-year (500-day) scorecard queries never decompress ~1 GB of `brief_json` TOAST blobs.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct ScorecardDaySummary {
    pub market_session_date: NaiveDate,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub equal_weight_mean_ret: Option<f64>,
    #[serde(default)]
    pub has_minute_data: bool,
    pub top10_board_codes: Vec<String>,
    pub mainline_top5: Vec<ScorecardBoardRef>,
    pub evening_top5: Vec<ScorecardBoardRef>,
    pub carriers: Vec<ScorecardCarrierRef>,
}

#[derive(Clone, Copy, Debug)]
pub struct ScorecardBar {
    pub open: f64,
    pub high: f64,
    pub close: f64,
    pub adj_factor: f64,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum GuardianVerdict {
    Healthy,
    Watch,
    Retired,
    Insufficient,
}

impl GuardianVerdict {
    pub fn label_cn(self) -> &'static str {
        match self {
            Self::Healthy => "生态有效",
            Self::Watch => "观察退化",
            Self::Retired => "暂缓失效",
            Self::Insufficient => "样本不足",
        }
    }
}

/// Out-of-Sample Style Degradation Guardian comparing recent 40 sessions against prior baseline
/// (RFC-0012 §2.2). Strictly caps verdict at `Watch` whenever `incomplete_data == true`.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct BucketGuardianStatus {
    pub verdict: GuardianVerdict,
    pub label: String,
    pub recent_window_sessions: usize,
    pub recent_sample_count: usize,
    pub baseline_sample_count: usize,
    pub recent_win_rate_1d: Option<f64>,
    pub baseline_win_rate_1d: Option<f64>,
    pub recent_close_ret_1d_median: Option<f64>,
    pub baseline_close_ret_1d_median: Option<f64>,
    pub recent_big_drawdown_rate_1d: Option<f64>,
    pub incomplete_data: bool,
    pub reason: String,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum ScorecardRegimeFilter {
    #[default]
    All,
    Attack,
    Thermometer,
    Defense,
}

impl ScorecardRegimeFilter {
    pub fn parse(raw: Option<&str>) -> Self {
        match raw
            .map(str::trim)
            .unwrap_or("")
            .to_ascii_lowercase()
            .as_str()
        {
            "attack" | "进攻" => Self::Attack,
            "thermometer" | "probe" | "温度计" => Self::Thermometer,
            "defense" | "防守" => Self::Defense,
            _ => Self::All,
        }
    }

    pub fn as_str(self) -> &'static str {
        match self {
            Self::All => "all",
            Self::Attack => "attack",
            Self::Thermometer => "thermometer",
            Self::Defense => "defense",
        }
    }
}

#[derive(Clone, Debug, Default)]
pub struct GuardianSliceStats {
    pub sample_count: usize,
    pub win_rate_1d: Option<f64>,
    pub close_ret_1d_median: Option<f64>,
    pub big_drawdown_rate_1d: Option<f64>,
    pub sessions_in_slice: usize,
}

/// Pure RFC-0012 §2.2 Style Guardian verdict evaluator.
pub fn evaluate_bucket_guardian(
    recent: &GuardianSliceStats,
    baseline: &GuardianSliceStats,
    incomplete_data: bool,
) -> BucketGuardianStatus {
    let build = |verdict: GuardianVerdict, reason: String| BucketGuardianStatus {
        verdict,
        label: verdict.label_cn().to_string(),
        recent_window_sessions: recent.sessions_in_slice,
        recent_sample_count: recent.sample_count,
        baseline_sample_count: baseline.sample_count,
        recent_win_rate_1d: round_opt(recent.win_rate_1d),
        baseline_win_rate_1d: round_opt(baseline.win_rate_1d),
        recent_close_ret_1d_median: round_opt(recent.close_ret_1d_median),
        baseline_close_ret_1d_median: round_opt(baseline.close_ret_1d_median),
        recent_big_drawdown_rate_1d: round_opt(recent.big_drawdown_rate_1d),
        incomplete_data,
        reason,
    };

    if recent.sample_count < 5 || baseline.sample_count < 10 {
        return build(
            GuardianVerdict::Insufficient,
            format!(
                "近窗样本 {}/5 或基线样本 {}/10 不足，保持诚实缺失",
                recent.sample_count, baseline.sample_count
            ),
        );
    }

    let win_drop_rel = match (baseline.win_rate_1d, recent.win_rate_1d) {
        (Some(w0), Some(w1)) if w0 > 0.05 => (w0 - w1) / w0,
        _ => 0.0,
    };
    let r1 = recent.close_ret_1d_median.unwrap_or(0.0);
    let r0 = baseline.close_ret_1d_median.unwrap_or(0.0);
    let d1 = recent.big_drawdown_rate_1d.unwrap_or(0.0);
    let d0 = baseline.big_drawdown_rate_1d.unwrap_or(0.0);

    let density_drought = if recent.sessions_in_slice > 0 && baseline.sessions_in_slice > 0 {
        let recent_density = recent.sample_count as f64 / recent.sessions_in_slice as f64;
        let base_density = baseline.sample_count as f64 / baseline.sessions_in_slice as f64;
        base_density > 0.0 && recent_density < 0.15 * base_density
    } else {
        false
    };

    let severe_win_drop = win_drop_rel > 0.35 && r1 < 0.0;
    let severe_drawdown = d1 >= 0.45 && (d1 - d0) >= 0.15;
    let mild_degrade = win_drop_rel > 0.15 || (r0 - r1) >= 0.015;

    if severe_win_drop || severe_drawdown || density_drought {
        let mut triggers = Vec::new();
        if severe_win_drop {
            triggers.push(format!(
                "近窗胜率相对回落 {:.0}% 且中位收益转负 ({:+.1}%)",
                win_drop_rel * 100.0,
                r1 * 100.0
            ));
        }
        if severe_drawdown {
            triggers.push(format!(
                "近窗大亏率升至 {:.0}%（较基线 +{:.0}pp）",
                d1 * 100.0,
                (d1 - d0) * 100.0
            ));
        }
        if density_drought {
            triggers.push("近窗有效样本密度枯竭至基线 15% 以下".into());
        }
        // RFC-0012 §2.2 Incomplete-Data Ceiling Invariant: NEVER emit Retired when incomplete_data=true!
        if incomplete_data {
            return build(
                GuardianVerdict::Watch,
                format!(
                    "{}（因近窗行情/分钟线不完整，守卫封顶为观察退化）",
                    triggers.join("；")
                ),
            );
        }
        return build(GuardianVerdict::Retired, triggers.join("；"));
    }

    if mild_degrade || incomplete_data {
        let reason = if mild_degrade {
            format!(
                "近窗表现较历史基线走弱（胜率变化 {:+.0}%，中位收益 {:+.1}% vs 基线 {:+.1}%）",
                -win_drop_rel * 100.0,
                r1 * 100.0,
                r0 * 100.0
            )
        } else {
            "近窗存在缺失分钟线或未补齐行情标记，保持观察".into()
        };
        return build(GuardianVerdict::Watch, reason);
    }

    build(
        GuardianVerdict::Healthy,
        format!(
            "近 {} 日样本外表现稳定（胜率 {}，中位收益 {:+.1}%，大亏率 {}）",
            recent.sessions_in_slice,
            recent
                .win_rate_1d
                .map(|w| format!("{:.0}%", w * 100.0))
                .unwrap_or_else(|| "—".into()),
            r1 * 100.0,
            recent
                .big_drawdown_rate_1d
                .map(|d| format!("{:.0}%", d * 100.0))
                .unwrap_or_else(|| "—".into())
        ),
    )
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct ScorecardBucket {
    pub key: String,
    pub label: String,
    pub group_hint: String,
    pub sample_count: usize,
    pub sample_count_3d: usize,
    pub open_premium_1d_median: Option<f64>,
    pub close_ret_1d_median: Option<f64>,
    pub excess_ret_1d_median: Option<f64>,
    pub win_rate_1d: Option<f64>,
    pub upgrade_or_retain_rate_1d: Option<f64>,
    pub close_ret_3d_median: Option<f64>,
    pub max_gain_3d_median: Option<f64>,
    pub big_drawdown_rate_1d: Option<f64>,
    pub small_sample_warning: bool,
    pub win_count: usize,
    pub flat_count: usize,
    pub fail_count: usize,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub guardian: Option<BucketGuardianStatus>,
    /// Actual historical samples belonging to this exact rule bucket (newest first, capped at 60).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub cases: Vec<RecentSignalCase>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct RecentSignalCase {
    pub signal_date: NaiveDate,
    pub outcome_1d_date: NaiveDate,
    /// `"mainline_board"` | `"evening_board"` | `"startup_carrier"`
    pub kind: String,
    pub name: String,
    pub code: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub board_name: Option<String>,
    pub signal_tag: String,
    pub open_premium_1d: Option<f64>,
    pub close_ret_1d: Option<f64>,
    pub excess_ret_1d: Option<f64>,
    pub close_ret_3d: Option<f64>,
    pub max_gain_3d: Option<f64>,
    pub retained_or_upgraded_1d: bool,
    /// `"兑现"` | `"平庸"` | `"证伪"`
    pub verdict: String,
}

fn default_regime_all() -> String {
    "all".into()
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct SignalScorecardResponse {
    pub window_days: usize,
    #[serde(default = "default_regime_all")]
    pub regime_filter: String,
    pub evaluated_sessions: usize,
    #[serde(default)]
    pub minute_sessions: usize,
    pub date_from: Option<NaiveDate>,
    pub date_to: Option<NaiveDate>,
    pub price_outcomes_available: bool,
    pub total_board_signals: usize,
    pub total_carrier_signals: usize,
    pub mainline_buckets: Vec<ScorecardBucket>,
    pub evening_buckets: Vec<ScorecardBucket>,
    pub carrier_buckets: Vec<ScorecardBucket>,
    pub recent_cases: Vec<RecentSignalCase>,
    pub disclosure: String,
}

#[derive(Default)]
struct SliceAcc {
    n_total: usize,
    close_1d: Vec<f64>,
    wins_1d: usize,
    win_obs_1d: usize,
    drawdowns_1d: usize,
    drawdown_obs_1d: usize,
}

impl SliceAcc {
    fn push(&mut self, close_1d: Option<f64>, win_flag: Option<bool>) {
        self.n_total += 1;
        if let Some(v) = close_1d.filter(|x| x.is_finite()) {
            self.close_1d.push(v);
            self.drawdown_obs_1d += 1;
            if v <= -0.05 {
                self.drawdowns_1d += 1;
            }
        }
        if let Some(w) = win_flag {
            self.win_obs_1d += 1;
            if w {
                self.wins_1d += 1;
            }
        }
    }

    fn to_stats(&self, sessions_in_slice: usize) -> GuardianSliceStats {
        GuardianSliceStats {
            sample_count: self.n_total,
            win_rate_1d: (self.win_obs_1d > 0)
                .then(|| (self.wins_1d as f64) / (self.win_obs_1d as f64)),
            close_ret_1d_median: finite_median(&self.close_1d),
            big_drawdown_rate_1d: (self.drawdown_obs_1d > 0)
                .then(|| (self.drawdowns_1d as f64) / (self.drawdown_obs_1d as f64)),
            sessions_in_slice,
        }
    }
}

#[derive(Default)]
struct BucketAcc {
    n_total: usize,
    open_1d: Vec<f64>,
    close_1d: Vec<f64>,
    excess_1d: Vec<f64>,
    wins_1d: usize,
    win_obs_1d: usize,
    upgrades_1d: usize,
    upgrade_obs_1d: usize,
    drawdowns_1d: usize,
    drawdown_obs_1d: usize,
    close_3d: Vec<f64>,
    max_gain_3d: Vec<f64>,
    verdict_win: usize,
    verdict_flat: usize,
    verdict_fail: usize,
    cases: Vec<RecentSignalCase>,
    recent_cutoff: Option<NaiveDate>,
    recent_slice: SliceAcc,
    baseline_slice: SliceAcc,
}

#[derive(Clone, Copy)]
struct GuardianFinishCtx {
    recent_sessions: usize,
    baseline_sessions: usize,
    incomplete_data: bool,
}

#[derive(Clone, Copy)]
struct EvalWindow {
    d_t: NaiveDate,
    d_1: NaiveDate,
    d_2: Option<NaiveDate>,
    d_3: Option<NaiveDate>,
    mkt_1d: Option<f64>,
}

impl BucketAcc {
    fn with_cutoff(recent_cutoff: Option<NaiveDate>) -> Self {
        Self {
            recent_cutoff,
            ..Self::default()
        }
    }

    fn push(
        &mut self,
        out: &RealizedOutcome,
        win_flag: Option<bool>,
        upgrade_or_retain: Option<bool>,
        case: RecentSignalCase,
    ) {
        self.n_total += 1;
        if let Some(cut) = self.recent_cutoff {
            if case.signal_date >= cut {
                self.recent_slice.push(out.close_1d, win_flag);
            } else {
                self.baseline_slice.push(out.close_1d, win_flag);
            }
        }
        if let Some(v) = out.open_1d.filter(|x| x.is_finite()) {
            self.open_1d.push(v);
        }
        if let Some(v) = out.close_1d.filter(|x| x.is_finite()) {
            self.close_1d.push(v);
            self.drawdown_obs_1d += 1;
            if v <= -0.05 {
                self.drawdowns_1d += 1;
            }
        }
        if let Some(v) = out.excess_1d.filter(|x| x.is_finite()) {
            self.excess_1d.push(v);
        }
        if let Some(w) = win_flag {
            self.win_obs_1d += 1;
            if w {
                self.wins_1d += 1;
            }
        }
        if let Some(u) = upgrade_or_retain {
            self.upgrade_obs_1d += 1;
            if u {
                self.upgrades_1d += 1;
            }
        }
        if let Some(v) = out.close_3d.filter(|x| x.is_finite()) {
            self.close_3d.push(v);
        }
        if let Some(v) = out.max_gain_3d.filter(|x| x.is_finite()) {
            self.max_gain_3d.push(v);
        }
        match case.verdict.as_str() {
            "兑现" => self.verdict_win += 1,
            "证伪" => self.verdict_fail += 1,
            _ => self.verdict_flat += 1,
        }
        self.cases.push(case);
    }

    fn finish(
        mut self,
        key: &str,
        label: &str,
        group_hint: &str,
        g_ctx: GuardianFinishCtx,
    ) -> ScorecardBucket {
        self.cases.reverse();
        self.cases.truncate(60);
        let guardian = Some(evaluate_bucket_guardian(
            &self.recent_slice.to_stats(g_ctx.recent_sessions),
            &self.baseline_slice.to_stats(g_ctx.baseline_sessions),
            g_ctx.incomplete_data,
        ));
        ScorecardBucket {
            key: key.to_string(),
            label: label.to_string(),
            group_hint: group_hint.to_string(),
            sample_count: self.n_total,
            sample_count_3d: self.close_3d.len(),
            open_premium_1d_median: round_opt(finite_median(&self.open_1d)),
            close_ret_1d_median: round_opt(finite_median(&self.close_1d)),
            excess_ret_1d_median: round_opt(finite_median(&self.excess_1d)),
            win_rate_1d: (self.win_obs_1d > 0)
                .then(|| round6((self.wins_1d as f64) / (self.win_obs_1d as f64))),
            upgrade_or_retain_rate_1d: (self.upgrade_obs_1d > 0)
                .then(|| round6((self.upgrades_1d as f64) / (self.upgrade_obs_1d as f64))),
            close_ret_3d_median: round_opt(finite_median(&self.close_3d)),
            max_gain_3d_median: round_opt(finite_median(&self.max_gain_3d)),
            big_drawdown_rate_1d: (self.drawdown_obs_1d > 0)
                .then(|| round6((self.drawdowns_1d as f64) / (self.drawdown_obs_1d as f64))),
            small_sample_warning: self.n_total < 10,
            win_count: self.verdict_win,
            flat_count: self.verdict_flat,
            fail_count: self.verdict_fail,
            guardian,
            cases: self.cases,
        }
    }
}

struct RealizedOutcome {
    open_1d: Option<f64>,
    close_1d: Option<f64>,
    excess_1d: Option<f64>,
    upgraded_1d: Option<bool>,
    close_3d: Option<f64>,
    max_gain_3d: Option<f64>,
}

fn eval_stock_outcome(
    sec_id: &str,
    sec_name: &str,
    win: EvalWindow,
    bars_by_sec: &HashMap<String, HashMap<NaiveDate, ScorecardBar>>,
) -> Option<RealizedOutcome> {
    let mp = bars_by_sec.get(sec_id)?;
    let bt = mp.get(&win.d_t)?;
    let b1 = mp.get(&win.d_1)?;
    let adj_ct = bt.close * bt.adj_factor;
    let adj_o1 = b1.open * b1.adj_factor;
    let adj_h1 = b1.high * b1.adj_factor;
    let adj_c1 = b1.close * b1.adj_factor;
    if !adj_ct.is_finite() || adj_ct <= 0.0 || !adj_c1.is_finite() || adj_c1 <= 0.0 {
        return None;
    }
    let open_1d = if adj_o1.is_finite() && adj_o1 > 0.0 {
        Some((adj_o1 / adj_ct) - 1.0)
    } else {
        None
    };
    let close_1d = (adj_c1 / adj_ct) - 1.0;
    let excess_1d = win.mkt_1d.map(|m| close_1d - m);
    let lim_th = approx_limit_threshold_on(sec_id, sec_name, win.d_1);
    let upgraded_1d = Some(close_1d >= lim_th);

    let (close_3d, max_gain_3d) = if let Some(date3) = win.d_3
        && let Some(b3) = mp.get(&date3)
    {
        let adj_c3 = b3.close * b3.adj_factor;
        let adj_h3 = b3.high * b3.adj_factor;
        let adj_h2 = win
            .d_2
            .and_then(|d| mp.get(&d))
            .map(|b| b.high * b.adj_factor)
            .filter(|v| v.is_finite() && *v > 0.0)
            .unwrap_or(0.0);
        let max_h = adj_h1.max(adj_h2).max(adj_h3);
        let c3 = if adj_c3.is_finite() && adj_c3 > 0.0 {
            Some((adj_c3 / adj_ct) - 1.0)
        } else {
            None
        };
        let mg3 = if max_h.is_finite() && max_h > 0.0 {
            Some((max_h / adj_ct) - 1.0)
        } else {
            None
        };
        (c3, mg3)
    } else {
        (None, None)
    };

    Some(RealizedOutcome {
        open_1d,
        close_1d: Some(close_1d),
        excess_1d,
        upgraded_1d,
        close_3d,
        max_gain_3d,
    })
}

fn extract_board_ref(board: &BoardLinkageSnapshot) -> ScorecardBoardRef {
    let mut seen = HashSet::new();
    let mut members = Vec::new();
    for st in board
        .top_stocks
        .iter()
        .take(12)
        .chain(board.weak_stocks.iter().take(4))
    {
        if seen.insert(st.security_id.as_str()) {
            members.push((st.security_id.clone(), st.security_name.clone()));
        }
    }
    ScorecardBoardRef {
        board_code: board.board_code.clone(),
        board_name: board.board_name.clone(),
        rank: board.rank,
        board_amount_billion_cny: round6(board.board_amount_billion_cny),
        trap_verdict: board.trap.as_ref().map(|t| t.verdict.clone()),
        trap_label: board.trap.as_ref().map(|t| t.label.clone()),
        top_authority_tier: board.top_authority_tier,
        front_run_risk: board.front_run_risk,
        members,
    }
}

/// Extract a compact, lossless `ScorecardDaySummary` from a sealed `DailyLinkageBrief`.
pub fn extract_scorecard_day_summary(brief: &DailyLinkageBrief) -> ScorecardDaySummary {
    let top10_board_codes: Vec<String> = brief
        .top_hot_concepts
        .iter()
        .take(10)
        .map(|c| c.board_code.clone())
        .collect();
    let mainline_top5: Vec<ScorecardBoardRef> = brief
        .top_hot_concepts
        .iter()
        .take(5)
        .map(extract_board_ref)
        .collect();
    let evening_top5: Vec<ScorecardBoardRef> = brief
        .evening_buzz_concepts
        .iter()
        .take(5)
        .map(extract_board_ref)
        .collect();
    let has_minute_data = brief.top_hot_concepts.iter().take(10).any(|b| {
        b.top_stocks
            .iter()
            .any(|s| s.first_seal_time.is_some() || s.seal_quality.is_some())
    });

    let mut carriers_by_sec: HashMap<String, (bool, ScorecardCarrierRef)> = HashMap::new();
    let mut carrier_order: Vec<String> = Vec::new();
    for board in brief.top_hot_concepts.iter().take(10) {
        let board_has_one_word = board
            .trap
            .as_ref()
            .is_some_and(|t| t.one_word_limit_up_count > 0)
            || board.top_stocks.iter().any(|s| s.is_one_word);
        for st in &board.top_stocks {
            if !st.is_limit_up_approx {
                continue;
            }
            let is_primary_match =
                st.primary_theme_code.as_deref() == Some(board.board_code.as_str());
            let candidate = ScorecardCarrierRef {
                security_id: st.security_id.clone(),
                security_name: st.security_name.clone(),
                board_name: board.board_name.clone(),
                board_rank: board.rank,
                board_has_one_word,
                is_one_word: st.is_one_word,
                streak_days: st.streak_days,
                first_seal_time: st.first_seal_time.clone(),
                last_seal_time: st.last_seal_time.clone(),
                open_board_count: st.open_board_count,
                turnover_health: st.turnover_health.clone(),
                primary_theme_code: st.primary_theme_code.clone(),
                seal_quality: st.seal_quality.clone(),
                carrier_note: st.carrier_note.clone(),
                role_tag: st.role_tag.clone(),
                anomaly_status: st.anomaly_status.clone(),
                amount_billion_cny: round6(st.amount_billion_cny),
            };
            match carriers_by_sec.get(&st.security_id) {
                None => {
                    carrier_order.push(st.security_id.clone());
                    carriers_by_sec.insert(st.security_id.clone(), (is_primary_match, candidate));
                }
                Some((prev_primary, _)) if is_primary_match && !*prev_primary => {
                    carriers_by_sec.insert(st.security_id.clone(), (true, candidate));
                }
                _ => {}
            }
        }
    }
    let carriers: Vec<ScorecardCarrierRef> = carrier_order
        .into_iter()
        .filter_map(|id| carriers_by_sec.remove(&id).map(|(_, c)| c))
        .collect();

    ScorecardDaySummary {
        market_session_date: brief.market_session_date,
        equal_weight_mean_ret: brief.market_pulse.equal_weight_mean_ret,
        has_minute_data,
        top10_board_codes,
        mainline_top5,
        evening_top5,
        carriers,
    }
}

fn eval_board_ref_outcome(
    board: &ScorecardBoardRef,
    win: EvalWindow,
    bars_by_sec: &HashMap<String, HashMap<NaiveDate, ScorecardBar>>,
) -> RealizedOutcome {
    let mut o1s = Vec::new();
    let mut c1s = Vec::new();
    let mut e1s = Vec::new();
    let mut c3s = Vec::new();
    let mut m3s = Vec::new();
    let mut seen = HashSet::new();

    for (sec_id, sec_name) in &board.members {
        if !seen.insert(sec_id.as_str()) {
            continue;
        }
        if let Some(res) = eval_stock_outcome(sec_id, sec_name, win, bars_by_sec) {
            if let Some(v) = res.open_1d {
                o1s.push(v);
            }
            if let Some(v) = res.close_1d {
                c1s.push(v);
            }
            if let Some(v) = res.excess_1d {
                e1s.push(v);
            }
            if let Some(v) = res.close_3d {
                c3s.push(v);
            }
            if let Some(v) = res.max_gain_3d {
                m3s.push(v);
            }
        }
    }

    RealizedOutcome {
        open_1d: finite_mean(&o1s),
        close_1d: finite_mean(&c1s),
        excess_1d: finite_mean(&e1s),
        upgraded_1d: None,
        close_3d: finite_mean(&c3s),
        max_gain_3d: finite_mean(&m3s),
    }
}

/// Collect exact deduplicated `(date, code)` bar keys needed across chronological day summaries,
/// sorted in `stock_daily_pkey (time, code)` order for fast batched PK lookups.
pub fn collect_scorecard_bar_keys(days_asc: &[ScorecardDaySummary]) -> Vec<(NaiveDate, String)> {
    if days_asc.len() < 2 {
        return Vec::new();
    }
    let mut keys: HashSet<(NaiveDate, String)> = HashSet::new();
    let eval_count = days_asc.len() - 1;
    for i in 0..eval_count {
        let cur = &days_asc[i];
        let target_dates = [
            Some(cur.market_session_date),
            Some(days_asc[i + 1].market_session_date),
            days_asc.get(i + 2).map(|d| d.market_session_date),
            days_asc.get(i + 3).map(|d| d.market_session_date),
        ];
        let mut day_codes: HashSet<&str> = HashSet::new();
        for board in cur.mainline_top5.iter().chain(cur.evening_top5.iter()) {
            for (code, _) in &board.members {
                day_codes.insert(code.as_str());
            }
        }
        for c in &cur.carriers {
            day_codes.insert(c.security_id.as_str());
        }
        for code in day_codes {
            for d in target_dates.into_iter().flatten() {
                keys.insert((d, code.to_string()));
            }
        }
    }
    let mut out: Vec<(NaiveDate, String)> = keys.into_iter().collect();
    out.sort();
    out
}

/// Collect all stock codes needed from sealed briefs to fetch bounded `stock_daily` bars in 1 query.
pub fn collect_scorecard_security_ids(briefs: &[DailyLinkageBrief]) -> Vec<String> {
    let mut codes = HashSet::new();
    for b in briefs {
        for board in b
            .top_hot_concepts
            .iter()
            .take(10)
            .chain(b.evening_buzz_concepts.iter().take(8))
        {
            for st in board
                .top_stocks
                .iter()
                .take(12)
                .chain(board.weak_stocks.iter().take(4))
            {
                codes.insert(st.security_id.clone());
            }
        }
    }
    let mut out: Vec<String> = codes.into_iter().collect();
    out.sort();
    out
}

/// Compute strictly-PIT out-of-sample post-hoc scorecard across chronological trading-day briefs.
pub fn compute_signal_scorecard(
    briefs_asc: &[DailyLinkageBrief],
    bars_by_sec: &HashMap<String, HashMap<NaiveDate, ScorecardBar>>,
    window_days: usize,
) -> SignalScorecardResponse {
    let days_asc: Vec<ScorecardDaySummary> = briefs_asc
        .iter()
        .map(extract_scorecard_day_summary)
        .collect();
    compute_signal_scorecard_from_days(&days_asc, bars_by_sec, window_days)
}

/// Compute strictly-PIT out-of-sample post-hoc scorecard from compact `ScorecardDaySummary` rows.
pub fn compute_signal_scorecard_from_days(
    days_asc: &[ScorecardDaySummary],
    bars_by_sec: &HashMap<String, HashMap<NaiveDate, ScorecardBar>>,
    window_days: usize,
) -> SignalScorecardResponse {
    compute_signal_scorecard_from_days_with_regime(
        days_asc,
        bars_by_sec,
        window_days,
        ScorecardRegimeFilter::All,
        None,
    )
}

/// Regime-sliced PIT scorecard computation with embedded OOS Style Guardian status per bucket.
pub fn compute_signal_scorecard_from_days_with_regime(
    days_asc: &[ScorecardDaySummary],
    bars_by_sec: &HashMap<String, HashMap<NaiveDate, ScorecardBar>>,
    window_days: usize,
    regime: ScorecardRegimeFilter,
    day_regimes: Option<&HashMap<NaiveDate, String>>,
) -> SignalScorecardResponse {
    let price_outcomes_available = !bars_by_sec.is_empty();
    let base_disclosure = "严格时点样本外回放（T日21:00封存信号 → T+1/T+3实际行情兑现）：全量保留失败与回撤样本，样本量<10项已标注小样本警示；仅作策略迭代与纪律检验，不构成投资建议。";
    if days_asc.len() < 2 {
        return SignalScorecardResponse {
            window_days,
            regime_filter: regime.as_str().to_string(),
            evaluated_sessions: 0,
            minute_sessions: days_asc.iter().filter(|d| d.has_minute_data).count(),
            date_from: days_asc.first().map(|b| b.market_session_date),
            date_to: days_asc.last().map(|b| b.market_session_date),
            price_outcomes_available,
            total_board_signals: 0,
            total_carrier_signals: 0,
            mainline_buckets: Vec::new(),
            evening_buckets: Vec::new(),
            carrier_buckets: Vec::new(),
            recent_cases: Vec::new(),
            disclosure: base_disclosure.to_string(),
        };
    }

    let eval_count = days_asc.len() - 1;
    let guardian_recent_start = eval_count.saturating_sub(40);
    let recent_cutoff = Some(days_asc[guardian_recent_start].market_session_date);

    // Group 1: Mainline Direction (Top-5 hot concepts)
    let mut m_clean_startup = BucketAcc::with_cutoff(recent_cutoff);
    let mut m_all = BucketAcc::with_cutoff(recent_cutoff);
    let mut m_startup = BucketAcc::with_cutoff(recent_cutoff);
    let mut m_late = BucketAcc::with_cutoff(recent_cutoff);
    let mut m_clean = BucketAcc::with_cutoff(recent_cutoff);
    let mut m_hdiv = BucketAcc::with_cutoff(recent_cutoff);
    let mut m_trap = BucketAcc::with_cutoff(recent_cutoff);
    let mut m_big = BucketAcc::with_cutoff(recent_cutoff);
    let mut m_small = BucketAcc::with_cutoff(recent_cutoff);

    // Group 2: Evening Catalysts (Top-5 evening buzz concepts)
    let mut e_t12 = BucketAcc::with_cutoff(recent_cutoff);
    let mut e_t34 = BucketAcc::with_cutoff(recent_cutoff);
    let mut e_low = BucketAcc::with_cutoff(recent_cutoff);
    let mut e_front = BucketAcc::with_cutoff(recent_cutoff);

    // Group 3: Actionable Startup Carriers (deduped limit-up stocks inside Top-10 hot concepts)
    let mut c_startup_2b_core = BucketAcc::with_cutoff(recent_cutoff);
    let mut c_anchor_turn = BucketAcc::with_cutoff(recent_cutoff);
    let mut c_early_turn = BucketAcc::with_cutoff(recent_cutoff);
    let mut c_mid_turn = BucketAcc::with_cutoff(recent_cutoff);
    let mut c_late_raid = BucketAcc::with_cutoff(recent_cutoff);
    let mut c_one_word = BucketAcc::with_cutoff(recent_cutoff);
    let mut c_20cm = BucketAcc::with_cutoff(recent_cutoff);
    let mut c_streak_safe = BucketAcc::with_cutoff(recent_cutoff);
    let mut c_streak_anom = BucketAcc::with_cutoff(recent_cutoff);

    let mut recent_cases: Vec<RecentSignalCase> = Vec::new();
    let recent_start = eval_count.saturating_sub(7);
    let mut total_board_signals = 0usize;
    let mut total_carrier_signals = 0usize;
    let mut matched_sessions = 0usize;
    let mut matched_minute_sessions = 0usize;
    let mut recent_sessions_matched = 0usize;
    let mut recent_minute_matched = 0usize;
    let mut baseline_sessions_matched = 0usize;

    fn top10_codes_of(d: &ScorecardDaySummary) -> HashSet<&str> {
        d.top10_board_codes.iter().map(String::as_str).collect()
    }

    for i in 0..eval_count {
        let cur = &days_asc[i];
        let next1 = &days_asc[i + 1];
        let d_t = cur.market_session_date;
        if regime != ScorecardRegimeFilter::All {
            let day_reg = day_regimes
                .and_then(|m| m.get(&d_t))
                .map(String::as_str)
                .unwrap_or("thermometer");
            if day_reg != regime.as_str() {
                continue;
            }
        }
        matched_sessions += 1;
        if cur.has_minute_data {
            matched_minute_sessions += 1;
        }
        if i >= guardian_recent_start {
            recent_sessions_matched += 1;
            if cur.has_minute_data {
                recent_minute_matched += 1;
            }
        } else {
            baseline_sessions_matched += 1;
        }
        let d_1 = next1.market_session_date;
        let win_ctx = EvalWindow {
            d_t,
            d_1,
            d_2: days_asc.get(i + 2).map(|b| b.market_session_date),
            d_3: days_asc.get(i + 3).map(|b| b.market_session_date),
            mkt_1d: next1.equal_weight_mean_ret,
        };
        let next1_top10 = top10_codes_of(next1);
        let prev1_top10 = (i >= 1).then(|| top10_codes_of(&days_asc[i - 1]));
        let prev2_top10 = (i >= 2).then(|| top10_codes_of(&days_asc[i - 2]));

        // --- Group 1: Top-5 Hot Mainline Boards ---
        let mut clean_startup_boards: HashSet<&str> = HashSet::new();
        for (bi, board) in cur.mainline_top5.iter().enumerate() {
            total_board_signals += 1;
            let retained = next1_top10.contains(board.board_code.as_str());
            let out = eval_board_ref_outcome(board, win_ctx, bars_by_sec);
            let win = out.excess_1d.map(|e| e > 0.0);

            // Strictly PIT startup stage classification (requires >= 2 prior trading days in window).
            let mut startup_lbl = "";
            let mut startup_bucket: Option<bool> = None; // Some(true)=startup, Some(false)=late
            if let (Some(p1), Some(p2)) = (&prev1_top10, &prev2_top10) {
                let in_p1 = p1.contains(board.board_code.as_str());
                let in_p2 = p2.contains(board.board_code.as_str());
                if !in_p2 {
                    startup_lbl = if !in_p1 {
                        "启动首日"
                    } else {
                        "启动第2日"
                    };
                    startup_bucket = Some(true);
                } else if in_p1 {
                    startup_lbl = "连榜≥3日";
                    startup_bucket = Some(false);
                }
            }

            let verdict = if retained && out.excess_1d.is_none_or(|e| e >= 0.0) {
                "兑现"
            } else if out.excess_1d.is_some_and(|e| e <= -0.012)
                || (!retained && out.close_1d.is_some_and(|c| c < 0.0))
            {
                "证伪"
            } else {
                "平庸"
            };
            let trap_cn = board.trap_label.as_deref().unwrap_or("稳健");
            let tag = if startup_lbl.is_empty() {
                format!("主线#{}·{}", board.rank, trap_cn)
            } else {
                format!("主线#{}·{startup_lbl}·{trap_cn}", board.rank)
            };
            let b_case = RecentSignalCase {
                signal_date: d_t,
                outcome_1d_date: d_1,
                kind: "mainline_board".into(),
                name: board.board_name.clone(),
                code: board.board_code.clone(),
                board_name: None,
                signal_tag: tag,
                open_premium_1d: round_opt(out.open_1d),
                close_ret_1d: round_opt(out.close_1d),
                excess_ret_1d: round_opt(out.excess_1d),
                close_ret_3d: round_opt(out.close_3d),
                max_gain_3d: round_opt(out.max_gain_3d),
                retained_or_upgraded_1d: retained,
                verdict: verdict.into(),
            };

            m_all.push(&out, win, Some(retained), b_case.clone());
            match startup_bucket {
                Some(true) => m_startup.push(&out, win, Some(retained), b_case.clone()),
                Some(false) => m_late.push(&out, win, Some(retained), b_case.clone()),
                None => {}
            }

            let trap_v = board.trap_verdict.as_deref().unwrap_or("clean");
            if startup_bucket == Some(true) && trap_v == "clean" {
                clean_startup_boards.insert(board.board_name.as_str());
                m_clean_startup.push(&out, win, Some(retained), b_case.clone());
            }
            match trap_v {
                "clean" => m_clean.push(&out, win, Some(retained), b_case.clone()),
                "healthy_divergence" => m_hdiv.push(&out, win, Some(retained), b_case.clone()),
                "trap_warning" => m_trap.push(&out, win, Some(retained), b_case.clone()),
                _ => {}
            }

            if board.board_amount_billion_cny >= 150.0 {
                m_big.push(&out, win, Some(retained), b_case.clone());
            } else {
                m_small.push(&out, win, Some(retained), b_case.clone());
            }

            if i >= recent_start && bi < 2 {
                recent_cases.push(b_case);
            }
        }

        // --- Group 2: Evening Buzz Concepts (Top-5) ---
        for (ei, board) in cur.evening_top5.iter().enumerate() {
            let retained = next1_top10.contains(board.board_code.as_str());
            let out = eval_board_ref_outcome(board, win_ctx, bars_by_sec);
            let win = out.excess_1d.map(|e| e > 0.0);
            let is_top_tier = matches!(
                board.top_authority_tier,
                Some(AuthorityTier::T1 | AuthorityTier::T2)
            );
            let tier_txt = board
                .top_authority_tier
                .map(|t| t.short_label())
                .unwrap_or("常规");
            let pos_txt = if board.front_run_risk {
                "已抢跑"
            } else {
                "低位未抢跑"
            };
            let verdict = if out.excess_1d.is_some_and(|e| e >= 0.008) || retained {
                "兑现"
            } else if out.excess_1d.is_some_and(|e| e <= -0.01) {
                "证伪"
            } else {
                "平庸"
            };
            let e_case = RecentSignalCase {
                signal_date: d_t,
                outcome_1d_date: d_1,
                kind: "evening_board".into(),
                name: board.board_name.clone(),
                code: board.board_code.clone(),
                board_name: None,
                signal_tag: format!("晚间#{}·{tier_txt}·{pos_txt}", board.rank),
                open_premium_1d: round_opt(out.open_1d),
                close_ret_1d: round_opt(out.close_1d),
                excess_ret_1d: round_opt(out.excess_1d),
                close_ret_3d: round_opt(out.close_3d),
                max_gain_3d: round_opt(out.max_gain_3d),
                retained_or_upgraded_1d: retained,
                verdict: verdict.into(),
            };

            if is_top_tier {
                e_t12.push(&out, win, Some(retained), e_case.clone());
            } else {
                e_t34.push(&out, win, Some(retained), e_case.clone());
            }
            if board.front_run_risk {
                e_front.push(&out, win, Some(retained), e_case.clone());
            } else {
                e_low.push(&out, win, Some(retained), e_case.clone());
            }

            if i >= recent_start && ei == 0 {
                recent_cases.push(e_case);
            }
        }

        // --- Group 3: Actionable Startup Carriers (deduped limit-ups inside Top-10 hot concepts) ---
        // Compute max one-word limit-up streak per board so ONLY >=2-board height anchors trigger anchor tagging.
        let mut board_max_ow_streak: HashMap<&str, usize> = HashMap::new();
        for st in &cur.carriers {
            if st.is_one_word {
                let h = st.streak_days.unwrap_or(1);
                let entry = board_max_ow_streak
                    .entry(st.board_name.as_str())
                    .or_insert(0);
                if h > *entry {
                    *entry = h;
                }
            }
        }

        let mut day_carrier_picks: Vec<(&ScorecardCarrierRef, RecentSignalCase, bool)> = Vec::new();
        for st in &cur.carriers {
            let Some(out) =
                eval_stock_outcome(&st.security_id, &st.security_name, win_ctx, bars_by_sec)
            else {
                continue;
            };
            total_carrier_signals += 1;
            let win = out.close_1d.map(|c| c > 0.0);
            let lim_th = approx_limit_threshold_on(&st.security_id, &st.security_name, d_t);
            let is_late = st.seal_quality.as_deref() == Some("late_raid")
                || st.first_seal_time.as_deref().is_some_and(|t| t >= "14:15")
                || st.last_seal_time.as_deref().is_some_and(|t| t >= "14:15");
            let is_messy = st.open_board_count.is_some_and(|n| n >= 3)
                || matches!(
                    st.turnover_health.as_deref(),
                    Some("爆量分歧" | "突发爆量" | "高位强换手")
                );
            let has_minute = st.first_seal_time.is_some() || st.seal_quality.is_some();
            let is_early = !is_late
                && !is_messy
                && st.first_seal_time.as_deref().is_some_and(|t| t <= "10:00");
            let is_anom_risk =
                matches!(st.anomaly_status.as_deref(), Some("imminent" | "triggered"));
            let is_safe_streak = st.streak_days.is_some_and(|k| k >= 2) && !is_anom_risk;
            let ow_h = board_max_ow_streak
                .get(st.board_name.as_str())
                .copied()
                .unwrap_or(0);
            // Tightened definition: >=2-board one-word height anchor + minute-verified early/safe turnover runner-up.
            let is_anchor_turnover = ow_h >= 2
                && !st.is_one_word
                && has_minute
                && !is_late
                && !is_messy
                && (is_early || is_safe_streak);
            let is_startup_2b_core = !st.is_one_word
                && has_minute
                && !is_late
                && !is_messy
                && st.streak_days == Some(2)
                && !is_anom_risk
                && clean_startup_boards.contains(st.board_name.as_str());

            let upg = out.upgraded_1d.unwrap_or(false);
            let verdict = if upg
                || out.close_1d.is_some_and(|c| c >= 0.03)
                || (out.max_gain_3d.is_some_and(|m| m >= 0.08)
                    && out.close_1d.is_none_or(|c| c > -0.03))
            {
                "兑现"
            } else if out.close_1d.is_some_and(|c| c <= -0.03) {
                "证伪"
            } else {
                "平庸"
            };
            let mut bits = Vec::new();
            if st.is_one_word {
                if st.streak_days.is_some_and(|k| k >= 3) {
                    bits.push("高位一字锚·防一致".to_string());
                } else if st.streak_days == Some(2) {
                    bits.push("2板一字锚·仅观望".to_string());
                } else {
                    bits.push("首板一字".to_string());
                }
            } else if is_anchor_turnover {
                bits.push(format!("{ow_h}板一字锚·次强换手"));
            } else if is_startup_2b_core {
                bits.push("稳健启动·2板换手".to_string());
            } else if let Some(rt) = st.role_tag.as_deref() {
                bits.push(rt.to_string());
            }
            if let Some(k) = st.streak_days {
                bits.push(format!("{k}板"));
            }
            if let Some(t) = st.first_seal_time.as_deref() {
                bits.push(t.to_string());
            }
            let s_case = RecentSignalCase {
                signal_date: d_t,
                outcome_1d_date: d_1,
                kind: "startup_carrier".into(),
                name: st.security_name.clone(),
                code: st.security_id.clone(),
                board_name: Some(st.board_name.clone()),
                signal_tag: bits.join("·"),
                open_premium_1d: round_opt(out.open_1d),
                close_ret_1d: round_opt(out.close_1d),
                excess_ret_1d: round_opt(out.excess_1d),
                close_ret_3d: round_opt(out.close_3d),
                max_gain_3d: round_opt(out.max_gain_3d),
                retained_or_upgraded_1d: upg,
                verdict: verdict.into(),
            };

            if st.is_one_word {
                c_one_word.push(&out, win, out.upgraded_1d, s_case.clone());
            } else {
                if is_startup_2b_core {
                    c_startup_2b_core.push(&out, win, out.upgraded_1d, s_case.clone());
                }
                if is_anchor_turnover {
                    c_anchor_turn.push(&out, win, out.upgraded_1d, s_case.clone());
                }
                if is_late {
                    c_late_raid.push(&out, win, out.upgraded_1d, s_case.clone());
                } else if is_early {
                    c_early_turn.push(&out, win, out.upgraded_1d, s_case.clone());
                } else if st.first_seal_time.is_some() {
                    c_mid_turn.push(&out, win, out.upgraded_1d, s_case.clone());
                }
                if lim_th >= 0.19 {
                    c_20cm.push(&out, win, out.upgraded_1d, s_case.clone());
                }
            }

            if st.streak_days.is_some_and(|k| k >= 2) {
                if is_anom_risk {
                    c_streak_anom.push(&out, win, out.upgraded_1d, s_case.clone());
                } else {
                    c_streak_safe.push(&out, win, out.upgraded_1d, s_case.clone());
                }
            }

            if i >= recent_start && st.board_rank <= 3 && !st.is_one_word {
                day_carrier_picks.push((st, s_case, is_startup_2b_core || is_anchor_turnover));
            }
        }

        if i >= recent_start {
            day_carrier_picks.sort_by(|a, b| {
                b.2.cmp(&a.2)
                    .then_with(|| {
                        b.0.streak_days
                            .unwrap_or(1)
                            .cmp(&a.0.streak_days.unwrap_or(1))
                    })
                    .then_with(|| {
                        a.0.first_seal_time
                            .as_deref()
                            .unwrap_or("99:99")
                            .cmp(b.0.first_seal_time.as_deref().unwrap_or("99:99"))
                    })
                    .then_with(|| b.0.amount_billion_cny.total_cmp(&a.0.amount_billion_cny))
            });
            for (_, s_case, _) in day_carrier_picks.into_iter().take(2) {
                recent_cases.push(s_case);
            }
        }
    }

    recent_cases.reverse();
    let static_catalog_note = "概念成员归属沿用最新财联社细分概念快照（存在概念词典静态回溯偏差），价格/连板/异动/情绪与收益兑现严格时点无未来函数。";
    let disclosure = if matched_minute_sessions < matched_sessions {
        format!(
            "{base_disclosure} 分钟线首封/尾盘识别覆盖 {matched_minute_sessions}/{matched_sessions} 个交易日（缺失年份保持未知不补0，且不纳入需分钟验证的精选载体桶）；{static_catalog_note}"
        )
    } else {
        format!("{base_disclosure} {static_catalog_note}")
    };

    let board_g_ctx = GuardianFinishCtx {
        recent_sessions: recent_sessions_matched,
        baseline_sessions: baseline_sessions_matched,
        incomplete_data: !price_outcomes_available,
    };
    let carrier_g_ctx = GuardianFinishCtx {
        recent_sessions: recent_sessions_matched,
        baseline_sessions: baseline_sessions_matched,
        incomplete_data: !price_outcomes_available
            || (recent_sessions_matched > 0 && recent_minute_matched < recent_sessions_matched),
    };

    SignalScorecardResponse {
        window_days,
        regime_filter: regime.as_str().to_string(),
        evaluated_sessions: matched_sessions,
        minute_sessions: matched_minute_sessions,
        date_from: days_asc.first().map(|b| b.market_session_date),
        date_to: days_asc.last().map(|b| b.market_session_date),
        price_outcomes_available,
        total_board_signals,
        total_carrier_signals,
        mainline_buckets: vec![
            m_clean_startup.finish(
                "mainline_clean_startup",
                "首选方向：启动初期 + 排雷稳健",
                "前第2日未入前10且承接稳健的新启动核心主线",
                board_g_ctx,
            ),
            m_all.finish(
                "mainline_all",
                "主线 Top5（全量基准）",
                "全部前5热度板块",
                board_g_ctx,
            ),
            m_startup.finish(
                "mainline_startup",
                "启动初期（首日/第2日新晋）",
                "前第2日未入前10的新启动主线",
                board_g_ctx,
            ),
            m_late.finish(
                "mainline_late",
                "高位连榜（连续≥3日）",
                "已连续2日以上在前10的高位主线",
                board_g_ctx,
            ),
            m_clean.finish(
                "mainline_clean",
                "排雷：承接稳健",
                "trap=clean",
                board_g_ctx,
            ),
            m_hdiv.finish(
                "mainline_hdiv",
                "排雷：主线健康分歧",
                "trap=healthy_divergence",
                board_g_ctx,
            ),
            m_trap.finish(
                "mainline_trap",
                "排雷：脉冲证伪警示",
                "trap=trap_warning",
                board_g_ctx,
            ),
            m_big.finish(
                "mainline_big",
                "容量：核心主线 (≥150亿)",
                "大资金容量方向",
                board_g_ctx,
            ),
            m_small.finish(
                "mainline_small",
                "容量：中小支线 (<150亿)",
                "小微支线参照",
                board_g_ctx,
            ),
        ],
        evening_buckets: vec![
            e_front.finish(
                "eve_front",
                "晚间催化：叠盘面先动 (3日≥6%)",
                "盘面已有资金先动+晚间催化共振（2年实证优于纯冷门）",
                board_g_ctx,
            ),
            e_low.finish(
                "eve_low",
                "晚间催化：纯低位冷门 (<6%)",
                "脱离盘面资金的纯晚间消息（需次日竞价验证，勿盲追）",
                board_g_ctx,
            ),
            e_t12.finish(
                "eve_t12",
                "晚间催化：T1/T2 顶层部委",
                "权威政策消息（需配合盘面资金与次日竞价确认）",
                board_g_ctx,
            ),
            e_t34.finish(
                "eve_t34",
                "晚间催化：T3/T4 常规消息",
                "常规产业/公司快讯（参照组）",
                board_g_ctx,
            ),
        ],
        carrier_buckets: vec![
            c_startup_2b_core.finish(
                "carrier_startup_2b_core",
                "首选载体：启动稳健主线·2板换手",
                "启动初期且排雷稳健主线内，异动安全的可买2板换手核心",
                carrier_g_ctx,
            ),
            c_anchor_turn.finish(
                "carrier_anchor_turnover",
                "≥2板一字锚·早盘/连板次强换手",
                "同板块有≥2板一字高度锚时，早盘(≤10:00)或≥2板安全换手次强（剔除1板一字与盘中后排）",
                carrier_g_ctx,
            ),
            c_early_turn.finish(
                "carrier_early_turnover",
                "早盘硬封换手 (≤10:00)",
                "早盘半小时内换手封板（剔除一字与尾盘）",
                carrier_g_ctx,
            ),
            c_mid_turn.finish(
                "carrier_mid_steady",
                "盘中稳封 (10:01–14:14)",
                "盘中正常时段换手封板",
                carrier_g_ctx,
            ),
            c_late_raid.finish(
                "carrier_late_raid",
                "尾盘偷袭 (≥14:15)",
                "尾盘拉板脉冲（防次日低开兑现）",
                carrier_g_ctx,
            ),
            c_one_word.finish(
                "carrier_one_word",
                "一字顶板（买不到·情绪锚）",
                "全天缩量顶一字，仅作板块强度参照",
                board_g_ctx,
            ),
            c_20cm.finish(
                "carrier_20cm",
                "20cm/30cm 换手弹性先锋",
                "创业板/科创板/北交所换手涨停标的",
                board_g_ctx,
            ),
            c_streak_safe.finish(
                "carrier_streak_safe",
                "连板载体：异动安全空间",
                "2板+且距10日/30日严重异动红线安全",
                board_g_ctx,
            ),
            c_streak_anom.finish(
                "carrier_streak_anom",
                "连板载体：临近/已触异动",
                "2板+且临近或触发严重异动红线",
                board_g_ctx,
            ),
        ],
        recent_cases,
        disclosure,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::domain::{
        daily_brief::build_daily_linkage_brief_with_microstructure,
        market_catalog::{
            CompactDailyBar, ConceptBoardDef, ConceptMemberInfo, SectorTrack, SecurityMeta,
        },
        microstructure::StockMicrostructure,
    };
    use chrono::{Datelike, TimeZone, Utc};

    #[test]
    fn pit_scorecard_separates_anchor_turnover_carrier_from_late_raid_and_keeps_failed_samples() {
        let mut days = Vec::new();
        let mut cur = NaiveDate::from_ymd_opt(2026, 11, 2).unwrap();
        while days.len() < 18 {
            if cur.weekday().num_days_from_monday() < 5 {
                days.push(cur);
            }
            cur += chrono::Duration::days(1);
        }
        let mk_sec = |code: &str, name: &str| SecurityMeta {
            code: code.into(),
            name: name.into(),
            exchange: "SZ".into(),
            industry: "计算机".into(),
            status: "在市".into(),
            list_date: Some(NaiveDate::from_ymd_opt(2015, 1, 1).unwrap()),
            delist_date: None,
        };
        let secs = vec![
            mk_sec("000158.SZ", "一字锚龙"),
            mk_sec("002261.SZ", "换手载体"),
            mk_sec("002300.SZ", "尾盘偷袭"),
            mk_sec("002350.SZ", "盘中跟风"),
            mk_sec("002400.SZ", "普通成员"),
        ];

        // Day i=15 is signal day T; i=16 is T+1; i=17 is T+2 (so we test both 1d & partial 3d!).
        let t_idx = 15;
        let mut daily_bars: HashMap<String, HashMap<NaiveDate, CompactDailyBar>> = HashMap::new();
        let mut sc_bars: HashMap<String, HashMap<NaiveDate, ScorecardBar>> = HashMap::new();
        for m in &secs {
            let mut mp = HashMap::new();
            let mut smp = HashMap::new();
            let mut px = 10.0_f64;
            for (di, &d) in days.iter().enumerate() {
                let (open, high, low, close) =
                    if di == t_idx - 1 && (m.code == "000158.SZ" || m.code == "002261.SZ") {
                        let lim = px * 1.10;
                        (px * 1.01, lim, px, lim) // 1st board yesterday so today is 2nd board!
                    } else if di == t_idx {
                        if m.code == "000158.SZ" {
                            let lim = px * 1.10;
                            (lim, lim, lim, lim) // 2-board one-word height anchor
                        } else if m.code == "002261.SZ"
                            || m.code == "002300.SZ"
                            || m.code == "002350.SZ"
                        {
                            let lim = px * 1.10;
                            (px * 1.01, lim, px, lim) // turnover limit-up
                        } else {
                            (px, px * 1.03, px * 0.99, px * 1.02)
                        }
                    } else if di == t_idx + 1 {
                        if m.code == "000158.SZ" || m.code == "002261.SZ" {
                            // Strong continuation next day (+10% upgrade!)
                            let lim = px * 1.10;
                            (px * 1.04, lim, px * 1.02, lim)
                        } else if m.code == "002300.SZ" {
                            // Late raid fails badly next day (-6% drawdown -> MUST be preserved!)
                            (px * 0.97, px * 0.98, px * 0.93, px * 0.94)
                        } else {
                            (px, px * 1.01, px * 0.99, px)
                        }
                    } else {
                        (px, px * 1.01, px * 0.99, px * 1.002)
                    };
                mp.insert(
                    d,
                    CompactDailyBar {
                        open,
                        high,
                        low,
                        close,
                        adj_factor: 1.0,
                        volume: 1_000_000,
                        amount: 1.5e9,
                        turnover: Some(8.0),
                        float_cap_cny: Some(20.0e9),
                    },
                );
                smp.insert(
                    d,
                    ScorecardBar {
                        open,
                        high,
                        close,
                        adj_factor: 1.0,
                    },
                );
                px = close;
            }
            daily_bars.insert(m.code.clone(), mp);
            sc_bars.insert(m.code.clone(), smp);
        }

        let boards = vec![ConceptBoardDef {
            board_code: "cls_ascend".into(),
            board_name: "华为昇腾".into(),
            track: SectorTrack::ClsConcept,
            official_index_code: None,
            members: secs
                .iter()
                .map(|m| ConceptMemberInfo {
                    code: m.code.clone(),
                    name: m.name.clone(),
                    is_core: true,
                    weight: 10,
                    assoc_desc: "昇腾".into(),
                })
                .collect(),
        }];

        let mut micros = HashMap::new();
        micros.insert(
            "000158.SZ".into(),
            StockMicrostructure {
                first_seal_time: Some("09:30".into()),
                last_seal_time: Some("09:30".into()),
                open_board_count: 0,
                late_session_amt_ratio: Some(0.05),
                late_session_ret: Some(0.0),
                intraday_rebound_amp: Some(0.0),
                seal_quality: Some("one_word".into()),
                vwap_support_ratio: None,
                underwater_time_ratio: None,
            },
        );
        micros.insert(
            "002261.SZ".into(),
            StockMicrostructure {
                first_seal_time: Some("09:34".into()),
                last_seal_time: Some("09:34".into()),
                open_board_count: 0,
                late_session_amt_ratio: Some(0.06),
                late_session_ret: Some(0.0),
                intraday_rebound_amp: Some(0.09),
                seal_quality: Some("early_iron".into()),
                vwap_support_ratio: None,
                underwater_time_ratio: None,
            },
        );
        micros.insert(
            "002300.SZ".into(),
            StockMicrostructure {
                first_seal_time: Some("14:36".into()),
                last_seal_time: Some("14:36".into()),
                open_board_count: 0,
                late_session_amt_ratio: Some(0.55),
                late_session_ret: Some(0.06),
                intraday_rebound_amp: Some(0.09),
                seal_quality: Some("late_raid".into()),
                vwap_support_ratio: None,
                underwater_time_ratio: None,
            },
        );
        micros.insert(
            "002350.SZ".into(),
            StockMicrostructure {
                first_seal_time: Some("13:28".into()),
                last_seal_time: Some("13:28".into()),
                open_board_count: 0,
                late_session_amt_ratio: Some(0.10),
                late_session_ret: Some(0.0),
                intraday_rebound_amp: Some(0.09),
                seal_quality: Some("mid_steady".into()),
                vwap_support_ratio: None,
                underwater_time_ratio: None,
            },
        );

        let mut briefs = Vec::new();
        for idx in [t_idx, t_idx + 1] {
            let d = days[idx];
            let as_of = chrono_tz::Asia::Shanghai
                .from_local_datetime(&d.and_hms_opt(21, 0, 0).unwrap())
                .single()
                .unwrap()
                .with_timezone(&Utc);
            let ms = if idx == t_idx {
                &micros
            } else {
                &HashMap::new()
            };
            let b = build_daily_linkage_brief_with_microstructure(
                d,
                d,
                as_of,
                &days[..=idx],
                secs.clone(),
                &daily_bars,
                &HashMap::new(),
                boards.clone(),
                &[],
                &HashMap::new(),
                ms,
            )
            .unwrap();
            briefs.push(b);
        }

        // Verify carrier_note on signal day T:
        let b_t = &briefs[0].top_hot_concepts[0];
        let r_anchor = b_t
            .top_stocks
            .iter()
            .find(|s| s.security_id == "000158.SZ")
            .unwrap();
        let r_turn = b_t
            .top_stocks
            .iter()
            .find(|s| s.security_id == "002261.SZ")
            .unwrap();
        let r_mid = b_t
            .top_stocks
            .iter()
            .find(|s| s.security_id == "002350.SZ")
            .unwrap();
        assert_eq!(r_anchor.carrier_note.as_deref(), Some("2板一字锚·仅观望"));
        assert_eq!(r_turn.carrier_note.as_deref(), Some("一字锚·次强换手"));
        assert_eq!(r_mid.carrier_note, None);

        let sc = compute_signal_scorecard(&briefs, &sc_bars, 25);
        assert_eq!(sc.evaluated_sessions, 1);
        assert_eq!(sc.minute_sessions, 1);
        assert!(sc.price_outcomes_available);

        // Verify compact ScorecardDaySummary JSON roundtrip & exact bar-key extraction produce identical output!
        let compact_days: Vec<ScorecardDaySummary> = briefs
            .iter()
            .map(|b| {
                let v = serde_json::to_value(extract_scorecard_day_summary(b)).unwrap();
                serde_json::from_value(v).unwrap()
            })
            .collect();
        let keys = collect_scorecard_bar_keys(&compact_days);
        assert!(!keys.is_empty());
        assert!(keys.contains(&(days[t_idx], "002261.SZ".into())));
        assert!(keys.contains(&(days[t_idx + 1], "002261.SZ".into())));
        let sc2 = compute_signal_scorecard_from_days(&compact_days, &sc_bars, 25);
        assert_eq!(
            serde_json::to_value(&sc).unwrap(),
            serde_json::to_value(&sc2).unwrap()
        );

        let anchor_b = sc
            .carrier_buckets
            .iter()
            .find(|b| b.key == "carrier_anchor_turnover")
            .unwrap();
        assert_eq!(anchor_b.sample_count, 1);
        assert_eq!(anchor_b.upgrade_or_retain_rate_1d, Some(1.0));
        assert!(anchor_b.close_ret_1d_median.unwrap() > 0.09);
        assert_eq!(anchor_b.win_count, 1);
        assert_eq!(anchor_b.cases.len(), 1);
        assert_eq!(anchor_b.cases[0].code, "002261.SZ");

        let late_b = sc
            .carrier_buckets
            .iter()
            .find(|b| b.key == "carrier_late_raid")
            .unwrap();
        assert_eq!(late_b.sample_count, 1);
        assert_eq!(late_b.big_drawdown_rate_1d, Some(1.0));
        assert!(late_b.close_ret_1d_median.unwrap() < -0.05);
        assert!(late_b.small_sample_warning);
        assert_eq!(late_b.fail_count, 1);
        assert_eq!(late_b.cases[0].verdict, "证伪");
    }

    #[test]
    fn scorecard_uses_date_aware_limit_threshold_for_pre_reform_chinext() {
        let d_t = NaiveDate::from_ymd_opt(2020, 7, 15).unwrap();
        let d_1 = NaiveDate::from_ymd_opt(2020, 7, 16).unwrap();
        let days = vec![
            ScorecardDaySummary {
                market_session_date: d_t,
                equal_weight_mean_ret: Some(0.01),
                has_minute_data: true,
                top10_board_codes: vec!["cls80001".into()],
                mainline_top5: vec![ScorecardBoardRef {
                    board_code: "cls80001".into(),
                    board_name: "芯片".into(),
                    rank: 1,
                    board_amount_billion_cny: 120.0,
                    trap_verdict: Some("clean".into()),
                    trap_label: None,
                    top_authority_tier: None,
                    front_run_risk: false,
                    members: vec![("300001.SZ".into(), "特锐德".into())],
                }],
                evening_top5: Vec::new(),
                carriers: vec![ScorecardCarrierRef {
                    security_id: "300001.SZ".into(),
                    security_name: "特锐德".into(),
                    board_name: "芯片".into(),
                    board_rank: 1,
                    board_has_one_word: false,
                    is_one_word: false,
                    streak_days: Some(1),
                    first_seal_time: Some("09:42".into()),
                    last_seal_time: Some("09:42".into()),
                    open_board_count: Some(0),
                    turnover_health: Some("健康换手".into()),
                    primary_theme_code: Some("cls80001".into()),
                    seal_quality: Some("early_iron".into()),
                    carrier_note: None,
                    role_tag: Some("弹性先锋".into()),
                    anomaly_status: None,
                    amount_billion_cny: 12.0,
                }],
            },
            ScorecardDaySummary {
                market_session_date: d_1,
                equal_weight_mean_ret: Some(0.005),
                has_minute_data: false,
                top10_board_codes: Vec::new(),
                mainline_top5: Vec::new(),
                evening_top5: Vec::new(),
                carriers: Vec::new(),
            },
        ];
        let mut bars: HashMap<String, HashMap<NaiveDate, ScorecardBar>> = HashMap::new();
        let mut m = HashMap::new();
        m.insert(
            d_t,
            ScorecardBar {
                open: 10.0,
                high: 10.0,
                close: 10.0,
                adj_factor: 1.0,
            },
        );
        // +10.0% on 2020-07-16 (before 2020-08-24 ChiNext 20% reform) MUST count as 10% limit-up
        // upgrade, and MUST NOT enter the 20cm carrier bucket.
        m.insert(
            d_1,
            ScorecardBar {
                open: 10.5,
                high: 11.0,
                close: 11.0,
                adj_factor: 1.0,
            },
        );
        bars.insert("300001.SZ".into(), m);

        let sc = compute_signal_scorecard_from_days(&days, &bars, 25);
        let early_b = sc
            .carrier_buckets
            .iter()
            .find(|b| b.key == "carrier_early_turnover")
            .unwrap();
        assert_eq!(early_b.sample_count, 1);
        assert_eq!(early_b.upgrade_or_retain_rate_1d, Some(1.0));
        let b20 = sc
            .carrier_buckets
            .iter()
            .find(|b| b.key == "carrier_20cm")
            .unwrap();
        assert_eq!(b20.sample_count, 0);
    }

    #[test]
    fn style_guardian_evaluates_insufficient_retired_healthy_and_caps_incomplete_at_watch() {
        // 1. Small sample -> Insufficient
        let small = GuardianSliceStats {
            sample_count: 4,
            win_rate_1d: Some(0.20),
            close_ret_1d_median: Some(-0.04),
            big_drawdown_rate_1d: Some(0.50),
            sessions_in_slice: 40,
        };
        let base = GuardianSliceStats {
            sample_count: 50,
            win_rate_1d: Some(0.65),
            close_ret_1d_median: Some(0.03),
            big_drawdown_rate_1d: Some(0.15),
            sessions_in_slice: 200,
        };
        let g_insuff = evaluate_bucket_guardian(&small, &base, false);
        assert_eq!(g_insuff.verdict, GuardianVerdict::Insufficient);

        // 2. Severe degradation with complete data -> Retired
        let degraded = GuardianSliceStats {
            sample_count: 12,
            win_rate_1d: Some(0.30),
            close_ret_1d_median: Some(-0.025),
            big_drawdown_rate_1d: Some(0.50),
            sessions_in_slice: 40,
        };
        let g_retired = evaluate_bucket_guardian(&degraded, &base, false);
        assert_eq!(g_retired.verdict, GuardianVerdict::Retired);

        // 3. RFC-0012 §2.2 Incomplete-data ceiling invariant: NEVER Retired when incomplete_data=true!
        let g_capped = evaluate_bucket_guardian(&degraded, &base, true);
        assert_eq!(g_capped.verdict, GuardianVerdict::Watch);
        assert!(g_capped.incomplete_data);

        // 4. Healthy performance -> Healthy
        let healthy = GuardianSliceStats {
            sample_count: 14,
            win_rate_1d: Some(0.68),
            close_ret_1d_median: Some(0.032),
            big_drawdown_rate_1d: Some(0.12),
            sessions_in_slice: 40,
        };
        let g_ok = evaluate_bucket_guardian(&healthy, &base, false);
        assert_eq!(g_ok.verdict, GuardianVerdict::Healthy);
    }

    #[test]
    fn regime_slicing_filters_scorecard_sessions_by_macro_tier() {
        let d1 = NaiveDate::from_ymd_opt(2026, 12, 1).unwrap();
        let d2 = NaiveDate::from_ymd_opt(2026, 12, 2).unwrap();
        let d3 = NaiveDate::from_ymd_opt(2026, 12, 3).unwrap();
        let mk_day = |d: NaiveDate| ScorecardDaySummary {
            market_session_date: d,
            equal_weight_mean_ret: Some(0.01),
            has_minute_data: true,
            top10_board_codes: vec!["cls1".into()],
            mainline_top5: vec![ScorecardBoardRef {
                board_code: "cls1".into(),
                board_name: "算力".into(),
                rank: 1,
                board_amount_billion_cny: 200.0,
                trap_verdict: Some("clean".into()),
                trap_label: Some("稳健".into()),
                top_authority_tier: None,
                front_run_risk: false,
                members: vec![],
            }],
            evening_top5: vec![],
            carriers: vec![],
        };
        let days = vec![mk_day(d1), mk_day(d2), mk_day(d3)];
        let mut regimes = HashMap::new();
        regimes.insert(d1, "attack".into());
        regimes.insert(d2, "defense".into());

        let sc_all = compute_signal_scorecard_from_days_with_regime(
            &days,
            &HashMap::new(),
            25,
            ScorecardRegimeFilter::All,
            Some(&regimes),
        );
        assert_eq!(sc_all.evaluated_sessions, 2);

        let sc_attack = compute_signal_scorecard_from_days_with_regime(
            &days,
            &HashMap::new(),
            25,
            ScorecardRegimeFilter::Attack,
            Some(&regimes),
        );
        assert_eq!(sc_attack.evaluated_sessions, 1);
        assert_eq!(sc_attack.regime_filter, "attack");

        let sc_thermo = compute_signal_scorecard_from_days_with_regime(
            &days,
            &HashMap::new(),
            25,
            ScorecardRegimeFilter::Thermometer,
            Some(&regimes),
        );
        assert_eq!(sc_thermo.evaluated_sessions, 0);
    }
}
