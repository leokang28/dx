//! P1-3 Emerging Dark-Line Detector ("未归类强势股暗线萌芽发现器").
mod detector;
mod extract;
mod lexicon;
#[cfg(test)]
mod tests;

pub use detector::detect_emerging_dark_lines;

use serde::{Deserialize, Serialize};

fn is_false(v: &bool) -> bool {
    !*v
}

pub(super) fn round6(v: f64) -> f64 {
    if !v.is_finite() {
        0.0
    } else {
        let r = (v * 1_000_000.0).round() / 1_000_000.0;
        if r == 0.0 { 0.0 } else { r }
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct EmergingClueStock {
    pub security_id: String,
    pub security_name: String,
    pub daily_ret: Option<f64>,
    pub streak_days: usize,
    pub is_limit_up: bool,
    #[serde(default, skip_serializing_if = "is_false")]
    pub is_one_word: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub first_seal_time: Option<String>,
    pub amount_yi: f64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub turnover_pct: Option<f64>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct EmergingDarkLineClue {
    pub clue_phrase: String,
    /// `"news_co_mention"` | `"niche_concept"` | `"assoc_desc"`
    pub clue_source: String,
    pub stock_count: usize,
    pub limit_up_count: usize,
    pub max_streak: usize,
    pub one_word_count: usize,
    pub total_amount_yi: f64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub earliest_seal_time: Option<String>,
    /// Tradeable non-one-word turnover strong stocks inside this emerging thread.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub actionable_candidates: Vec<String>,
    pub sample_evidence: String,
    pub stocks: Vec<EmergingClueStock>,
}

pub struct DarkLineCandidate {
    pub stock: EmergingClueStock,
    pub niche_concepts: Vec<String>,
    pub news_titles: Vec<String>,
    pub assoc_descs: Vec<String>,
}
