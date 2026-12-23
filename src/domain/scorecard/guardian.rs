//! Style Guardian decay detector and rolling per-bucket statistical accumulators.
use super::{
    finite_median,
    outcomes::RealizedOutcome,
    round_opt, round6,
    types::{
        BucketGuardianStatus, GuardianSliceStats, GuardianVerdict, RecentSignalCase,
        ScorecardBucket,
    },
};
use chrono::NaiveDate;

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

#[derive(Default)]
pub(super) struct SliceAcc {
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
pub(super) struct BucketAcc {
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
pub(super) struct GuardianFinishCtx {
    pub(super) recent_sessions: usize,
    pub(super) baseline_sessions: usize,
    pub(super) incomplete_data: bool,
}

#[derive(Clone, Copy)]
pub(super) struct EvalWindow {
    pub(super) d_t: NaiveDate,
    pub(super) d_1: NaiveDate,
    pub(super) d_2: Option<NaiveDate>,
    pub(super) d_3: Option<NaiveDate>,
    pub(super) mkt_1d: Option<f64>,
}

impl BucketAcc {
    pub(super) fn with_cutoff(recent_cutoff: Option<NaiveDate>) -> Self {
        Self {
            recent_cutoff,
            ..Self::default()
        }
    }

    pub(super) fn push(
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

    pub(super) fn finish(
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
