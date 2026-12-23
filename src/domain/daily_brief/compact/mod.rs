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
mod tests;
