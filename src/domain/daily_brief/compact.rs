//! Compact summary DTO (`CompactDailyBriefSummary`, < 20 KiB) for Open API, MCP, and notifications,
//! plus `boards_by_code` deduplicated envelope (`NormalizedBriefEnvelope`) per RFC-0009 §3.
use super::*;
use chrono::NaiveDate;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

pub const COMPACT_BRIEF_SCHEMA_VERSION: &str = "dx-brief-compact-v1";
pub const NORMALIZED_BRIEF_SCHEMA_VERSION: &str = "dx-brief-normalized-v1";

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct CompactMarketPulse {
    pub up_count: usize,
    pub down_count: usize,
    pub limit_up_count: usize,
    pub limit_down_count: usize,
    pub total_amount_billion_cny: f64,
    pub equal_weight_mean_ret: Option<f64>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct CompactMacroLights {
    pub volume_label: String,
    pub emotion_label: String,
    pub mainline_label: String,
    pub charter_tier: String,
    pub position_cap_pct: u8,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct CompactMainlineItem {
    pub rank: usize,
    pub board_code: String,
    pub board_name: String,
    pub heat_score: f64,
    pub board_ret: Option<f64>,
    pub limit_up_count: usize,
    pub amount_billion_cny: f64,
    pub trap_verdict: String,
    pub leaders: Vec<String>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct CompactWatchItem {
    pub security_id: String,
    pub security_name: String,
    pub board_name: String,
    pub slot_kind: String,
    pub slot_label: String,
    pub streak_days: usize,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub first_seal_time: Option<String>,
    pub watch_note: String,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct CompactEmergingClue {
    pub clue_phrase: String,
    pub clue_source: String,
    pub stock_count: usize,
    pub limit_up_count: usize,
    pub actionable_candidates: Vec<String>,
}

/// High-density compact summary contract (< 20 KiB plain, < 6 KiB gzip) per RFC-0009 §3.2.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct CompactDailyBriefSummary {
    pub schema_version: String,
    pub report_date: NaiveDate,
    pub market_session_date: NaiveDate,
    pub as_of_shanghai: String,
    pub content_hash: String,
    pub market_pulse: CompactMarketPulse,
    pub macro_lights: CompactMacroLights,
    pub sentiment_stage: String,
    pub max_limit_up_streak: usize,
    pub top_mainlines: Vec<CompactMainlineItem>,
    pub next_day_watchlist: Vec<CompactWatchItem>,
    pub emerging_clues: Vec<CompactEmergingClue>,
    pub disclosures: Vec<String>,
}

pub fn build_compact_daily_brief_summary(
    brief: &DailyLinkageBrief,
    macro_lights: &MacroLights,
    watchlist: &[NextDayWatchItem],
) -> CompactDailyBriefSummary {
    build_compact_daily_brief_summary_with_policy(
        brief,
        macro_lights,
        watchlist,
        &crate::domain::policy_config::DxPolicyConfig::default(),
    )
}

pub fn build_compact_daily_brief_summary_with_policy(
    brief: &DailyLinkageBrief,
    macro_lights: &MacroLights,
    watchlist: &[NextDayWatchItem],
    policy: &crate::domain::policy_config::DxPolicyConfig,
) -> CompactDailyBriefSummary {
    let guidance = evaluate_charter_position_tier_with_policy(brief, Some(macro_lights), policy);
    let sentiment_stage = brief
        .sentiment
        .as_ref()
        .map(|s| s.sentiment_stage.clone())
        .unwrap_or_else(|| "未知".into());
    let max_limit_up_streak = brief
        .sentiment
        .as_ref()
        .map(|s| s.max_limit_up_streak)
        .unwrap_or(0);

    let top_mainlines: Vec<CompactMainlineItem> = brief
        .top_hot_concepts
        .iter()
        .take(8)
        .enumerate()
        .map(|(idx, b)| {
            let leaders: Vec<String> = b
                .top_stocks
                .iter()
                .take(3)
                .map(|s| {
                    let streak = s
                        .streak_days
                        .filter(|&d| d > 0)
                        .map(|d| format!("({d}板)"))
                        .unwrap_or_default();
                    format!("{} {}{}", s.security_id, s.security_name, streak)
                })
                .collect();
            CompactMainlineItem {
                rank: if b.rank > 0 { b.rank } else { idx + 1 },
                board_code: b.board_code.clone(),
                board_name: b.board_name.clone(),
                heat_score: b
                    .heat
                    .as_ref()
                    .map(|h| round6(h.composite_score))
                    .unwrap_or(0.0),
                board_ret: round_opt(b.board_ret),
                limit_up_count: b.limit_up_count,
                amount_billion_cny: round6(b.board_amount_billion_cny),
                trap_verdict: b
                    .trap
                    .as_ref()
                    .map(|t| t.verdict.clone())
                    .unwrap_or_else(|| "clean".into()),
                leaders,
            }
        })
        .collect();

    let next_day_watchlist: Vec<CompactWatchItem> = watchlist
        .iter()
        .take(12)
        .map(|w| CompactWatchItem {
            security_id: w.security_id.clone(),
            security_name: w.security_name.clone(),
            board_name: w.board_name.clone(),
            slot_kind: w.slot_kind.to_string(),
            slot_label: w.slot_label.to_string(),
            streak_days: w.streak_days,
            first_seal_time: w.first_seal_time.clone(),
            watch_note: w.watch_note.chars().take(120).collect(),
        })
        .collect();

    let emerging_clues: Vec<CompactEmergingClue> = brief
        .emerging_clues
        .iter()
        .take(8)
        .map(|c| CompactEmergingClue {
            clue_phrase: c.clue_phrase.clone(),
            clue_source: c.clue_source.clone(),
            stock_count: c.stock_count,
            limit_up_count: c.limit_up_count,
            actionable_candidates: c.actionable_candidates.iter().take(4).cloned().collect(),
        })
        .collect();

    let disclosures: Vec<String> = brief
        .disclosures
        .iter()
        .take(6)
        .map(|d| d.chars().take(160).collect())
        .collect();

    CompactDailyBriefSummary {
        schema_version: COMPACT_BRIEF_SCHEMA_VERSION.to_string(),
        report_date: brief.report_date,
        market_session_date: brief.market_session_date,
        as_of_shanghai: brief.as_of_shanghai.clone(),
        content_hash: brief.content_hash.clone(),
        market_pulse: CompactMarketPulse {
            up_count: brief.market_pulse.up_count,
            down_count: brief.market_pulse.down_count,
            limit_up_count: brief.market_pulse.limit_up_approx_count,
            limit_down_count: brief.market_pulse.limit_down_approx_count,
            total_amount_billion_cny: round6(brief.market_pulse.total_amount_billion_cny),
            equal_weight_mean_ret: round_opt(brief.market_pulse.equal_weight_mean_ret),
        },
        macro_lights: CompactMacroLights {
            volume_label: macro_lights.volume.label.to_string(),
            emotion_label: macro_lights.emotion.label.to_string(),
            mainline_label: macro_lights.mainline.label.to_string(),
            charter_tier: guidance.label.to_string(),
            position_cap_pct: guidance.max_position_pct,
        },
        sentiment_stage,
        max_limit_up_streak,
        top_mainlines,
        next_day_watchlist,
        emerging_clues,
        disclosures,
    }
}

/// Deduplicated brief envelope storing each `BoardLinkageSnapshot` exactly once in
/// `boards_by_code` and referencing ordered `board_code` arrays for all board lists (RFC-0009 §3.1).
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct NormalizedBriefEnvelope {
    pub envelope_version: String,
    pub version: String,
    pub report_date: NaiveDate,
    pub market_session_date: NaiveDate,
    pub is_trading_day: bool,
    pub as_of: DateTime<Utc>,
    pub as_of_shanghai: String,
    pub total_news_scanned: usize,
    pub daytime_news_total: usize,
    pub evening_news_total: usize,
    pub market_pulse: MarketPulse,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sentiment: Option<MarketSentiment>,
    pub quadrants: LinkageQuadrants,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub mainline_families: Vec<MainlineFamily>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub emerging_clues: Vec<crate::domain::darkline::EmergingDarkLineClue>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub concept_catalog_updated_at: Option<DateTime<Utc>>,
    pub boards_by_code: BTreeMap<String, BoardLinkageSnapshot>,
    pub top_hot_codes: Vec<String>,
    pub top_strong_codes: Vec<String>,
    pub top_weak_codes: Vec<String>,
    pub all_sw_industry_codes: Vec<String>,
    pub evening_buzz_codes: Vec<String>,
    pub silent_news_codes: Vec<String>,
    pub summary_bullets: Vec<String>,
    pub disclosures: Vec<String>,
    pub content_hash: String,
}

impl NormalizedBriefEnvelope {
    pub fn from_brief(brief: &DailyLinkageBrief) -> Self {
        let mut boards_by_code: BTreeMap<String, BoardLinkageSnapshot> = BTreeMap::new();
        let mut intern = |list: &[BoardLinkageSnapshot]| -> Vec<String> {
            let mut codes = Vec::with_capacity(list.len());
            for b in list {
                boards_by_code
                    .entry(b.board_code.clone())
                    .or_insert_with(|| b.clone());
                codes.push(b.board_code.clone());
            }
            codes
        };

        let top_hot_codes = intern(&brief.top_hot_concepts);
        let top_strong_codes = intern(&brief.top_strong_concepts);
        let top_weak_codes = intern(&brief.top_weak_concepts);
        let all_sw_industry_codes = intern(&brief.all_sw_industries);
        let evening_buzz_codes = intern(&brief.evening_buzz_concepts);
        let silent_news_codes = intern(&brief.silent_news_concepts);

        Self {
            envelope_version: NORMALIZED_BRIEF_SCHEMA_VERSION.to_string(),
            version: brief.version.clone(),
            report_date: brief.report_date,
            market_session_date: brief.market_session_date,
            is_trading_day: brief.is_trading_day,
            as_of: brief.as_of,
            as_of_shanghai: brief.as_of_shanghai.clone(),
            total_news_scanned: brief.total_news_scanned,
            daytime_news_total: brief.daytime_news_total,
            evening_news_total: brief.evening_news_total,
            market_pulse: brief.market_pulse.clone(),
            sentiment: brief.sentiment.clone(),
            quadrants: brief.quadrants.clone(),
            mainline_families: brief.mainline_families.clone(),
            emerging_clues: brief.emerging_clues.clone(),
            concept_catalog_updated_at: brief.concept_catalog_updated_at,
            boards_by_code,
            top_hot_codes,
            top_strong_codes,
            top_weak_codes,
            all_sw_industry_codes,
            evening_buzz_codes,
            silent_news_codes,
            summary_bullets: brief.summary_bullets.clone(),
            disclosures: brief.disclosures.clone(),
            content_hash: brief.content_hash.clone(),
        }
    }

    pub fn into_brief(self) -> DailyLinkageBrief {
        let resolve = |codes: &[String], map: &BTreeMap<String, BoardLinkageSnapshot>| {
            codes
                .iter()
                .enumerate()
                .filter_map(|(idx, code)| {
                    let mut b = map.get(code)?.clone();
                    b.rank = idx + 1;
                    Some(b)
                })
                .collect::<Vec<_>>()
        };

        let top_hot_concepts = resolve(&self.top_hot_codes, &self.boards_by_code);
        let top_strong_concepts = resolve(&self.top_strong_codes, &self.boards_by_code);
        let top_weak_concepts = resolve(&self.top_weak_codes, &self.boards_by_code);
        let all_sw_industries = resolve(&self.all_sw_industry_codes, &self.boards_by_code);
        let evening_buzz_concepts = resolve(&self.evening_buzz_codes, &self.boards_by_code);
        let silent_news_concepts = resolve(&self.silent_news_codes, &self.boards_by_code);

        DailyLinkageBrief {
            version: self.version,
            report_date: self.report_date,
            market_session_date: self.market_session_date,
            is_trading_day: self.is_trading_day,
            as_of: self.as_of,
            as_of_shanghai: self.as_of_shanghai,
            total_news_scanned: self.total_news_scanned,
            daytime_news_total: self.daytime_news_total,
            evening_news_total: self.evening_news_total,
            market_pulse: self.market_pulse,
            sentiment: self.sentiment,
            quadrants: self.quadrants,
            mainline_families: self.mainline_families,
            emerging_clues: self.emerging_clues,
            concept_catalog_updated_at: self.concept_catalog_updated_at,
            top_hot_concepts,
            top_strong_concepts,
            top_weak_concepts,
            all_sw_industries,
            evening_buzz_concepts,
            silent_news_concepts,
            summary_bullets: self.summary_bullets,
            disclosures: self.disclosures,
            content_hash: self.content_hash,
        }
    }
}

/// Transparently decode either a legacy flat `DailyLinkageBrief` JSON blob OR a deduplicated
/// `NormalizedBriefEnvelope` (`boards_by_code`, RFC-0009 §3.1) into `DailyLinkageBrief`.
pub fn decode_stored_brief_json(
    val: serde_json::Value,
) -> std::result::Result<DailyLinkageBrief, serde_json::Error> {
    if val.get("boards_by_code").is_some() {
        let env: NormalizedBriefEnvelope = serde_json::from_value(val)?;
        Ok(env.into_brief())
    } else {
        serde_json::from_value(val)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::domain::market_catalog::SectorTrack;

    fn sample_board(code: &str, name: &str, rank: usize) -> BoardLinkageSnapshot {
        let stocks: Vec<BoardStockRankRow> = (1..=8)
            .map(|i| BoardStockRankRow {
                rank: i,
                security_id: format!("0000{i:02}.SZ"),
                security_name: format!("样本股{i}"),
                is_core: i <= 3,
                close: 18.5 + i as f64,
                daily_ret: Some(0.0998),
                excess_ret: Some(0.085),
                ret_3d: Some(0.22),
                ret_5d: Some(0.31),
                amount_billion_cny: 24.5,
                amount_ratio_20d: Some(2.4),
                is_limit_up_approx: i <= 4,
                news_mentioned_today: true,
                assoc_desc: "核心算力产业链配套业务说明文本用于验证归一化去重体积缩减".into(),
                news_relevance_score: Some(0.88),
                matched_news_title: Some("算力基础设施高质量发展行动计划正式印发".into()),
                streak_days: Some(if i == 1 { 3 } else { 1 }),
                is_one_word: false,
                touched_limit_up_broken: false,
                anomaly_10d_dev: Some(0.35),
                anomaly_30d_dev: Some(0.45),
                anomaly_next_headroom: Some(0.65),
                anomaly_status: Some("safe".into()),
                float_cap_yi: Some(120.0),
                turnover_pct: Some(12.5),
                amount_vs_prev: Some(1.6),
                role_tag: Some("龙头".into()),
                turnover_health: Some("良性换手".into()),
                first_seal_time: Some("09:38".into()),
                last_seal_time: Some("09:38".into()),
                open_board_count: Some(0),
                late_session_amt_ratio: Some(0.08),
                intraday_rebound_amp: Some(0.02),
                vwap_support_ratio: Some(0.95),
                underwater_time_ratio: Some(0.02),
                seal_quality: Some("early_iron".into()),
                carrier_note: Some("早盘核心换手".into()),
                primary_theme: Some(name.into()),
                primary_theme_code: Some(code.into()),
                co_themes: vec![],
                theme_evidence: Some("news_peer".into()),
                theme_evidence_detail: Some("同题材共振".into()),
            })
            .collect();

        BoardLinkageSnapshot {
            rank,
            track: SectorTrack::ClsConcept,
            board_code: code.into(),
            board_name: name.into(),
            linkage_type: "news_and_price_resonance".into(),
            traded_members: 28,
            up_count: 24,
            up_ratio: Some(0.857),
            limit_up_count: 5,
            strong_5pct_count: 11,
            board_ret: Some(0.045),
            excess_ret: Some(0.038),
            pre_ret_3d: Some(0.06),
            pre_ret_5d: Some(0.09),
            board_amount_billion_cny: 320.5,
            board_amount_ratio_20d: Some(1.9),
            front_run_risk: false,
            daytime_news_count: 4,
            daytime_b_count: 2,
            evening_news_count: 3,
            evening_b_count: 2,
            daytime_catalyst_weight: Some(2.6),
            evening_catalyst_weight: Some(2.1),
            policy_backing_score: Some(1.8),
            policy_backing_label: Some("T2部委政策加持".into()),
            top_authority_tier: None,
            clarification_count: 0,
            notice_risk_count: 0,
            heat: Some(BoardHeatBreakdown {
                composite_score: 88.5,
                deviation_score: 90.0,
                capital_score: 87.0,
                leader_score: 92.0,
                resilience_score: 84.0,
                catalyst_score: 86.0,
                weighted_board_ret: Some(0.046),
                weighted_excess_ret: Some(0.039),
                excess_ret_5d: Some(0.08),
                down_day_alpha_5d: Some(0.02),
                amount_ratio_3d_avg: Some(1.8),
                market_amount_share: 0.042,
                active_big_cap_count: 3,
                top3_ret_5d: Some(0.28),
                high_20d_amt_ratio: Some(0.45),
                core_close_pos: Some(0.92),
                high_pos_support_ratio: Some(0.75),
                big_loss_amt_ratio: 0.01,
                catalyst_weighted_raw: Some(3.2),
                policy_backing_score: Some(1.8),
            }),
            trap: None,
            capacity_tier: Some("core_mainline".into()),
            ignition_leaders: vec!["000001.SZ 样本股1 (09:38)".into()],
            top_stocks: stocks,
            weak_stocks: vec![],
            latest_news: vec![],
        }
    }

    fn sample_brief() -> DailyLinkageBrief {
        let b1 = sample_board("cls82534", "华为昇腾", 1);
        let b2 = sample_board("cls82452", "CPO", 2);
        let b3 = sample_board("cls82999", "商业航天", 3);
        let d = NaiveDate::from_ymd_opt(2026, 12, 23).unwrap();
        let mut brief = DailyLinkageBrief {
            version: DAILY_BRIEF_VERSION.into(),
            report_date: d,
            market_session_date: d,
            is_trading_day: true,
            as_of: Utc::now(),
            as_of_shanghai: "2026-12-23 21:00:00".into(),
            total_news_scanned: 120,
            daytime_news_total: 80,
            evening_news_total: 40,
            market_pulse: MarketPulse {
                traded_stocks: 5100,
                up_count: 3400,
                down_count: 1500,
                flat_count: 200,
                limit_up_approx_count: 72,
                limit_down_approx_count: 6,
                strong_5pct_count: 210,
                weak_5pct_count: 45,
                equal_weight_mean_ret: Some(0.0112),
                median_ret: Some(0.0085),
                total_amount_billion_cny: 1620.5,
                major_indices: vec![],
            },
            sentiment: None,
            quadrants: LinkageQuadrants {
                resonance_leaders: vec![],
                pure_capital_movers: vec![],
                news_silent_or_fade: vec![],
                evening_watch: vec![],
            },
            mainline_families: vec![],
            emerging_clues: vec![],
            concept_catalog_updated_at: None,
            // Same 3 boards appear across hot, strong, evening, and silent lists (classic 4x nesting).
            top_hot_concepts: vec![b1.clone(), b2.clone(), b3.clone()],
            top_strong_concepts: vec![b1.clone(), b2.clone(), b3.clone()],
            top_weak_concepts: vec![],
            all_sw_industries: vec![],
            evening_buzz_concepts: vec![b1.clone(), b2.clone(), b3.clone()],
            silent_news_concepts: vec![b1, b2, b3],
            summary_bullets: vec!["主线明确".into()],
            disclosures: vec!["盘后统计".into()],
            content_hash: String::new(),
        };
        brief.content_hash = compute_brief_hash(&brief).unwrap();
        brief
    }

    #[test]
    fn normalized_brief_envelope_roundtrips_and_shrinks_overlapping_boards_by_over_40_percent() {
        let brief = sample_brief();
        let raw_bytes = serde_json::to_vec(&brief).unwrap();

        let env = NormalizedBriefEnvelope::from_brief(&brief);
        assert_eq!(env.boards_by_code.len(), 3);
        assert_eq!(env.top_hot_codes, vec!["cls82534", "cls82452", "cls82999"]);
        let norm_bytes = serde_json::to_vec(&env).unwrap();

        let savings_ratio = 1.0 - (norm_bytes.len() as f64 / raw_bytes.len() as f64);
        assert!(
            savings_ratio >= 0.40,
            "expected >=40% size reduction on overlapping lists, got {:.1}% (raw={}, norm={})",
            savings_ratio * 100.0,
            raw_bytes.len(),
            norm_bytes.len()
        );

        let restored = env.into_brief();
        assert_eq!(restored.top_hot_concepts.len(), 3);
        assert_eq!(restored.top_strong_concepts.len(), 3);
        assert_eq!(restored.evening_buzz_concepts.len(), 3);
        assert_eq!(restored.silent_news_concepts.len(), 3);
        assert_eq!(compute_brief_hash(&restored).unwrap(), brief.content_hash);
    }

    #[test]
    fn compact_daily_brief_summary_fits_under_20_kib_budget() {
        let brief = sample_brief();
        let lights = evaluate_macro_lights(&brief, &[]);
        let wl = build_next_day_watchlist_with_lights(&brief, Some(&lights));
        let compact = build_compact_daily_brief_summary(&brief, &lights, &wl);

        assert_eq!(compact.schema_version, COMPACT_BRIEF_SCHEMA_VERSION);
        assert_eq!(compact.top_mainlines.len(), 3);
        let bytes = serde_json::to_vec(&compact).unwrap();
        assert!(
            bytes.len() < 20 * 1024,
            "compact summary exceeded 20 KiB budget: {} bytes",
            bytes.len()
        );
    }
}
