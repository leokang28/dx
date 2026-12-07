//! Explicit research selections; source coverage and qualification are verified when frozen.
use super::{
    episode_contract::digest,
    error::{DomainError, Result},
    history_rules::HistoryRules,
    outcome_access::OutcomeTarget,
    policy::content_hash,
    replay::RetryPolicy,
    research_rules::ResearchRules,
    state_inputs::bounded_encoding,
    state_numeric::number,
    time::validate_timestamp,
};
use chrono::{DateTime, Utc};
use rust_decimal::Decimal;
use serde::{Deserialize, Serialize};
use std::collections::BTreeSet;
use uuid::Uuid;

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ResearchHistorySelector {
    pub parent_id: Uuid,
    pub through_day: usize,
    /// Query clock for the selected prefix, not its first or last source date.
    pub as_of: DateTime<Utc>,
    pub prefix_hash: String,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ResearchTrack {
    Common,
    Detector,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ResearchPopulation {
    NewsAndMarketCandidateUnion,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum FrozenPoolMetric {
    ActivityRate,
    ContinuousActiveRate,
    MeanResidual,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub enum ResearchMetric {
    Outcome { target: OutcomeTarget },
    FrozenPool { metric: FrozenPoolMetric },
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ResearchComparison {
    Gt,
    Ge,
    Lt,
    Le,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub enum ResearchResponse {
    Continuous {},
    Binary {
        comparison: ResearchComparison,
        /// Exact plain decimal; normalization removes insignificant trailing zeros.
        threshold: String,
    },
}

impl ResearchResponse {
    pub fn threshold(&self) -> Result<Option<Decimal>> {
        match self {
            Self::Continuous {} => Ok(None),
            Self::Binary { threshold, .. } => number(threshold).map(Some).map_err(|error| {
                DomainError::new(&error.code, "research_threshold", &error.reason)
            }),
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ResearchTarget {
    pub horizon: usize,
    pub metric: ResearchMetric,
    pub response: ResearchResponse,
}

impl ResearchTarget {
    pub fn validate(&self) -> Result<()> {
        if ![1, 3, 5, 10].contains(&self.horizon) {
            return Err(DomainError::invalid(
                "research_horizon",
                "registered H1, H3, H5 or H10 target required",
            ));
        }
        self.response.threshold()?;
        Ok(())
    }

    pub(crate) fn normalized(&self) -> Result<Self> {
        self.validate()?;
        let mut target = self.clone();
        if let ResearchResponse::Binary { threshold, .. } = &mut target.response {
            *threshold = number(threshold)?.normalize().to_string();
        }
        Ok(target)
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ResearchPartition {
    pub start: DateTime<Utc>,
    pub end: DateTime<Utc>,
    pub label_read_as_of: DateTime<Utc>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ResearchPartitions {
    pub train: ResearchPartition,
    pub tune: ResearchPartition,
    pub calibration: ResearchPartition,
    pub test: ResearchPartition,
}

impl ResearchPartitions {
    pub fn ordered(&self) -> [&ResearchPartition; 4] {
        [&self.train, &self.tune, &self.calibration, &self.test]
    }

    pub fn validate(&self) -> Result<()> {
        let parts = self.ordered();
        for (index, part) in parts.iter().enumerate() {
            validate_timestamp(part.start, "research_partition_start")?;
            validate_timestamp(part.end, "research_partition_end")?;
            validate_timestamp(part.label_read_as_of, "research_label_read_as_of")?;
            if part.start >= part.end
                || part.label_read_as_of < part.end
                || parts
                    .get(index + 1)
                    .is_some_and(|next| part.end > next.start || part.label_read_as_of > next.start)
            {
                return Err(DomainError::invalid(
                    "research_partitions",
                    "ordered nonempty half-open intervals and end <= read cutoff <= next start required",
                ));
            }
        }
        Ok(())
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ResearchIsolation {
    pub embargo_sessions: usize,
    pub time_block_sessions: usize,
}

impl ResearchIsolation {
    pub fn validate(&self, rules: &ResearchRules) -> Result<()> {
        rules.validate()?;
        if self.embargo_sessions > rules.maximum_embargo_sessions
            || !(rules.minimum_time_block_sessions..=rules.maximum_time_block_sessions)
                .contains(&self.time_block_sessions)
        {
            return Err(DomainError::invalid(
                "research_isolation",
                "explicit embargo 0..20 and time block 1..63 exchange sessions required",
            ));
        }
        Ok(())
    }
}

fn retry() -> RetryPolicy {
    RetryPolicy {
        unit_timeout_seconds: 300,
        progress_timeout_seconds: 360,
        total_timeout_seconds: 86400,
        ..Default::default()
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ResearchRunRequest {
    pub intent_key: String,
    pub histories: Vec<ResearchHistorySelector>,
    pub track: ResearchTrack,
    pub population: ResearchPopulation,
    pub target: ResearchTarget,
    pub partitions: ResearchPartitions,
    pub isolation: ResearchIsolation,
    /// Sixteen lowercase hexadecimal digits preserve all seed bits across JSON clients.
    pub random_seed: String,
    #[serde(default)]
    pub outcome_version_ids: Vec<Uuid>,
    #[serde(default = "ResearchRules::baseline")]
    pub rules: ResearchRules,
    #[serde(default = "retry")]
    pub retry: RetryPolicy,
}

fn capacity(field: &str) -> DomainError {
    DomainError::new(
        "capacity_exceeded",
        field,
        "research request exceeds the registered budget",
    )
}

impl ResearchRunRequest {
    pub fn seed(&self) -> Result<u64> {
        if self.random_seed.len() != 16
            || !self
                .random_seed
                .bytes()
                .all(|byte| byte.is_ascii_digit() || (b'a'..=b'f').contains(&byte))
        {
            return Err(DomainError::invalid(
                "research_seed",
                "exactly sixteen lowercase hexadecimal digits required",
            ));
        }
        u64::from_str_radix(&self.random_seed, 16)
            .map_err(|_| DomainError::invalid("research_seed", "seed exceeds u64"))
    }

    pub fn validate(&self) -> Result<()> {
        self.rules.validate()?;
        // Stream-count bytes before allocating canonical copies or identity sets.
        bounded_encoding(self, self.rules.maximum_request_bytes)
            .map_err(|_| capacity("research_request_bytes"))?;
        self.retry.validate()?;
        if self.intent_key.trim().is_empty() || self.intent_key.len() > 128 {
            return Err(DomainError::invalid(
                "research_intent",
                "nonempty intent of at most 128 bytes required",
            ));
        }
        if self.histories.is_empty() {
            return Err(DomainError::invalid(
                "research_histories",
                "at least one explicit historical prefix required",
            ));
        }
        if self.histories.len() > self.rules.maximum_histories {
            return Err(capacity("research_histories"));
        }
        if self.outcome_version_ids.len() > self.rules.maximum_outcome_versions {
            return Err(capacity("research_outcome_versions"));
        }
        self.target.validate()?;
        self.partitions.validate()?;
        self.isolation.validate(&self.rules)?;
        self.seed()?;
        let mut parents = BTreeSet::new();
        let mut sessions = 0usize;
        for selection in &self.histories {
            validate_timestamp(selection.as_of, "research_history_as_of")?;
            if selection.parent_id.is_nil()
                || !parents.insert(selection.parent_id)
                || !digest(&selection.prefix_hash)
                || selection.through_day >= HistoryRules::baseline().maximum_sessions
            {
                return Err(DomainError::invalid(
                    "research_histories",
                    "distinct nonnil parents, valid prefix hashes and existing history day bounds required",
                ));
            }
            sessions += selection.through_day + 1;
        }
        // Each prefix includes day zero. Freeze still proves actual chronology,
        // non-overlap and coverage; query clocks cannot establish source dates.
        if sessions > self.rules.maximum_sessions {
            return Err(capacity("research_sessions"));
        }
        let mut versions = BTreeSet::new();
        if self
            .outcome_version_ids
            .iter()
            .any(|id| id.is_nil() || !versions.insert(*id))
        {
            return Err(DomainError::invalid(
                "research_outcome_versions",
                "distinct nonnil explicit outcome version ids required",
            ));
        }
        Ok(())
    }

    pub fn normalized(&self) -> Result<Self> {
        self.validate()?;
        let mut request = self.clone();
        request.outcome_version_ids.sort_unstable();
        request.target = self.target.normalized()?;
        Ok(request)
    }

    pub fn business_hash(&self, build: &str) -> Result<String> {
        let request = self.normalized()?;
        if !digest(build) {
            return Err(DomainError::invalid(
                "research_build",
                "explicit build fingerprint required",
            ));
        }
        // Operational retry settings and transport intent are not business identity.
        content_hash(&(
            "research-request-v1",
            request.histories,
            request.track,
            request.population,
            request.target,
            request.partitions,
            request.isolation,
            request.random_seed,
            request.outcome_version_ids,
            request.rules,
            build,
        ))
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use chrono::Duration;

    pub(crate) fn fixture() -> ResearchRunRequest {
        let start: DateTime<Utc> = "2026-01-01T00:00:00Z".parse().unwrap();
        let partition = |index: i64| ResearchPartition {
            start: start + Duration::days(index * 30),
            end: start + Duration::days((index + 1) * 30),
            label_read_as_of: start + Duration::days((index + 1) * 30),
        };
        ResearchRunRequest {
            intent_key: "synthetic-research-request".into(),
            histories: vec![ResearchHistorySelector {
                parent_id: Uuid::from_u128(1),
                through_day: 0,
                as_of: "2026-11-20T07:00:00Z".parse().unwrap(),
                prefix_hash: "a".repeat(64),
            }],
            track: ResearchTrack::Common,
            population: ResearchPopulation::NewsAndMarketCandidateUnion,
            target: ResearchTarget {
                horizon: 5,
                metric: ResearchMetric::Outcome {
                    target: OutcomeTarget::AnalysisPriceReturn,
                },
                response: ResearchResponse::Binary {
                    comparison: ResearchComparison::Ge,
                    threshold: "0.0100".into(),
                },
            },
            partitions: ResearchPartitions {
                train: partition(0),
                tune: partition(1),
                calibration: partition(2),
                test: partition(3),
            },
            isolation: ResearchIsolation {
                embargo_sessions: 0,
                time_block_sessions: 1,
            },
            random_seed: "fedcba9876543210".into(),
            outcome_version_ids: vec![Uuid::from_u128(101), Uuid::from_u128(102)],
            rules: ResearchRules::baseline(),
            retry: retry(),
        }
    }

    #[test]
    fn required_configuration_and_unknown_fields_cannot_silently_default() {
        let original = serde_json::to_value(fixture()).unwrap();
        for field in [
            "histories",
            "track",
            "population",
            "target",
            "partitions",
            "isolation",
            "random_seed",
        ] {
            let mut missing = original.clone();
            missing.as_object_mut().unwrap().remove(field);
            assert!(serde_json::from_value::<ResearchRunRequest>(missing).is_err());
        }
        for path in [
            "",
            "/histories/0",
            "/target",
            "/target/metric",
            "/target/response",
            "/partitions",
            "/partitions/train",
            "/isolation",
            "/rules",
            "/retry",
        ] {
            let mut unknown = original.clone();
            unknown
                .pointer_mut(path)
                .unwrap()
                .as_object_mut()
                .unwrap()
                .insert("unregistered".into(), serde_json::json!(true));
            assert!(
                serde_json::from_value::<ResearchRunRequest>(unknown).is_err(),
                "{path}"
            );
        }
        for (path, value) in [
            ("/population", "full_market_grid"),
            ("/track", "conditional_b6"),
            ("/target/metric/target", "market_proxy_return"),
            ("/target/response/comparison", "eq"),
        ] {
            let mut unknown = original.clone();
            *unknown.pointer_mut(path).unwrap() = serde_json::json!(value);
            assert!(serde_json::from_value::<ResearchRunRequest>(unknown).is_err());
        }
        let mut extra_continuous = original.clone();
        extra_continuous["target"]["response"] = serde_json::json!({
            "kind": "continuous", "threshold": "0.01"
        });
        assert!(serde_json::from_value::<ResearchRunRequest>(extra_continuous).is_err());
        let continuous = serde_json::json!({"kind": "continuous"});
        let restored: ResearchResponse = serde_json::from_value(continuous.clone()).unwrap();
        assert_eq!(restored, ResearchResponse::Continuous {});
        assert_eq!(serde_json::to_value(restored).unwrap(), continuous);
        // The other unit variants are externally tagged: an object payload must
        // be rejected, rather than silently discarded as with an internal tag.
        assert!(
            serde_json::from_value::<ResearchTrack>(serde_json::json!({
                "common": {"unregistered": true}
            }))
            .is_err()
        );
        assert!(
            serde_json::from_value::<ResearchPopulation>(serde_json::json!({
                "news_and_market_candidate_union": {"unregistered": true}
            }))
            .is_err()
        );
        assert!(
            serde_json::from_value::<FrozenPoolMetric>(serde_json::json!({
                "activity_rate": {"unregistered": true}
            }))
            .is_err()
        );
        assert!(
            serde_json::from_value::<ResearchComparison>(serde_json::json!({
                "ge": {"unregistered": true}
            }))
            .is_err()
        );
        let mut optional = original;
        for field in ["rules", "retry", "outcome_version_ids"] {
            optional.as_object_mut().unwrap().remove(field);
        }
        let restored: ResearchRunRequest = serde_json::from_value(optional).unwrap();
        restored.validate().unwrap();
        assert_eq!(restored.rules, ResearchRules::baseline());
        assert!(restored.outcome_version_ids.is_empty());
    }

    #[test]
    fn partition_cutoffs_allow_touching_boundaries_but_never_read_the_next_stage() {
        let request = fixture();
        // Historical source query clocks may be much later than these intervals.
        request.validate().unwrap();
        let mut later_final_read = request.clone();
        later_final_read.partitions.test.label_read_as_of += Duration::days(10);
        later_final_read.validate().unwrap();
        for index in 0..4 {
            let mut changed = request.clone();
            let part = match index {
                0 => &mut changed.partitions.train,
                1 => &mut changed.partitions.tune,
                2 => &mut changed.partitions.calibration,
                _ => &mut changed.partitions.test,
            };
            part.label_read_as_of = part.end - Duration::microseconds(1);
            assert_eq!(changed.validate().unwrap_err().field, "research_partitions");
        }
        for index in 0..3 {
            let mut changed = request.clone();
            let part = match index {
                0 => &mut changed.partitions.train,
                1 => &mut changed.partitions.tune,
                _ => &mut changed.partitions.calibration,
            };
            part.label_read_as_of += Duration::microseconds(1);
            assert_eq!(changed.validate().unwrap_err().field, "research_partitions");
        }
        let mut overlap = request.clone();
        overlap.partitions.test.start -= Duration::microseconds(1);
        assert_eq!(overlap.validate().unwrap_err().field, "research_partitions");
        let mut empty = request.clone();
        empty.partitions.train.end = empty.partitions.train.start;
        assert!(empty.validate().is_err());
        let mut reversed = request;
        std::mem::swap(
            &mut reversed.partitions.train,
            &mut reversed.partitions.tune,
        );
        assert!(reversed.validate().is_err());
    }

    #[test]
    fn every_request_clock_rejects_submicrosecond_precision() {
        let original = serde_json::to_value(fixture()).unwrap();
        for path in [
            "/histories/0/as_of",
            "/partitions/train/start",
            "/partitions/train/end",
            "/partitions/train/label_read_as_of",
            "/partitions/tune/start",
            "/partitions/tune/end",
            "/partitions/tune/label_read_as_of",
            "/partitions/calibration/start",
            "/partitions/calibration/end",
            "/partitions/calibration/label_read_as_of",
            "/partitions/test/start",
            "/partitions/test/end",
            "/partitions/test/label_read_as_of",
        ] {
            let mut changed = original.clone();
            let at: DateTime<Utc> = changed
                .pointer(path)
                .unwrap()
                .as_str()
                .unwrap()
                .parse()
                .unwrap();
            *changed.pointer_mut(path).unwrap() = serde_json::json!(at + Duration::nanoseconds(1));
            let changed: ResearchRunRequest = serde_json::from_value(changed).unwrap();
            assert_eq!(
                changed.validate().unwrap_err().code,
                "invalid_timestamp",
                "{path}"
            );
        }
    }

    #[test]
    fn seed_keeps_all_u64_bits_and_rejects_json_numbers_or_noncanonical_hex() {
        let mut request = fixture();
        assert_eq!(request.seed().unwrap(), 0xfedcba9876543210);
        for (seed, expected) in [("0000000000000000", 0), ("ffffffffffffffff", u64::MAX)] {
            request.random_seed = seed.into();
            request.validate().unwrap();
            assert_eq!(request.seed().unwrap(), expected);
            let restored: ResearchRunRequest =
                serde_json::from_str(&serde_json::to_string(&request).unwrap()).unwrap();
            assert_eq!(restored.seed().unwrap(), expected);
        }
        for seed in [
            "FFFFFFFFFFFFFFFF",
            "0x1234567890abcd",
            "000000000000000",
            "00000000000000000",
            "-000000000000001",
            "000000000000000g",
        ] {
            request.random_seed = seed.into();
            assert_eq!(request.validate().unwrap_err().field, "research_seed");
        }
        let mut numeric = serde_json::to_value(fixture()).unwrap();
        numeric["random_seed"] = serde_json::json!(u64::MAX);
        assert!(serde_json::from_value::<ResearchRunRequest>(numeric).is_err());
    }

    #[test]
    fn thresholds_preserve_exact_magnitude_and_scale_without_rounding() {
        for threshold in [
            "9007199254740993.0000000001",
            "0.0000000000000000000000000001",
            "-79228162514264337593543950335",
            "-0.00",
        ] {
            let mut request = fixture();
            request.target.response = ResearchResponse::Binary {
                comparison: ResearchComparison::Lt,
                threshold: threshold.into(),
            };
            request.validate().unwrap();
            let exact = Decimal::from_str_exact(threshold).unwrap();
            assert_eq!(request.target.response.threshold().unwrap(), Some(exact));
            assert_eq!(
                request
                    .normalized()
                    .unwrap()
                    .target
                    .response
                    .threshold()
                    .unwrap(),
                Some(exact)
            );
        }
        for threshold in [
            "",
            "+1",
            "01",
            "1e-2",
            "NaN",
            " 1",
            "1.",
            "0.00000000000000000000000000001",
            "79228162514264337593543950336",
        ] {
            let mut request = fixture();
            request.target.response = ResearchResponse::Binary {
                comparison: ResearchComparison::Ge,
                threshold: threshold.into(),
            };
            assert_eq!(request.validate().unwrap_err().field, "research_threshold");
        }
        let mut numeric = serde_json::to_value(fixture()).unwrap();
        numeric["target"]["response"]["threshold"] = serde_json::json!(1);
        assert!(serde_json::from_value::<ResearchRunRequest>(numeric).is_err());
    }

    #[test]
    fn target_identities_separate_pricing_and_frozen_pool_observations() {
        let mut request = fixture();
        request.target.response = ResearchResponse::Continuous {};
        let mut hashes = BTreeSet::new();
        for target in OutcomeTarget::ALL {
            request.target.metric = ResearchMetric::Outcome { target };
            assert!(hashes.insert(request.business_hash(&"b".repeat(64)).unwrap()));
        }
        for metric in [
            FrozenPoolMetric::ActivityRate,
            FrozenPoolMetric::ContinuousActiveRate,
            FrozenPoolMetric::MeanResidual,
        ] {
            request.target.metric = ResearchMetric::FrozenPool { metric };
            assert!(hashes.insert(request.business_hash(&"b".repeat(64)).unwrap()));
        }
        assert_eq!(hashes.len(), 13);
        for horizon in [1, 3, 5, 10] {
            request.target.horizon = horizon;
            request.validate().unwrap();
        }
        for horizon in [0, 2, 11, usize::MAX] {
            request.target.horizon = horizon;
            assert_eq!(request.validate().unwrap_err().field, "research_horizon");
        }
    }

    #[test]
    fn source_identity_and_prefix_day_bounds_reject_ambiguous_selections() {
        let original = fixture();
        let mut changed = original.clone();
        changed.histories.push(changed.histories[0].clone());
        assert_eq!(changed.validate().unwrap_err().field, "research_histories");
        changed = original.clone();
        changed.histories[0].parent_id = Uuid::nil();
        assert!(changed.validate().is_err());
        changed = original.clone();
        changed.histories[0].prefix_hash = "A".repeat(64);
        assert!(changed.validate().is_err());
        for day in [63, usize::MAX] {
            changed = original.clone();
            changed.histories[0].through_day = day;
            assert_eq!(changed.validate().unwrap_err().field, "research_histories");
        }
        changed = original.clone();
        changed.histories.clear();
        assert!(changed.validate().is_err());
        for version in [Uuid::nil(), original.outcome_version_ids[0]] {
            changed = original.clone();
            changed.outcome_version_ids.push(version);
            assert_eq!(
                changed.validate().unwrap_err().field,
                "research_outcome_versions"
            );
        }
    }

    #[test]
    fn declared_prefix_and_version_capacities_are_inclusive_without_truncation() {
        let mut request = fixture();
        let selection = request.histories[0].clone();
        request.histories = (1..=16)
            .map(|id| ResearchHistorySelector {
                parent_id: Uuid::from_u128(id),
                ..selection.clone()
            })
            .collect();
        request.validate().unwrap();
        request.histories.push(ResearchHistorySelector {
            parent_id: Uuid::from_u128(17),
            ..selection.clone()
        });
        assert_eq!(request.validate().unwrap_err().field, "research_histories");
        request.histories = (1..=4)
            .map(|id| ResearchHistorySelector {
                parent_id: Uuid::from_u128(id),
                through_day: 62,
                ..selection.clone()
            })
            .collect();
        request.validate().unwrap(); // Four complete 63-day prefixes = 252 declared sessions.
        request.histories.push(ResearchHistorySelector {
            parent_id: Uuid::from_u128(5),
            ..selection
        });
        assert_eq!(request.validate().unwrap_err().field, "research_sessions");
        request = fixture();
        request.outcome_version_ids = (1..=65536).map(Uuid::from_u128).collect();
        request.validate().unwrap();
        request.outcome_version_ids.push(Uuid::from_u128(65537));
        assert_eq!(
            request.validate().unwrap_err().field,
            "research_outcome_versions"
        );
        request = fixture();
        request.intent_key = "x".repeat(request.rules.maximum_request_bytes);
        assert_eq!(
            request.validate().unwrap_err().field,
            "research_request_bytes"
        );
    }

    #[test]
    fn isolation_is_explicit_and_cannot_exceed_registered_session_bounds() {
        let mut request = fixture();
        for (embargo, block) in [(0, 1), (20, 63)] {
            request.isolation = ResearchIsolation {
                embargo_sessions: embargo,
                time_block_sessions: block,
            };
            request.validate().unwrap();
        }
        for (embargo, block) in [(21, 1), (0, 0), (0, 64)] {
            request.isolation = ResearchIsolation {
                embargo_sessions: embargo,
                time_block_sessions: block,
            };
            assert_eq!(request.validate().unwrap_err().field, "research_isolation");
        }
        let mut missing = serde_json::to_value(fixture()).unwrap();
        missing["isolation"]
            .as_object_mut()
            .unwrap()
            .remove("embargo_sessions");
        assert!(serde_json::from_value::<ResearchRunRequest>(missing).is_err());
    }

    #[test]
    fn business_identity_normalizes_sets_and_thresholds_but_retains_declared_history_order() {
        let mut request = fixture();
        request.histories.push(ResearchHistorySelector {
            parent_id: Uuid::from_u128(2),
            ..request.histories[0].clone()
        });
        let build = "b".repeat(64);
        let original = request.business_hash(&build).unwrap();
        let mut equivalent = request.clone();
        equivalent.intent_key = "another-transport-intent".into();
        equivalent.retry.max_attempts = 4;
        equivalent.outcome_version_ids.reverse();
        if let ResearchResponse::Binary { threshold, .. } = &mut equivalent.target.response {
            *threshold = "0.01".into();
        }
        assert_eq!(equivalent.business_hash(&build).unwrap(), original);
        assert_eq!(
            equivalent.normalized().unwrap().outcome_version_ids,
            request.outcome_version_ids
        );
        equivalent.histories.reverse();
        assert_ne!(equivalent.business_hash(&build).unwrap(), original);
        for alter in 0..8 {
            let mut changed = request.clone();
            match alter {
                0 => changed.track = ResearchTrack::Detector,
                1 => changed.target.horizon = 10,
                2 => {
                    changed.target.response = ResearchResponse::Binary {
                        comparison: ResearchComparison::Gt,
                        threshold: "0.01".into(),
                    }
                }
                3 => changed.partitions.test.label_read_as_of += Duration::microseconds(1),
                4 => changed.isolation.embargo_sessions = 1,
                5 => changed.random_seed = "fedcba9876543211".into(),
                6 => changed.histories[0].prefix_hash = "c".repeat(64),
                _ => {
                    changed.outcome_version_ids.pop().unwrap();
                }
            }
            assert_ne!(changed.business_hash(&build).unwrap(), original, "{alter}");
        }
        assert_ne!(request.business_hash(&"c".repeat(64)).unwrap(), original);
        assert_eq!(
            request.business_hash("unknown-build").unwrap_err().field,
            "research_build"
        );
        request.rules.version = "m4-experiment-v2".into();
        assert_eq!(
            request.business_hash(&build).unwrap_err().code,
            "version_mismatch"
        );
    }
}
