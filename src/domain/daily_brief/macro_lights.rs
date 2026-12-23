//! Regime-adaptive 3-light macro gate (60d relative volume, 120d emotion position x direction,
//! G1 mainline check) and Trading Charter v1.0 position tier evaluator.
use super::*;
use crate::domain::policy_config::{DxPolicyConfig, MacroLightsPolicy};
use chrono::NaiveDate;
use serde::Serialize;

/// White-box mapping from daily market sentiment & liquidity regime to Trading Charter v1.0
/// Stage-1 position tier (`3成进攻` / `1成温度计` / `0成空仓`). Pure derived view with zero
/// schema change to `DailyLinkageBrief`, preserving `content_hash` on all sealed briefs.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct CharterPositionGuidance {
    /// `"attack"` | `"probe"` | `"defense"`
    pub tier_code: &'static str,
    pub label: &'static str,
    pub max_position_pct: u8,
    pub single_stock_limit: u8,
    pub exit_rule: &'static str,
    pub reason: String,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct MacroHistorySample {
    pub market_session_date: NaiveDate,
    pub total_amount_billion_cny: f64,
    pub non_st_limit_up_count: Option<usize>,
    pub prev_limit_up_close_ret: Option<f64>,
    pub prev_limit_up_open_premium: Option<f64>,
    pub broken_board_rate: Option<f64>,
    pub sentiment_stage: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct VolumeLight {
    /// `"expand"` | `"normal"` | `"shrink"` | `"unknown"`
    pub code: &'static str,
    /// `"放量"` | `"常态"` | `"缩量"` | `"待积累"`
    pub label: &'static str,
    pub amount_vs_60d_avg: Option<f64>,
    pub amount_vs_5d_avg: Option<f64>,
    pub sample_days_60d: usize,
    pub detail: String,
}

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct EmotionLight {
    /// `"low_up"` | `"high_up"` | `"mid_up"` | `"mid_down"` | `"high_down"` | `"low_down"` | `"unknown"`
    pub code: &'static str,
    /// `"低位·转强↑"` | `"高位·转强↑"` | `"中位·转强↑"` | `"中位·走弱↓"` | `"高位·走弱↓"` | `"低位·走弱↓"` | `"待积累"`
    pub label: &'static str,
    pub position_label: &'static str,
    pub direction_label: &'static str,
    pub composite_pct_120d: Option<f64>,
    pub prev_composite_pct_120d: Option<f64>,
    pub prev_lu_open_pct_120d: Option<f64>,
    pub prev_lu_close_pct_120d: Option<f64>,
    pub sample_days_120d: usize,
    pub detail: String,
}

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct MainlineLight {
    /// `"active"` | `"none"` | `"unknown"`
    pub code: &'static str,
    /// `"有真主线"` | `"无主线"` | `"待观察"`
    pub label: &'static str,
    pub has_mainline: bool,
    pub qualifying_boards: Vec<String>,
    pub detail: String,
}

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct MacroLights {
    pub volume: VolumeLight,
    pub emotion: EmotionLight,
    pub mainline: MainlineLight,
    /// Consecutive trading days (including today) the current sentiment stage has persisted.
    /// `1` = newly switched (awaiting next-day confirmation); `>= 2` = confirmed (RFC-0012 §2.3).
    pub stage_confirmed_days: usize,
    pub stage_confirmation_label: &'static str,
}

fn pit_pct_rank(history: &[f64], value: f64) -> Option<f64> {
    if !value.is_finite() || history.is_empty() {
        return None;
    }
    let le = history
        .iter()
        .filter(|v| v.is_finite() && **v <= value)
        .count();
    let total = history.iter().filter(|v| v.is_finite()).count();
    (total > 0).then(|| (le as f64) / (total as f64))
}

fn composite_emotion_pct(
    window: &[MacroHistorySample],
    non_st_lu: Option<usize>,
    prev_lu_close: Option<f64>,
    broken_rate: Option<f64>,
) -> Option<f64> {
    let mut parts: Vec<f64> = Vec::with_capacity(3);
    if let Some(lu) = non_st_lu {
        let hist: Vec<f64> = window
            .iter()
            .filter_map(|w| w.non_st_limit_up_count.map(|v| v as f64))
            .collect();
        if let Some(p) = pit_pct_rank(&hist, lu as f64) {
            parts.push(p);
        }
    }
    if let Some(plu) = prev_lu_close.filter(|v| v.is_finite()) {
        let hist: Vec<f64> = window
            .iter()
            .filter_map(|w| w.prev_limit_up_close_ret.filter(|v| v.is_finite()))
            .collect();
        if let Some(p) = pit_pct_rank(&hist, plu) {
            parts.push(p);
        }
    }
    if let Some(brk) = broken_rate.filter(|v| v.is_finite()) {
        let hist: Vec<f64> = window
            .iter()
            .filter_map(|w| {
                w.broken_board_rate
                    .filter(|v| v.is_finite())
                    .map(|b| 1.0 - b)
            })
            .collect();
        if let Some(p) = pit_pct_rank(&hist, 1.0 - brk) {
            parts.push(p);
        }
    }
    if parts.is_empty() {
        None
    } else {
        Some(parts.iter().sum::<f64>() / (parts.len() as f64))
    }
}

/// Evaluate the 3 orthogonal, regime-adaptive macro lights strictly from prior PIT sessions
/// (`history` ordered oldest -> newest, strictly excluding `brief.market_session_date`).
pub fn evaluate_macro_lights(
    brief: &DailyLinkageBrief,
    history: &[MacroHistorySample],
) -> MacroLights {
    evaluate_macro_lights_with_policy(brief, history, &MacroLightsPolicy::default())
}

/// Policy-parameterized 3-light macro gate (RFC-0006): uses thresholds from `dx-policy.toml`.
pub fn evaluate_macro_lights_with_policy(
    brief: &DailyLinkageBrief,
    history: &[MacroHistorySample],
    ml_policy: &MacroLightsPolicy,
) -> MacroLights {
    let cur_amt = brief.market_pulse.total_amount_billion_cny;
    let valid_amts: Vec<f64> = history
        .iter()
        .rev()
        .filter(|h| h.total_amount_billion_cny.is_finite() && h.total_amount_billion_cny > 0.0)
        .map(|h| h.total_amount_billion_cny)
        .collect();
    let sample_days_60d = valid_amts.len().min(60);
    let amount_vs_60d_avg = if cur_amt.is_finite() && cur_amt > 0.0 && sample_days_60d >= 10 {
        let avg60 = valid_amts.iter().take(sample_days_60d).sum::<f64>() / (sample_days_60d as f64);
        (avg60 > 0.0).then(|| round6(cur_amt / avg60))
    } else {
        None
    };
    let amount_vs_5d_avg = if cur_amt.is_finite() && cur_amt > 0.0 && !valid_amts.is_empty() {
        let n5 = valid_amts.len().min(5);
        let avg5 = valid_amts.iter().take(n5).sum::<f64>() / (n5 as f64);
        (avg5 > 0.0).then(|| round6(cur_amt / avg5))
    } else {
        None
    };
    let expand_th = ml_policy.volume_expand_ratio;
    let shrink_th = ml_policy.volume_shrink_ratio;
    let (vol_code, vol_label, vol_detail) = match amount_vs_60d_avg {
        Some(r) if r > expand_th => (
            "expand",
            "放量",
            format!("两市成交较近{sample_days_60d}日均量 {r:.2}x（>{expand_th:.2}x），增量活跃"),
        ),
        Some(r) if r < shrink_th => (
            "shrink",
            "缩量",
            format!("两市成交较近{sample_days_60d}日均量 {r:.2}x（<{shrink_th:.2}x），流动性偏弱"),
        ),
        Some(r) => (
            "normal",
            "常态",
            format!(
                "两市成交较近{sample_days_60d}日均量 {r:.2}x（{shrink_th:.2}–{expand_th:.2}x）"
            ),
        ),
        None => (
            "unknown",
            "待积累",
            format!("历史成交样本不足（{sample_days_60d}/10日），暂不判定相对放缩量"),
        ),
    };

    // Emotion light: rolling 120d PIT percentile position x direction
    let win120_start = history.len().saturating_sub(120);
    let win120 = &history[win120_start..];
    let sent = brief.sentiment.as_ref();
    let cur_lu = sent
        .map(|s| s.first_board_count + s.continuous_board_count)
        .or(Some(brief.market_pulse.limit_up_approx_count));
    let cur_plu = sent.and_then(|s| s.prev_limit_up_close_ret);
    let cur_plu_open = sent.and_then(|s| s.prev_limit_up_open_premium);
    let cur_brk = sent.and_then(|s| s.broken_board_rate);
    let sample_days_120d = win120.len();

    let composite_pct_120d = if sample_days_120d >= 20 {
        composite_emotion_pct(win120, cur_lu, cur_plu, cur_brk).map(round6)
    } else {
        None
    };
    let prev_composite_pct_120d = if history.len() >= 21 {
        let prev = &history[history.len() - 1];
        let p_end = history.len() - 1;
        let p_start = p_end.saturating_sub(120);
        composite_emotion_pct(
            &history[p_start..p_end],
            prev.non_st_limit_up_count,
            prev.prev_limit_up_close_ret,
            prev.broken_board_rate,
        )
        .map(round6)
    } else {
        None
    };
    let prev_lu_open_pct_120d = if sample_days_120d >= 20 {
        let hist: Vec<f64> = win120
            .iter()
            .filter_map(|w| w.prev_limit_up_open_premium.filter(|v| v.is_finite()))
            .collect();
        cur_plu_open
            .and_then(|v| pit_pct_rank(&hist, v))
            .map(round6)
    } else {
        None
    };
    let prev_lu_close_pct_120d = if sample_days_120d >= 20 {
        let hist: Vec<f64> = win120
            .iter()
            .filter_map(|w| w.prev_limit_up_close_ret.filter(|v| v.is_finite()))
            .collect();
        cur_plu.and_then(|v| pit_pct_rank(&hist, v)).map(round6)
    } else {
        None
    };

    let (emo_code, emo_label, position_label, direction_label, emo_detail) =
        match composite_pct_120d {
            Some(cur_p) => {
                let (pos_key, pos_lbl) = if cur_p < ml_policy.emotion_low_pct {
                    ("low", "低位")
                } else if cur_p > ml_policy.emotion_high_pct {
                    ("high", "高位")
                } else {
                    ("mid", "中位")
                };
                let (dir_key, dir_lbl) = match prev_composite_pct_120d {
                    Some(prev_p) if cur_p >= prev_p => ("up", "转强↑"),
                    Some(_) => ("down", "走弱↓"),
                    None => ("flat", "持平"),
                };
                let (code, label) = match (pos_key, dir_key) {
                    ("low", "up") => ("low_up", "低位·转强↑"),
                    ("low", "down") => ("low_down", "低位·走弱↓"),
                    ("high", "up") => ("high_up", "高位·转强↑"),
                    ("high", "down") => ("high_down", "高位·走弱↓"),
                    ("mid", "up") => ("mid_up", "中位·转强↑"),
                    ("mid", "down") => ("mid_down", "中位·走弱↓"),
                    ("low", _) => ("low_up", "低位"),
                    ("high", _) => ("high_up", "高位"),
                    _ => ("mid_up", "中位"),
                };
                let hint = match code {
                    "low_up" => "冰点破局转强窗口（样本偏少需控仓）",
                    "low_down" => "退潮寻底区间，大面高发优先防守",
                    "high_up" => "主升延续，关注前排承接",
                    "high_down" => "高位分歧转弱，防一致性兑现",
                    "mid_up" => "常态回暖轮动",
                    _ => "常态走弱分化",
                };
                let prev_txt = prev_composite_pct_120d
                    .map(|p| format!("（昨日 {:.0}%）", p * 100.0))
                    .unwrap_or_default();
                let detail = format!(
                    "近{sample_days_120d}日分位 {:.0}%{prev_txt} · {hint}",
                    cur_p * 100.0
                );
                (code, label, pos_lbl, dir_lbl, detail)
            }
            None => (
                "unknown",
                "待积累",
                "待察",
                "待察",
                format!("历史情绪样本不足（{sample_days_120d}/20日）"),
            ),
        };

    // Mainline light: G1 absolute veto gate across Top-5 hot concepts
    let min_lu = ml_policy.mainline_min_limit_up;
    let min_ret = ml_policy.mainline_min_board_ret;
    let min_share = ml_policy.mainline_min_mkt_share;
    let (main_code, main_label, has_mainline, qualifying_boards, main_detail) = if cur_amt > 0.0 {
        let quals: Vec<String> = brief
            .top_hot_concepts
            .iter()
            .take(5)
            .filter(|b| {
                b.limit_up_count >= min_lu
                    && b.board_ret.is_some_and(|r| r >= min_ret)
                    && (b.board_amount_billion_cny / cur_amt) >= min_share
            })
            .map(|b| b.board_name.clone())
            .collect();
        if !quals.is_empty() {
            let preview = quals.iter().take(3).cloned().collect::<Vec<_>>().join("、");
            (
                "active",
                "有真主线",
                true,
                quals,
                format!(
                    "满足门槛（涨停≥{min_lu} · 涨幅≥{:.1}% · 占比≥{:.1}%）：{preview}",
                    min_ret * 100.0,
                    min_share * 100.0
                ),
            )
        } else {
            (
                "none",
                "无主线",
                false,
                vec![],
                format!(
                    "混沌轮动 · 今日无满足（涨停≥{min_lu} · 涨幅≥{:.1}% · 占比≥{:.1}%）的合格主线",
                    min_ret * 100.0,
                    min_share * 100.0
                ),
            )
        }
    } else {
        (
            "unknown",
            "待观察",
            false,
            vec![],
            "当日总成交额缺失，暂不判定主线门槛".to_string(),
        )
    };

    let cur_stage = sent.map(|s| s.sentiment_stage.as_str());
    let (stage_confirmed_days, stage_confirmation_label) = match cur_stage {
        Some(stage) if !stage.is_empty() => {
            let mut streak = 1usize;
            for h in history.iter().rev() {
                if h.sentiment_stage.as_deref() == Some(stage) {
                    streak += 1;
                } else {
                    break;
                }
            }
            let lbl = if streak >= 2 {
                "已确认"
            } else {
                "新切换·待次日确认"
            };
            (streak, lbl)
        }
        _ => (0, "待察"),
    };

    MacroLights {
        volume: VolumeLight {
            code: vol_code,
            label: vol_label,
            amount_vs_60d_avg,
            amount_vs_5d_avg,
            sample_days_60d,
            detail: vol_detail,
        },
        emotion: EmotionLight {
            code: emo_code,
            label: emo_label,
            position_label,
            direction_label,
            composite_pct_120d,
            prev_composite_pct_120d,
            prev_lu_open_pct_120d,
            prev_lu_close_pct_120d,
            sample_days_120d,
            detail: emo_detail,
        },
        mainline: MainlineLight {
            code: main_code,
            label: main_label,
            has_mainline,
            qualifying_boards,
            detail: main_detail,
        },
        stage_confirmed_days,
        stage_confirmation_label,
    }
}

pub fn evaluate_charter_position_tier(brief: &DailyLinkageBrief) -> CharterPositionGuidance {
    evaluate_charter_position_tier_with_lights(brief, None)
}

/// Regime-adaptive 3-light charter position tier (replaces stale 7000亿 / 10000亿 / absolute LU thresholds).
pub fn evaluate_charter_position_tier_with_lights(
    brief: &DailyLinkageBrief,
    lights: Option<&MacroLights>,
) -> CharterPositionGuidance {
    evaluate_charter_position_tier_with_policy(brief, lights, &DxPolicyConfig::default())
}

/// Policy-parameterized charter position tier evaluator using Stage 1 caps from `dx-policy.toml`.
pub fn evaluate_charter_position_tier_with_policy(
    brief: &DailyLinkageBrief,
    lights: Option<&MacroLights>,
    policy: &DxPolicyConfig,
) -> CharterPositionGuidance {
    let fallback_lights;
    let ml = match lights {
        Some(l) => l,
        None => {
            fallback_lights = evaluate_macro_lights_with_policy(brief, &[], &policy.macro_lights);
            &fallback_lights
        }
    };
    let s1 = policy
        .charter_audit
        .stages
        .iter()
        .find(|s| s.stage == 1)
        .or_else(|| policy.charter_audit.stages.first());
    let attack_cap = s1.map(|s| s.attack_cap_pct).unwrap_or(30);
    let thermo_cap = s1.map(|s| s.thermo_cap_pct).unwrap_or(10);
    let defense_cap = s1.map(|s| s.defense_cap_pct).unwrap_or(0);
    let vol = ml.volume.code;
    let emo = ml.emotion.code;
    let has_mainline = ml.mainline.has_mainline;
    let vol_txt = match ml.volume.amount_vs_60d_avg {
        Some(r) => format!("量能{}({r:.2}x)", ml.volume.label),
        None => format!("量能{}", ml.volume.label),
    };
    let emo_txt = match ml.emotion.composite_pct_120d {
        Some(p) => format!("情绪{}({:.0}%)", ml.emotion.label, p * 100.0),
        None => brief
            .sentiment
            .as_ref()
            .map(|s| format!("阶段{}", s.sentiment_stage))
            .unwrap_or_else(|| "情绪待积累".into()),
    };
    let main_txt = if has_mainline {
        let preview = ml
            .mainline
            .qualifying_boards
            .iter()
            .take(2)
            .cloned()
            .collect::<Vec<_>>()
            .join("、");
        format!("主线:{preview}")
    } else if ml.mainline.code == "none" {
        "无合格主线".to_string()
    } else {
        "主线待察".to_string()
    };

    // Fallback when rolling history is unavailable (<20d): rely only on stage + G1 mainline,
    // never stale 7000亿 / 10000亿 absolute turnover gates.
    if emo == "unknown" {
        let stage = brief
            .sentiment
            .as_ref()
            .map(|s| s.sentiment_stage.as_str())
            .unwrap_or("震荡轮动");
        if matches!(stage, "退潮核按钮" | "冰点") {
            return CharterPositionGuidance {
                tier_code: "defense",
                label: "0成空仓",
                max_position_pct: defense_cap,
                single_stock_limit: 0,
                exit_rule: "严禁开新仓，仅观察复盘与破局信号",
                reason: format!("历史样本不足 · 情绪阶段「{stage}」 · {main_txt}"),
            };
        }
        if has_mainline && stage == "主升活跃" {
            return CharterPositionGuidance {
                tier_code: "attack",
                label: "3成进攻",
                max_position_pct: attack_cap,
                single_stock_limit: 1,
                exit_rule: "连板持有；断板减半仓吃趋势（破5日线/断板低点/成本价先触清仓）；亏单≤2T且-8%~-10%熔断",
                reason: format!(
                    "历史样本不足 · 情绪阶段「{stage}」 · {main_txt}，仅{}-{}单笔聚焦核心",
                    policy.charter_audit.buy_window_start, policy.charter_audit.buy_window_end
                ),
            };
        }
        return CharterPositionGuidance {
            tier_code: "probe",
            label: "1成温度计",
            max_position_pct: thermo_cap,
            single_stock_limit: 1,
            exit_rule: "仅1成试错感受温度；断板或次日早盘不及预期直接全清，绝不留底仓扛单",
            reason: format!("历史样本不足 · 情绪阶段「{stage}」 · {main_txt}"),
        };
    }

    if emo == "low_down"
        || (vol == "shrink" && !has_mainline)
        || (emo == "high_down" && !has_mainline)
    {
        return CharterPositionGuidance {
            tier_code: "defense",
            label: "0成空仓",
            max_position_pct: defense_cap,
            single_stock_limit: 0,
            exit_rule: "严禁开新仓，仅观察复盘与破局信号",
            reason: format!("{vol_txt} · {emo_txt} · {main_txt}"),
        };
    }

    if has_mainline
        && ((matches!(emo, "high_up" | "low_up") && vol != "shrink")
            || (emo == "mid_up" && vol == "expand"))
    {
        return CharterPositionGuidance {
            tier_code: "attack",
            label: "3成进攻",
            max_position_pct: attack_cap,
            single_stock_limit: 1,
            exit_rule: "连板持有；断板减半仓吃趋势（破5日线/断板低点/成本价先触清仓）；亏单≤2T且-8%~-10%熔断",
            reason: format!(
                "{vol_txt} · {emo_txt} · {main_txt}，仅{}-{}单笔聚焦核心",
                policy.charter_audit.buy_window_start, policy.charter_audit.buy_window_end
            ),
        };
    }

    CharterPositionGuidance {
        tier_code: "probe",
        label: "1成温度计",
        max_position_pct: thermo_cap,
        single_stock_limit: 1,
        exit_rule: "仅1成试错感受温度；断板或次日早盘不及预期直接全清，绝不留底仓扛单",
        reason: format!(
            "{vol_txt} · {emo_txt} · {main_txt}，控仓只做{}-{}最强确认",
            policy.charter_audit.buy_window_start, policy.charter_audit.buy_window_end
        ),
    }
}
