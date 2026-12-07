//! M5 Post-Close Daily Snapshot & Shadow Parity domain contracts.
//! Strictly post-close, content-addressed, read-path verified without recomputing upstream models.
use super::{
    error::{DomainError, Result},
    policy::content_hash,
    time::{Mode, validate_timestamp},
};
use chrono::{DateTime, NaiveDate, Utc};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use uuid::Uuid;

pub const M5_SNAPSHOT_RULE_VERSION: &str = "m5-snapshot-v1";
pub const UNVALIDATED_DISCLOSURE: &str =
    "exploratory_unvalidated_research_output_not_investment_advice";

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SnapshotStatus {
    Published,
    Partial,
    Failed,
}

impl SnapshotStatus {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Published => "published",
            Self::Partial => "partial",
            Self::Failed => "failed",
        }
    }
    pub fn parse(value: &str) -> Result<Self> {
        match value {
            "published" => Ok(Self::Published),
            "partial" => Ok(Self::Partial),
            "failed" => Ok(Self::Failed),
            _ => Err(DomainError::invalid("status", "unknown snapshot status")),
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DataQuality {
    Unavailable,
    Degraded,
    Partial,
    Complete,
}

impl DataQuality {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Complete => "complete",
            Self::Partial => "partial",
            Self::Degraded => "degraded",
            Self::Unavailable => "unavailable",
        }
    }
    pub fn parse(value: &str) -> Result<Self> {
        match value {
            "complete" => Ok(Self::Complete),
            "partial" => Ok(Self::Partial),
            "degraded" => Ok(Self::Degraded),
            "unavailable" => Ok(Self::Unavailable),
            _ => Err(DomainError::invalid("data_quality", "unknown data quality")),
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct MarketSummary {
    pub trade_date: NaiveDate,
    pub as_of: DateTime<Utc>,
    pub mode: Mode,
    pub security_count: usize,
    pub anomaly_security_count: usize,
    pub candidate_group_count: usize,
    pub news_event_count: usize,
    pub active_theme_count: usize,
    pub state_distribution: BTreeMap<String, usize>,
    pub unvalidated_disclosure: String,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ThemeSummaryEntry {
    pub theme_id: String,
    pub episode_id: Option<String>,
    pub label: String,
    pub origin_kind: String,
    pub transition: Option<String>,
    pub state: Option<String>,
    pub state_status: Option<String>,
    pub member_count: usize,
    pub discovered_members: Vec<String>,
    pub core_members: Vec<String>,
    pub responsive_members: Vec<String>,
    pub breadth: Option<String>,
    pub activity: Option<String>,
    pub abnormal_return: Option<String>,
    pub concentration: Option<String>,
    pub evidence_run_id: Option<Uuid>,
    pub state_run_id: Option<Uuid>,
    pub member_run_id: Option<Uuid>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct SecurityPriceSnapshot {
    pub security_id: String,
    pub raw_close: Option<String>,
    pub adjusted_change: Option<String>,
    pub amount_cny: Option<String>,
    pub activity_status: String,
    pub residual_status: String,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct SecurityAttributionEntry {
    pub security_id: String,
    pub price: Option<SecurityPriceSnapshot>,
    pub themes: Vec<SecurityThemeLink>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct SecurityThemeLink {
    pub theme_id: String,
    pub episode_id: Option<String>,
    pub label: String,
    pub origin_kind: String,
    pub membership: String,
    pub state: Option<String>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct DailySnapshot {
    pub id: Uuid,
    pub trade_date: NaiveDate,
    pub as_of: DateTime<Utc>,
    pub mode: Mode,
    pub snapshot_version: i32,
    pub status: SnapshotStatus,
    pub data_quality: DataQuality,
    pub pipeline_job_id: Option<Uuid>,
    pub input_manifest_id: Option<Uuid>,
    pub report_id: Option<Uuid>,
    pub evidence_run_id: Option<Uuid>,
    pub episode_run_id: Option<Uuid>,
    pub state_run_ids: Vec<Uuid>,
    pub outcome_run_ids: Vec<Uuid>,
    pub market_summary: MarketSummary,
    pub themes_summary: Vec<ThemeSummaryEntry>,
    pub explanations_cache: BTreeMap<String, SecurityAttributionEntry>,
    pub roles_cache: BTreeMap<String, serde_json::Value>,
    pub quality_notes: Vec<String>,
    pub content_hash: String,
    pub sealed: bool,
    pub published_at: DateTime<Utc>,
}

impl DailySnapshot {
    pub fn compute_hash(&self) -> Result<String> {
        validate_timestamp(self.as_of, "as_of")?;
        #[derive(Serialize)]
        struct HashPayload<'a> {
            rule_version: &'static str,
            trade_date: NaiveDate,
            as_of: DateTime<Utc>,
            mode: Mode,
            snapshot_version: i32,
            status: SnapshotStatus,
            data_quality: DataQuality,
            input_manifest_id: Option<Uuid>,
            report_id: Option<Uuid>,
            evidence_run_id: Option<Uuid>,
            episode_run_id: Option<Uuid>,
            state_run_ids: &'a [Uuid],
            outcome_run_ids: &'a [Uuid],
            market_summary: &'a MarketSummary,
            themes_summary: &'a [ThemeSummaryEntry],
            explanations_cache: &'a BTreeMap<String, SecurityAttributionEntry>,
            roles_cache: &'a BTreeMap<String, serde_json::Value>,
            quality_notes: &'a [String],
        }
        content_hash(&HashPayload {
            rule_version: M5_SNAPSHOT_RULE_VERSION,
            trade_date: self.trade_date,
            as_of: self.as_of,
            mode: self.mode,
            snapshot_version: self.snapshot_version,
            status: self.status,
            data_quality: self.data_quality,
            input_manifest_id: self.input_manifest_id,
            report_id: self.report_id,
            evidence_run_id: self.evidence_run_id,
            episode_run_id: self.episode_run_id,
            state_run_ids: &self.state_run_ids,
            outcome_run_ids: &self.outcome_run_ids,
            market_summary: &self.market_summary,
            themes_summary: &self.themes_summary,
            explanations_cache: &self.explanations_cache,
            roles_cache: &self.roles_cache,
            quality_notes: &self.quality_notes,
        })
    }

    pub fn verify_hash(&self) -> Result<()> {
        let expected = self.compute_hash()?;
        if self.content_hash != expected {
            return Err(DomainError::new(
                "invariant_violation",
                "daily_snapshot.content_hash",
                "stored daily_snapshot content_hash mismatch",
            ));
        }
        Ok(())
    }

    /// Look up the latest observed raw_close for a security inside the snapshot cache.
    pub fn security_price(&self, security_id: &str) -> Option<&SecurityPriceSnapshot> {
        self.explanations_cache
            .get(security_id)
            .and_then(|entry| entry.price.as_ref())
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct PublishSnapshotRequest {
    pub trade_date: NaiveDate,
    #[serde(default = "default_mode")]
    pub mode: Mode,
    pub as_of: Option<DateTime<Utc>>,
    pub report_id: Option<Uuid>,
    pub evidence_run_id: Option<Uuid>,
    pub episode_run_id: Option<Uuid>,
    pub state_run_ids: Option<Vec<Uuid>>,
    pub outcome_run_ids: Option<Vec<Uuid>>,
    pub pipeline_job_id: Option<Uuid>,
}

fn default_mode() -> Mode {
    Mode::Exploratory
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ParityStatus {
    ExactMatch,
    MinorDiff,
    Mismatch,
    Unverified,
}

impl ParityStatus {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::ExactMatch => "exact_match",
            Self::MinorDiff => "minor_diff",
            Self::Mismatch => "mismatch",
            Self::Unverified => "unverified",
        }
    }
    pub fn parse(value: &str) -> Result<Self> {
        match value {
            "exact_match" => Ok(Self::ExactMatch),
            "minor_diff" => Ok(Self::MinorDiff),
            "mismatch" => Ok(Self::Mismatch),
            "unverified" => Ok(Self::Unverified),
            _ => Err(DomainError::invalid(
                "parity_status",
                "unknown parity status",
            )),
        }
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct ShadowObservation {
    pub id: Uuid,
    pub trade_date: NaiveDate,
    pub snapshot_id: Uuid,
    pub replay_snapshot_id: Option<Uuid>,
    pub parity_status: ParityStatus,
    pub diff_summary: serde_json::Value,
    pub matured_outcomes_checked: i32,
    pub notes: String,
    pub recorded_at: DateTime<Utc>,
}

/// Compare a live/post-close snapshot against a replay snapshot deterministically.
pub fn compare_snapshots(
    live: &DailySnapshot,
    replay: &DailySnapshot,
) -> (ParityStatus, serde_json::Value) {
    if live.content_hash == replay.content_hash {
        return (
            ParityStatus::ExactMatch,
            serde_json::json!({
                "hash_match": true,
                "live_hash": live.content_hash,
                "replay_hash": replay.content_hash,
                "differences": [],
            }),
        );
    }
    let mut structural_diffs = Vec::new();
    let mut minor_diffs = Vec::new();

    if live.trade_date != replay.trade_date {
        structural_diffs.push("trade_date".to_string());
    }
    if live.mode != replay.mode {
        structural_diffs.push("mode".to_string());
    }
    if live.data_quality != replay.data_quality {
        structural_diffs.push("data_quality".to_string());
    }
    if live.market_summary.security_count != replay.market_summary.security_count
        || live.market_summary.active_theme_count != replay.market_summary.active_theme_count
        || live.market_summary.state_distribution != replay.market_summary.state_distribution
    {
        structural_diffs.push("market_summary".to_string());
    }
    let live_themes: BTreeMap<&str, &ThemeSummaryEntry> = live
        .themes_summary
        .iter()
        .map(|t| (t.theme_id.as_str(), t))
        .collect();
    let replay_themes: BTreeMap<&str, &ThemeSummaryEntry> = replay
        .themes_summary
        .iter()
        .map(|t| (t.theme_id.as_str(), t))
        .collect();
    if live_themes.keys().collect::<Vec<_>>() != replay_themes.keys().collect::<Vec<_>>() {
        structural_diffs.push("theme_ids".to_string());
    } else {
        for (id, lt) in &live_themes {
            let rt = replay_themes[id];
            if lt.state != rt.state
                || lt.core_members != rt.core_members
                || lt.responsive_members != rt.responsive_members
            {
                structural_diffs.push(format!("theme:{id}:state_or_members"));
            } else if *lt != rt {
                minor_diffs.push(format!("theme:{id}:metadata"));
            }
        }
    }
    if live.quality_notes != replay.quality_notes {
        minor_diffs.push("quality_notes".to_string());
    }
    if live.as_of != replay.as_of {
        minor_diffs.push("as_of".to_string());
    }

    let status = if !structural_diffs.is_empty() {
        ParityStatus::Mismatch
    } else if !minor_diffs.is_empty() {
        ParityStatus::MinorDiff
    } else {
        ParityStatus::ExactMatch
    };
    (
        status,
        serde_json::json!({
            "hash_match": false,
            "live_hash": live.content_hash,
            "replay_hash": replay.content_hash,
            "structural_diffs": structural_diffs,
            "minor_diffs": minor_diffs,
        }),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample_snapshot(trade_date: &str, active_themes: usize) -> DailySnapshot {
        let date: NaiveDate = trade_date.parse().unwrap();
        let as_of: DateTime<Utc> = format!("{trade_date}T08:00:00Z").parse().unwrap();
        let mut snap = DailySnapshot {
            id: Uuid::from_u128(1),
            trade_date: date,
            as_of,
            mode: Mode::Exploratory,
            snapshot_version: 1,
            status: SnapshotStatus::Published,
            data_quality: DataQuality::Complete,
            pipeline_job_id: None,
            input_manifest_id: None,
            report_id: None,
            evidence_run_id: None,
            episode_run_id: None,
            state_run_ids: vec![],
            outcome_run_ids: vec![],
            market_summary: MarketSummary {
                trade_date: date,
                as_of,
                mode: Mode::Exploratory,
                security_count: 100,
                anomaly_security_count: 5,
                candidate_group_count: 2,
                news_event_count: 4,
                active_theme_count: active_themes,
                state_distribution: BTreeMap::from([("emerging".into(), active_themes)]),
                unvalidated_disclosure: UNVALIDATED_DISCLOSURE.into(),
            },
            themes_summary: vec![],
            explanations_cache: BTreeMap::new(),
            roles_cache: BTreeMap::new(),
            quality_notes: vec![],
            content_hash: String::new(),
            sealed: true,
            published_at: as_of,
        };
        snap.content_hash = snap.compute_hash().unwrap();
        snap
    }

    #[test]
    fn snapshot_hash_verifies_and_detects_tampering() {
        let mut snap = sample_snapshot("2026-10-08", 2);
        snap.verify_hash().unwrap();
        snap.market_summary.active_theme_count = 3;
        assert!(snap.verify_hash().is_err());
    }

    #[test]
    fn compare_snapshots_distinguishes_exact_minor_and_mismatch() {
        let a = sample_snapshot("2026-10-08", 2);
        let b = a.clone();
        assert_eq!(compare_snapshots(&a, &b).0, ParityStatus::ExactMatch);

        let mut minor = a.clone();
        minor.quality_notes.push("replay_note".into());
        minor.content_hash = minor.compute_hash().unwrap();
        assert_eq!(compare_snapshots(&a, &minor).0, ParityStatus::MinorDiff);

        let mut bad = a.clone();
        bad.market_summary.active_theme_count = 5;
        bad.content_hash = bad.compute_hash().unwrap();
        assert_eq!(compare_snapshots(&a, &bad).0, ParityStatus::Mismatch);
    }
}
