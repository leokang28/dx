use serde::{Deserialize, Serialize};

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum QualityState {
    Complete,
    Partial,
    Insufficient,
    Unknown,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct MarketQuality {
    pub interval_exclusions: u32,
    pub status: QualityState,
    pub covered: u32,
    pub expected: Option<u32>,
    pub universe_size: Option<u32>,
    pub suspended: Vec<String>,
    pub inactive: Vec<String>,
    pub missing: Vec<String>,
    pub unknown_status: Vec<String>,
    pub reasons: Vec<String>,
    pub policy_version: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CollectionState {
    Collected,
    Empty,
    Partial,
    Failed,
    NotCollected,
}
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct NewsSourceQuality {
    pub source: String,
    pub collection: CollectionState,
    pub accepted: i32,
    pub duplicate: i32,
    pub quarantined: i32,
}
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct NewsQuality {
    pub status: QualityState,
    pub sources: Vec<NewsSourceQuality>,
    pub eligible_records: u32,
    pub missing_first_seen: u32,
    pub mode_ineligible: u32,
    pub title_only: u32,
    pub reasons: Vec<String>,
    pub policy_version: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct QualityReport {
    pub status: QualityState,
    pub research_blocked: bool,
    pub reasons: Vec<String>,
    pub policy_version: Option<String>,
    pub market: MarketQuality,
    pub news: NewsQuality,
    pub provenance: super::record::Provenance,
}
