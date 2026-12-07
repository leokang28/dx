//! Verified original report material, reused by member and state input readers.
use crate::domain::{
    daily_report::CandidateReport, market_features::SecurityFeature,
    market_result::MarketRunRequest,
};
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ResearchMarketReport {
    pub report: CandidateReport,
    /// Original coordinates, including the original numerical environment.
    pub market_request: MarketRunRequest,
    pub market_material_hash: String,
    pub latest_received_at: DateTime<Utc>,
    pub complete_market_scope: bool,
    /// All market feature rows, not just membership participants.
    pub feature_hashes: Vec<(String, String)>,
    /// The complete requested union for this report; absence is explicit below.
    pub selected_securities: Vec<String>,
    pub missing_securities: Vec<String>,
    pub features: Vec<SecurityFeature>,
}
