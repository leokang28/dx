//! Registered evidence tiers are ordinal diagnostics, never probabilities.
use super::{
    daily_report::ReportReadContext,
    error::{DomainError, Result},
    policy::content_hash,
    source_read::exchange_for_code,
    time::{Mode, validate_timestamp},
};
use serde::{Deserialize, Serialize};
use uuid::Uuid;
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ExplanationRules {
    pub version: String,
    pub channel_cap: u8,
    pub identified_news_points: u8,
    pub discovery_control_points: u8,
    pub independent_fact_points: u8,
    pub confirmed_response_points: u8,
    pub minimum_shared_peers: usize,
    pub overlap_numerator: usize,
    pub overlap_denominator: usize,
    pub max_evidence_runs: usize,
    pub max_member_runs: usize,
    pub max_themes: usize,
    pub max_links: usize,
    pub max_discovery_rows: usize,
    pub max_input_bytes: usize,
    pub max_output_bytes: usize,
    pub timeout_seconds: u64,
}
impl ExplanationRules {
    pub fn baseline() -> Self {
        Self {
            version: "m2-explanation-v1".into(),
            channel_cap: 2,
            identified_news_points: 1,
            discovery_control_points: 1,
            independent_fact_points: 2,
            confirmed_response_points: 2,
            minimum_shared_peers: 3,
            overlap_numerator: 1,
            overlap_denominator: 2,
            max_evidence_runs: 4,
            max_member_runs: 16,
            max_themes: 64,
            max_links: 4096,
            max_discovery_rows: 100000,
            max_input_bytes: 128 * 1024 * 1024,
            max_output_bytes: 4 * 1024 * 1024,
            timeout_seconds: 20,
        }
    }
    pub fn content_hash(&self) -> Result<String> {
        if self != &Self::baseline() {
            return Err(DomainError::invalid(
                "rules",
                "unregistered explanation rules",
            ));
        }
        content_hash(&(
            self,
            "maximum_per_channel_not_count",
            "public_and_effective_before_session_close",
            "only_two_point_channel_supports_candidate",
            "exclude_self_discovery_overlap",
            "selected_runs_not_exhaustive",
            "no_causal_or_probability_claim",
        ))
    }
}
fn default_version() -> String {
    ExplanationRules::baseline().version
}
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ExplanationRequest {
    pub report_id: Uuid,
    pub context: ReportReadContext,
    pub security_id: String,
    pub evidence_run_ids: Vec<Uuid>,
    #[serde(default)]
    pub member_run_ids: Vec<Uuid>,
    #[serde(default = "default_version")]
    pub rule_version: String,
}
impl ExplanationRequest {
    pub fn validate(&self) -> Result<()> {
        validate_timestamp(self.context.as_of, "as_of")?;
        exchange_for_code(
            self.security_id
                .strip_prefix("TEST.")
                .unwrap_or(&self.security_id),
        )?;
        let rules = ExplanationRules::baseline();
        if self.report_id.is_nil()
            || self.context.input_manifest_id.is_nil()
            || self.rule_version != rules.version
        {
            return Err(DomainError::invalid(
                "explanation",
                "explicit report, context and registered version required",
            ));
        }
        if self.context.mode != Mode::Exploratory {
            return Err(DomainError::new(
                "capability_missing",
                "mode",
                "explanation supports exploratory only",
            ));
        }
        if self.evidence_run_ids.is_empty() {
            return Err(DomainError::invalid(
                "sources",
                "at least one evidence run required",
            ));
        }
        for (ids, cap) in [
            (&self.evidence_run_ids, rules.max_evidence_runs),
            (&self.member_run_ids, rules.max_member_runs),
        ] {
            if ids.len() > cap
                || ids.iter().any(Uuid::is_nil)
                || ids.iter().collect::<std::collections::BTreeSet<_>>().len() != ids.len()
            {
                return Err(DomainError::invalid(
                    "sources",
                    "unique nonnil source IDs within registered bounds required",
                ));
            }
        }
        Ok(())
    }
    pub fn normalized(&self) -> Result<Self> {
        self.validate()?;
        let mut r = self.clone();
        r.evidence_run_ids.sort();
        r.member_run_ids.sort();
        Ok(r)
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    pub(super) fn request() -> ExplanationRequest {
        serde_json::from_value(serde_json::json!({"report_id":Uuid::from_u128(1),"context":{"as_of":"2026-11-17T08:00:00Z","mode":"exploratory","input_manifest_id":Uuid::from_u128(2)},"security_id":"000001.SZ","evidence_run_ids":[Uuid::from_u128(4),Uuid::from_u128(3)]})).unwrap()
    }
    #[test]
    fn request_is_explicit_bounded_and_order_independent() {
        let r = request();
        r.validate().unwrap();
        let normalized = r.normalized().unwrap();
        assert_eq!(
            normalized.evidence_run_ids,
            [Uuid::from_u128(3), Uuid::from_u128(4)]
        );
        let mut reordered = r.clone();
        reordered.evidence_run_ids.reverse();
        assert_eq!(
            content_hash(&normalized).unwrap(),
            content_hash(&reordered.normalized().unwrap()).unwrap()
        );
        for mutate in [0, 1, 2, 3, 4, 5, 6, 7, 8] {
            let mut bad = r.clone();
            match mutate {
                0 => bad.evidence_run_ids.clear(),
                1 => bad.evidence_run_ids.push(bad.evidence_run_ids[0]),
                2 => bad.evidence_run_ids = (1..=5).map(Uuid::from_u128).collect(),
                3 => bad.member_run_ids = (1..=17).map(Uuid::from_u128).collect(),
                4 => bad.report_id = Uuid::nil(),
                5 => bad.security_id = "invalid".into(),
                6 => bad.context.mode = Mode::StrictLive,
                7 => bad.rule_version = "unknown".into(),
                _ => bad.member_run_ids = vec![Uuid::nil()],
            };
            assert!(bad.validate().is_err(), "case {mutate}");
        }
        let mut body = serde_json::to_value(r).unwrap();
        body["unknown"] = true.into();
        assert!(serde_json::from_value::<ExplanationRequest>(body).is_err());
    }
    #[test]
    fn registered_explanation_rules_have_stable_hash() {
        let mut rules = ExplanationRules::baseline();
        assert_eq!(
            rules.content_hash().unwrap(),
            "897469654f4d13c2e31c39db2cee1e6a1783af6457d7cb848af6105ec11d9f09"
        );
        rules.channel_cap = 3;
        assert!(rules.content_hash().is_err());
    }
}
