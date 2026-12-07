//! Lightweight M4 Purged Chronological Splits, Post-Split-Only Embargo,
//! and Non-Overlapping Calendar-Block Dependency Grouping.
//! Fixes v1's transitive union-find collapse and never trims Train start.
use super::{
    error::{DomainError, Result},
    time::{Mode, validate_timestamp},
};
use chrono::{DateTime, Duration, Utc};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};

pub const M4_RULE_VERSION: &str = "m4-lightweight-v2";

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SplitKind {
    Train,
    Tune,
    Calibration,
    Test,
    Purged,
    Embargoed,
}

impl SplitKind {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Train => "train",
            Self::Tune => "tune",
            Self::Calibration => "calibration",
            Self::Test => "test",
            Self::Purged => "purged",
            Self::Embargoed => "embargoed",
        }
    }
    pub fn parse(value: &str) -> Result<Self> {
        match value {
            "train" => Ok(Self::Train),
            "tune" => Ok(Self::Tune),
            "calibration" => Ok(Self::Calibration),
            "test" => Ok(Self::Test),
            "purged" => Ok(Self::Purged),
            "embargoed" => Ok(Self::Embargoed),
            _ => Err(DomainError::invalid("split", "unknown split kind")),
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
pub enum BaselineId {
    B0,
    B1,
    B2,
    B3,
    B4,
    B5,
    B6,
}

impl BaselineId {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::B0 => "B0",
            Self::B1 => "B1",
            Self::B2 => "B2",
            Self::B3 => "B3",
            Self::B4 => "B4",
            Self::B5 => "B5",
            Self::B6 => "B6",
        }
    }
    pub fn parse(value: &str) -> Result<Self> {
        match value {
            "B0" => Ok(Self::B0),
            "B1" => Ok(Self::B1),
            "B2" => Ok(Self::B2),
            "B3" => Ok(Self::B3),
            "B4" => Ok(Self::B4),
            "B5" => Ok(Self::B5),
            "B6" => Ok(Self::B6),
            _ => Err(DomainError::invalid("baseline", "unknown baseline id")),
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TargetKindM4 {
    Binary,
    Continuous,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct TargetSpec {
    pub key: String,
    pub kind: TargetKindM4,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct SplitProtocol {
    pub train_end: DateTime<Utc>,
    pub tune_end: DateTime<Utc>,
    pub cal_end: DateTime<Utc>,
    /// Post-split-only embargo duration in calendar days (never trims Train start).
    #[serde(default = "default_embargo_days")]
    pub embargo_days: i64,
    /// Non-overlapping calendar block size in days for cluster dependency grouping.
    #[serde(default = "default_block_days")]
    pub block_days: i64,
    #[serde(default = "default_bootstrap_replicates")]
    pub bootstrap_replicates: usize,
    #[serde(default = "default_seed")]
    pub seed: u64,
    #[serde(default = "default_min_split_samples")]
    pub min_split_samples: usize,
    #[serde(default = "default_min_clusters")]
    pub min_clusters: usize,
    #[serde(default = "default_lambdas")]
    pub lambda_grid: Vec<f64>,
    pub targets: Vec<TargetSpec>,
    /// Feature columns for each baseline B1..B6 (B0 is always intercept-only constant).
    #[serde(default)]
    pub baseline_features: BTreeMap<BaselineId, Vec<String>>,
}

fn default_embargo_days() -> i64 {
    2
}
fn default_block_days() -> i64 {
    5
}
fn default_bootstrap_replicates() -> usize {
    1024
}
fn default_seed() -> u64 {
    20261118
}
fn default_min_split_samples() -> usize {
    10
}
fn default_min_clusters() -> usize {
    5
}
fn default_lambdas() -> Vec<f64> {
    vec![0.01, 0.1, 1.0, 10.0, 100.0]
}

impl SplitProtocol {
    pub fn validate(&self) -> Result<()> {
        validate_timestamp(self.train_end, "train_end")?;
        validate_timestamp(self.tune_end, "tune_end")?;
        validate_timestamp(self.cal_end, "cal_end")?;
        if !(self.train_end < self.tune_end && self.tune_end < self.cal_end) {
            return Err(DomainError::invalid(
                "splits",
                "require train_end < tune_end < cal_end",
            ));
        }
        if !(0..=60).contains(&self.embargo_days) {
            return Err(DomainError::invalid(
                "embargo_days",
                "embargo_days must be in 0..=60",
            ));
        }
        if !(1..=60).contains(&self.block_days) {
            return Err(DomainError::invalid(
                "block_days",
                "block_days must be in 1..=60",
            ));
        }
        if !(32..=10000).contains(&self.bootstrap_replicates) {
            return Err(DomainError::invalid(
                "bootstrap_replicates",
                "bootstrap_replicates must be in 32..=10000",
            ));
        }
        if self.targets.is_empty() || self.targets.len() > 16 {
            return Err(DomainError::invalid("targets", "1..=16 targets required"));
        }
        if self.lambda_grid.is_empty()
            || self.lambda_grid.iter().any(|l| !l.is_finite() || *l <= 0.0)
        {
            return Err(DomainError::invalid(
                "lambda_grid",
                "lambda_grid must contain finite positive values",
            ));
        }
        Ok(())
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct ResearchSampleInput {
    pub observation_key: String,
    pub as_of: DateTime<Utc>,
    pub outcome_available_at: Option<DateTime<Utc>>,
    pub episode_id: String,
    pub research_eligible: bool,
    pub features: BTreeMap<String, Option<f64>>,
    pub targets: BTreeMap<String, Option<f64>>,
    #[serde(default)]
    pub regime_tag: Option<String>,
}

impl ResearchSampleInput {
    pub fn validate(&self) -> Result<()> {
        validate_timestamp(self.as_of, "as_of")?;
        if let Some(at) = self.outcome_available_at {
            validate_timestamp(at, "outcome_available_at")?;
            if at < self.as_of {
                return Err(DomainError::invalid(
                    "outcome_available_at",
                    "outcome_available_at cannot predate as_of",
                ));
            }
        }
        if self.observation_key.trim().is_empty() || self.observation_key.len() > 256 {
            return Err(DomainError::invalid(
                "observation_key",
                "valid observation_key required",
            ));
        }
        for (k, v) in &self.features {
            if let Some(x) = v
                && !x.is_finite()
            {
                return Err(DomainError::invalid(
                    "features",
                    if k.is_empty() {
                        "non-finite feature value"
                    } else {
                        "feature values must be finite f64 or null"
                    },
                ));
            }
        }
        for v in self.targets.values() {
            if let Some(x) = v
                && !x.is_finite()
            {
                return Err(DomainError::invalid(
                    "targets",
                    "target values must be finite f64 or null",
                ));
            }
        }
        Ok(())
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct AssignedSample {
    pub ordinal: usize,
    pub observation_key: String,
    pub split: SplitKind,
    pub as_of: DateTime<Utc>,
    pub outcome_available_at: Option<DateTime<Utc>>,
    pub episode_id: String,
    pub dependency_group_id: String,
    pub research_eligible: bool,
    pub features: BTreeMap<String, Option<f64>>,
    pub targets: BTreeMap<String, Option<f64>>,
    pub regime_tag: Option<String>,
    pub exclusion_reason: Option<String>,
}

/// Non-overlapping calendar block cluster ID: guarantees continuous multi-month series
/// never collapse into a single giant transitive cluster (permanently fixes v1 union-find collapse).
pub fn calendar_block_id(as_of: DateTime<Utc>, block_days: i64) -> String {
    let shanghai_date = as_of.with_timezone(&chrono_tz::Asia::Shanghai).date_naive();
    let epoch = chrono::NaiveDate::from_ymd_opt(1970, 1, 1).expect("epoch");
    let days = (shanghai_date - epoch).num_days();
    let block = days.div_euclid(block_days.max(1));
    format!("blk-{block_days}d-{block}")
}

/// Assign exact timestamp-purged chronological splits and post-split-only embargo.
/// Never trims the start of Train; preserves all observations (including purged/embargoed/ineligible)
/// for full auditability.
pub fn assign_splits(
    samples: &[ResearchSampleInput],
    protocol: &SplitProtocol,
    mode: Mode,
) -> Result<Vec<AssignedSample>> {
    protocol.validate()?;
    let mut seen_keys = BTreeSet::new();
    let mut ordered: Vec<&ResearchSampleInput> = Vec::with_capacity(samples.len());
    for s in samples {
        s.validate()?;
        if !seen_keys.insert(s.observation_key.as_str()) {
            return Err(DomainError::invalid(
                "observation_key",
                "duplicate observation_key in experiment input",
            ));
        }
        ordered.push(s);
    }
    ordered.sort_by(|a, b| (a.as_of, &a.observation_key).cmp(&(b.as_of, &b.observation_key)));

    let embargo = Duration::days(protocol.embargo_days);
    let boundaries = [protocol.train_end, protocol.tune_end, protocol.cal_end];
    let mut out = Vec::with_capacity(ordered.len());

    for (ordinal, s) in ordered.into_iter().enumerate() {
        let mut exclusion_reason = None;
        let split = if !s.research_eligible && mode != Mode::Exploratory {
            exclusion_reason = Some("not_research_eligible".to_string());
            SplitKind::Purged
        } else {
            // Check exact timestamp purging: label window crosses ANY split boundary.
            let crosses_boundary = boundaries
                .iter()
                .any(|&b| s.as_of <= b && s.outcome_available_at.is_some_and(|avail| avail > b));
            // Check post-split-only embargo: strictly AFTER a split boundary within +embargo_days.
            // Never trims Train start!
            let in_post_embargo = embargo > Duration::zero()
                && boundaries
                    .iter()
                    .any(|&b| s.as_of > b && s.as_of <= b + embargo);

            if crosses_boundary {
                exclusion_reason = Some("purged_label_crosses_split_boundary".to_string());
                SplitKind::Purged
            } else if in_post_embargo {
                exclusion_reason = Some("post_split_embargo".to_string());
                SplitKind::Embargoed
            } else if s.as_of <= protocol.train_end {
                SplitKind::Train
            } else if s.as_of <= protocol.tune_end {
                SplitKind::Tune
            } else if s.as_of <= protocol.cal_end {
                SplitKind::Calibration
            } else {
                SplitKind::Test
            }
        };

        out.push(AssignedSample {
            ordinal,
            observation_key: s.observation_key.clone(),
            split,
            as_of: s.as_of,
            outcome_available_at: s.outcome_available_at,
            episode_id: s.episode_id.clone(),
            dependency_group_id: calendar_block_id(s.as_of, protocol.block_days),
            research_eligible: s.research_eligible,
            features: s.features.clone(),
            targets: s.targets.clone(),
            regime_tag: s.regime_tag.clone(),
            exclusion_reason,
        });
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn non_overlapping_blocks_never_collapse_100_continuous_days_and_train_start_never_embargoed() {
        let start: DateTime<Utc> = "2026-01-01T08:00:00Z".parse().unwrap();
        let protocol = SplitProtocol {
            train_end: start + Duration::days(49),
            tune_end: start + Duration::days(69),
            cal_end: start + Duration::days(84),
            embargo_days: 2,
            block_days: 5,
            bootstrap_replicates: 128,
            seed: 42,
            min_split_samples: 5,
            min_clusters: 3,
            lambda_grid: vec![1.0],
            targets: vec![TargetSpec {
                key: "y".into(),
                kind: TargetKindM4::Binary,
            }],
            baseline_features: BTreeMap::new(),
        };
        let samples: Vec<_> = (0..100)
            .map(|d| ResearchSampleInput {
                observation_key: format!("obs-{d:03}"),
                as_of: start + Duration::days(d),
                outcome_available_at: Some(start + Duration::days(d + 3)),
                episode_id: "continuous-episode".into(),
                research_eligible: true,
                features: BTreeMap::from([("x".into(), Some(d as f64))]),
                targets: BTreeMap::from([("y".into(), Some(if d % 2 == 0 { 1.0 } else { 0.0 }))]),
                regime_tag: None,
            })
            .collect();
        let assigned = assign_splits(&samples, &protocol, Mode::HistoricalPublic).unwrap();

        // Day 0..=46 are Train (Train start is NEVER embargoed!).
        assert_eq!(assigned[0].split, SplitKind::Train);
        assert_eq!(assigned[1].split, SplitKind::Train);
        // Days 47, 48, 49 have outcome_available_at > day 49 -> Purged!
        assert_eq!(assigned[47].split, SplitKind::Purged);
        assert_eq!(assigned[49].split, SplitKind::Purged);
        // Days 50, 51 are within post-split embargo (49 < d <= 51) -> Embargoed!
        assert_eq!(assigned[50].split, SplitKind::Embargoed);
        assert_eq!(assigned[51].split, SplitKind::Embargoed);
        // Day 52 enters Tune!
        assert_eq!(assigned[52].split, SplitKind::Tune);

        // 100 continuous days with block_days=5 MUST produce 20 distinct dependency blocks (never 1!).
        let unique_blocks: BTreeSet<_> = assigned
            .iter()
            .map(|s| s.dependency_group_id.as_str())
            .collect();
        assert!(unique_blocks.len() >= 20, "blocks={}", unique_blocks.len());
    }
}
