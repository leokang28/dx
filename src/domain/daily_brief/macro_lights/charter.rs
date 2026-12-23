//! Trading Charter v1.0 position tier evaluator driven by 3-light macro regime.
use super::*;
use crate::domain::policy_config::DxPolicyConfig;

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
