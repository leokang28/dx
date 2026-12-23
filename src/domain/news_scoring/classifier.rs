//! End-to-end L1 news signal classification, cross-day policy decay, novelty check, and L2 merge guardrails.
use super::{
    L2_EXTRACT_TASK_ID, NEWS_SCORING_RULE_VERSION, POLICY_BACKING_HALF_LIFE_DAYS,
    POLICY_BACKING_LOOKBACK_DAYS, round6,
    rules::{
        detect_notice_flag, extract_subject_slot, is_digest_or_recap_title,
        is_soft_wrapper_or_chatter, is_weak_ceremonial_action, match_t1_subject, match_t2_subject,
        normalize_news_level,
    },
    types::{
        AuthorityTier, CatalystHorizon, CatalystNovelty, NewsSignalProfile, NoticeFlag,
        SignalProvenance,
    },
};
use crate::domain::news_enrichment::SimilarNewsHit;
use chrono::{DateTime, Duration, Timelike, Utc};
use serde_json::Value;

fn match_t3_hard_fact(title: &str, content: &str) -> Option<&'static str> {
    const HARD_FACT_TOKENS: &[&str] = &[
        "签订",
        "中标",
        "采购合同",
        "销售合同",
        "服务合同",
        "筹划购买",
        "拟收购",
        "拟购买",
        "控制权",
        "股票停牌",
        "重大资产重组",
        "提交IPO",
        "递交IPO",
        "IPO文件",
        "业绩预增",
        "净利润同比",
        "同比暴涨",
        "同比大增",
        "批量下线",
        "正式投产",
        "正式投运",
        "并网发电",
        "规模化应用",
        "获许可",
        "扫清关键障碍",
        "持股比例",
        "举牌",
        "增持",
        "拟投资",
        "投建",
        "提价",
        "涨价",
        "加息",
        "降息",
        "降准",
        "达成",
        "建立合作伙伴关系",
        "分销协议",
        "单次曝光",
        "突破",
        "量产",
    ];
    for tok in HARD_FACT_TOKENS {
        if title.contains(tok) {
            return Some(tok);
        }
    }
    // Check quantified order/investment amounts in title or opening content
    if (title.contains("亿元") || title.contains("亿美元"))
        && (title.contains("合同")
            || title.contains("项目")
            || title.contains("收购")
            || title.contains("估值")
            || title.contains("投资"))
    {
        return Some("量化金额硬事实");
    }
    if content.contains("签订") && content.contains("亿元") && content.contains("合同") {
        return Some("正文大额合同");
    }
    None
}

fn classify_horizon(tier: AuthorityTier, title: &str) -> CatalystHorizon {
    const STRUCTURAL_TOKENS: &[&str] = &[
        "五年规划",
        "十五五",
        "十四五",
        "中长期",
        "三年行动计划",
        "行动方案",
        "顶层设计",
        "总体方案",
        "发展规划",
        "中央经济工作会议",
        "中共中央政治局",
        "政治局会议",
        "政府工作报告",
        "扩大内需",
        "两个比重",
        "基础设施体系",
        "深度融合",
    ];
    const MIXED_TOKENS: &[&str] = &[
        "国标",
        "国家标准",
        "安全技术规范",
        "公开征求意见",
        "个人养老金",
        "扩容",
        "首次",
    ];
    let has_structural = STRUCTURAL_TOKENS.iter().any(|tok| title.contains(tok));
    let has_mixed = MIXED_TOKENS.iter().any(|tok| title.contains(tok));
    if has_structural && has_mixed {
        CatalystHorizon::Mixed
    } else if has_structural {
        CatalystHorizon::Structural
    } else if has_mixed && tier.is_policy_backing_eligible() {
        CatalystHorizon::Mixed
    } else if tier == AuthorityTier::T1 {
        CatalystHorizon::Structural
    } else {
        CatalystHorizon::Pulse
    }
}

fn classify_novelty(tier: AuthorityTier, title: &str) -> CatalystNovelty {
    if matches!(tier, AuthorityTier::Digest | AuthorityTier::T4) {
        return CatalystNovelty::ConcreteProgress;
    }
    const FIRST_OR_UPGRADE_TOKENS: &[&str] = &[
        "首次",
        "首套",
        "首个",
        "首提",
        "启动会",
        "两个比重",
        "大幅提高",
        "超预期",
        "突破",
        "提交IPO",
        "获许可",
        "扫清关键障碍",
        "暴涨",
    ];
    if FIRST_OR_UPGRADE_TOKENS
        .iter()
        .any(|tok| title.contains(tok))
    {
        return CatalystNovelty::FirstOrUpgrade;
    }
    const REITERATION_TOKENS: &[&str] = &["重申", "再次强调", "继续落实", "再次呼吁"];
    if REITERATION_TOKENS.iter().any(|tok| title.contains(tok)) {
        return CatalystNovelty::Reiteration;
    }
    CatalystNovelty::ConcreteProgress
}

/// Pure deterministic L1 four-stage classifier producing an auditable `NewsSignalProfile`.
///
/// Guarantees:
/// - `base_weight` is always strictly positive and finite (`>= 0.2`).
/// - Clarifications/regulatory notices/headwinds are tagged in `notice_flag` and kept at `T4`
///   baseline (`0.5`) rather than zeroed or negatively penalized.
/// - Digest/recap roundups are always capped at `Digest` (`0.2`) before T1/T2 matching.
pub fn classify_news_signal(
    title: &str,
    content: &str,
    raw_level: &str,
    _source: &str,
) -> NewsSignalProfile {
    let level = normalize_news_level(raw_level);
    let title_t = title.trim();
    let content_t = content.trim();
    let notice_flag = detect_notice_flag(title_t, content_t);

    // Stage 1a: Omnibus digest / recap roundup -> Digest (0.2), blocks T1/T2 spoofing.
    if is_digest_or_recap_title(title_t) {
        return NewsSignalProfile {
            authority_tier: AuthorityTier::Digest,
            horizon: CatalystHorizon::Pulse,
            novelty: CatalystNovelty::ConcreteProgress,
            notice_flag,
            base_weight: round6(AuthorityTier::Digest.weight()),
            provenance: SignalProvenance::RuleL1,
            rule_version: NEWS_SCORING_RULE_VERSION.into(),
            model_version: None,
            matched_subject: None,
            reason: Some("拼盘/综述/收评降权基线".into()),
        };
    }

    // Stage 1b: Notice flags (clarification / regulatory / external headwind) stay at T4 (0.5)
    // with explicit observational tag — zero hard-zeroing or negative subtraction.
    if notice_flag.is_any() {
        let reason = match notice_flag {
            NoticeFlag::Clarification => "澄清/非主营提示（保留关注基线并贴标）",
            NoticeFlag::RegulatoryRisk => "监管/减持/问询提示（保留关注基线并贴标）",
            NoticeFlag::ExternalHeadwind => "外部限制/下调提示（保留关注基线并贴标）",
            NoticeFlag::None => "",
        };
        return NewsSignalProfile {
            authority_tier: AuthorityTier::T4,
            horizon: CatalystHorizon::Pulse,
            novelty: CatalystNovelty::ConcreteProgress,
            notice_flag,
            base_weight: round6(AuthorityTier::T4.weight()),
            provenance: SignalProvenance::RuleL1,
            rule_version: NEWS_SCORING_RULE_VERSION.into(),
            model_version: None,
            matched_subject: None,
            reason: Some(reason.into()),
        };
    }

    // Stage 1c: Secondary commentary / research digest / interactive Q&A / intraday tick -> cap at T4 (0.5).
    if is_soft_wrapper_or_chatter(title_t, content_t, level) {
        return NewsSignalProfile {
            authority_tier: AuthorityTier::T4,
            horizon: CatalystHorizon::Pulse,
            novelty: CatalystNovelty::ConcreteProgress,
            notice_flag: NoticeFlag::None,
            base_weight: round6(AuthorityTier::T4.weight()),
            provenance: SignalProvenance::RuleL1,
            rule_version: NEWS_SCORING_RULE_VERSION.into(),
            model_version: None,
            matched_subject: None,
            reason: Some("研报转述/盘中异动/互动易软催化".into()),
        };
    }

    // Stage 2: Subject-slot authority extraction (T1 top-level / T2 ministry & state media).
    let subject = extract_subject_slot(title_t, content_t).unwrap_or("");
    let (mut tier, matched_subject, mut reason) =
        if let Some(pat) = match_t1_subject(subject, title_t) {
            (
                AuthorityTier::T1,
                Some(pat.to_string()),
                format!("T1顶层主体直发({pat})"),
            )
        } else if let Some(pat) = match_t2_subject(subject, title_t) {
            (
                AuthorityTier::T2,
                Some(pat.to_string()),
                format!("T2部委/央媒/国标({pat})"),
            )
        } else if let Some(fact) = match_t3_hard_fact(title_t, content_t) {
            (AuthorityTier::T3, None, format!("T3一手硬事实({fact})"))
        } else if level == "A" {
            // Authentic non-digest, non-soft, non-notice A-level breaking wire floors at T3.
            (AuthorityTier::T3, None, "原始A级突发重磅电报".to_string())
        } else {
            (AuthorityTier::T4, None, "常规快讯基线".to_string())
        };

    // Stage 3: Downgrade ceremonial/forum remarks by one tier so routine speeches don't tie with policy rollouts.
    if tier.is_policy_backing_eligible() && is_weak_ceremonial_action(title_t) {
        tier = tier.downgrade_one();
        reason.push_str("·礼节性表态降一档");
    }

    // Stage 4: Horizon & novelty multipliers (upward boost only; authentic A-level gets x1.2 on T1..=T3).
    let horizon = classify_horizon(tier, title_t);
    let novelty = classify_novelty(tier, title_t);
    let level_a_boost = if level == "A" && tier >= AuthorityTier::T3 {
        1.2
    } else {
        1.0
    };
    let base_weight = round6(tier.weight() * novelty.multiplier() * level_a_boost);

    NewsSignalProfile {
        authority_tier: tier,
        horizon,
        novelty,
        notice_flag: NoticeFlag::None,
        base_weight,
        provenance: SignalProvenance::RuleL1,
        rule_version: NEWS_SCORING_RULE_VERSION.into(),
        model_version: None,
        matched_subject,
        reason: Some(reason),
    }
}

/// Compute single-board effective news weight with hit-board dilution (`1 / sqrt(hit_boards)`).
pub fn effective_board_news_weight(
    base_weight: f64,
    match_confidence: f64,
    hit_boards: usize,
) -> f64 {
    if !base_weight.is_finite() || base_weight <= 0.0 {
        return 0.0;
    }
    let conf = if match_confidence.is_finite() {
        match_confidence.clamp(0.5, 1.0)
    } else {
        1.0
    };
    let denom = (hit_boards.max(1) as f64).sqrt();
    round6((base_weight * conf) / denom)
}

/// Diminishing-return aggregation (`sum_k w_(k) / k^0.6`) over descending positive weights,
/// preventing a 10-wire burst from one single event from linearly drowning out other themes.
pub fn diminishing_weighted_sum(weights: &[f64]) -> f64 {
    let mut vals: Vec<f64> = weights
        .iter()
        .copied()
        .filter(|v| v.is_finite() && *v > 0.0)
        .collect();
    if vals.is_empty() {
        return 0.0;
    }
    vals.sort_by(|a, b| b.total_cmp(a));
    let sum: f64 = vals
        .into_iter()
        .enumerate()
        .map(|(idx, w)| w / ((idx + 1) as f64).powf(0.6))
        .sum();
    round6(sum)
}

/// Exponential half-life decay for cross-day T1/T2 structural policy backing (`half_life = 5` trading days).
pub fn policy_backing_decayed_weight(effective_weight: f64, trading_days_ago: usize) -> f64 {
    if !effective_weight.is_finite()
        || effective_weight <= 0.0
        || trading_days_ago == 0
        || trading_days_ago > POLICY_BACKING_LOOKBACK_DAYS
    {
        return 0.0;
    }
    let decay = 0.5_f64.powf((trading_days_ago as f64) / POLICY_BACKING_HALF_LIFE_DAYS);
    round6(effective_weight * decay)
}

/// Gate L2 async LLM refinement to ~15%–20% high-value / boundary wires (A/B level, L1 T1/T2
/// policy review, or substantive evening wires), always skipping omnibus digests.
pub fn should_run_l2_signal_extraction(
    l1: &NewsSignalProfile,
    raw_level: &str,
    published_at: DateTime<Utc>,
    title: &str,
    content_len: usize,
) -> bool {
    if l1.authority_tier == AuthorityTier::Digest || title.trim().chars().count() < 6 {
        return false;
    }
    let level = normalize_news_level(raw_level);
    if matches!(level, "A" | "B") {
        return true;
    }
    if l1.authority_tier.is_policy_backing_eligible() {
        return true;
    }
    let sh = published_at.with_timezone(&chrono_tz::Asia::Shanghai);
    sh.hour() >= 15 && content_len >= 40 && l1.authority_tier >= AuthorityTier::T3
}

/// Deterministic PIT-safe 30-day similarity novelty check using `knowledge-platform`'s `news`
/// corpus (zero LLM cost). Downgrades high-similarity repeats (`<= 30d`, `rerank >= 2.5` or
/// `vector_similarity >= 0.86`) to `Reiteration (0.5x)` without zeroing.
pub fn apply_historical_novelty_check(
    profile: &mut NewsSignalProfile,
    similar_hits: &[SimilarNewsHit],
    published_at: DateTime<Utc>,
    raw_level: &str,
) {
    if profile.authority_tier < AuthorityTier::T3
        || profile.novelty == CatalystNovelty::FirstOrUpgrade
    {
        return;
    }
    let lookback_start = published_at - Duration::days(30);
    let min_gap = published_at - Duration::hours(18);
    let has_recent_repeat = similar_hits.iter().any(|h| {
        let in_window = h
            .published_at
            .is_some_and(|dt| dt >= lookback_start && dt <= min_gap);
        let high_sim = h.rerank_score.is_some_and(|s| s >= 2.5)
            || h.vector_similarity.is_some_and(|s| s >= 0.86);
        in_window && high_sim
    });
    if has_recent_repeat {
        profile.novelty = CatalystNovelty::Reiteration;
        let level = normalize_news_level(raw_level);
        let level_a_boost = if level == "A" && profile.authority_tier >= AuthorityTier::T3 {
            1.2
        } else {
            1.0
        };
        profile.base_weight =
            round6(profile.authority_tier.weight() * profile.novelty.multiplier() * level_a_boost);
        let suffix = "·近30日高相似重申";
        match profile.reason.as_mut() {
            Some(r) if !r.contains(suffix) => r.push_str(suffix),
            None => profile.reason = Some("近30日高相似重申".into()),
            _ => {}
        }
    }
}

/// Merge and validate an L2 structured extraction payload from `knowledge-platform`'s
/// `POST /v2/extract` with L1 safety invariants (never zero/negative, never promotes an
/// omnibus digest above `Digest`, preserves explicit clarification/regulatory badges).
pub fn merge_l2_signal_profile(
    l1: &NewsSignalProfile,
    l2_data: &Value,
    raw_level: &str,
    model_version: &str,
) -> Option<NewsSignalProfile> {
    let obj = l2_data.as_object()?;
    let parsed_tier = match obj.get("authority_tier")?.as_str()? {
        "T1" => AuthorityTier::T1,
        "T2" => AuthorityTier::T2,
        "T3" => AuthorityTier::T3,
        "T4" => AuthorityTier::T4,
        "Digest" => AuthorityTier::Digest,
        _ => return None,
    };
    let parsed_horizon = match obj.get("horizon")?.as_str()? {
        "pulse" => CatalystHorizon::Pulse,
        "structural" => CatalystHorizon::Structural,
        "mixed" => CatalystHorizon::Mixed,
        _ => return None,
    };
    let parsed_novelty = match obj.get("novelty")?.as_str()? {
        "first_or_upgrade" => CatalystNovelty::FirstOrUpgrade,
        "concrete_progress" => CatalystNovelty::ConcreteProgress,
        "reiteration" => CatalystNovelty::Reiteration,
        _ => return None,
    };
    let parsed_notice = match obj.get("notice_flag")?.as_str()? {
        "none" => NoticeFlag::None,
        "clarification" => NoticeFlag::Clarification,
        "regulatory_risk" => NoticeFlag::RegulatoryRisk,
        "external_headwind" => NoticeFlag::ExternalHeadwind,
        _ => return None,
    };
    let reason = obj
        .get("reason")
        .and_then(Value::as_str)
        .map(|s| s.trim().chars().take(64).collect::<String>())
        .filter(|s| !s.is_empty());

    // Guardrail 1: Omnibus digests never get promoted above Digest.
    let final_tier = if l1.authority_tier == AuthorityTier::Digest {
        AuthorityTier::Digest
    } else {
        parsed_tier
    };
    // Guardrail 2: Preserve explicit factual notice badges detected deterministically by L1.
    let final_notice = if parsed_notice.is_any() {
        parsed_notice
    } else {
        l1.notice_flag
    };
    // Guardrail 3: Clarifications / notices stay at T4 baseline (0.5), never zero or negative.
    let final_tier = if final_notice.is_any() && final_tier > AuthorityTier::T4 {
        AuthorityTier::T4
    } else {
        final_tier
    };

    let level = normalize_news_level(raw_level);
    let level_a_boost = if level == "A" && final_tier >= AuthorityTier::T3 {
        1.2
    } else {
        1.0
    };
    let base_weight = round6(final_tier.weight() * parsed_novelty.multiplier() * level_a_boost);

    Some(NewsSignalProfile {
        authority_tier: final_tier,
        horizon: parsed_horizon,
        novelty: parsed_novelty,
        notice_flag: final_notice,
        base_weight,
        provenance: SignalProvenance::LlmL2,
        rule_version: L2_EXTRACT_TASK_ID.into(),
        model_version: Some(model_version.trim().to_string()),
        matched_subject: l1.matched_subject.clone(),
        reason: reason.or_else(|| l1.reason.clone()),
    })
}
