//! Registered, descriptive role evidence. No composite score or causal claim.
use super::{
    daily_report::ReportReadContext,
    error::{DomainError, Result},
    policy::content_hash,
    time::{Mode, validate_timestamp},
};
use serde::{Deserialize, Serialize};
use uuid::Uuid;

pub const ROLE_VERSION: &str = "m2-role-v1";
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RoleRules {
    pub version: String,
    pub sessions: usize,
    pub anomaly_z: String,
    pub neutral_abs_z: String,
    pub minimum_peers: usize,
    pub lead_horizon: usize,
    pub minimum_lead_samples: usize,
    pub trend_positive_days: usize,
    pub shock_cutoff: String,
    pub repair_sessions: usize,
    pub max_members: usize,
    pub max_input_bytes: usize,
    pub max_output_bytes: usize,
    pub timeout_seconds: u64,
    pub numeric_contract: String,
}
impl RoleRules {
    pub fn baseline() -> Self {
        Self {
            version: ROLE_VERSION.into(),
            sessions: 20,
            anomaly_z: "3".into(),
            neutral_abs_z: "1".into(),
            minimum_peers: 3,
            lead_horizon: 1,
            minimum_lead_samples: 3,
            trend_positive_days: 12,
            shock_cutoff: "-0.02".into(),
            repair_sessions: 3,
            max_members: 1024,
            max_input_bytes: 128 * 1024 * 1024,
            max_output_bytes: 16 * 1024 * 1024,
            timeout_seconds: 20,
            numeric_contract: "exact_decimal_half_even_12dp".into(),
        }
    }
    pub fn content_hash(&self) -> Result<String> {
        if self != &Self::baseline() {
            return Err(DomainError::invalid(
                "role_rules",
                "registered role rules required",
            ));
        }
        content_hash(&(
            self,
            "first_absolute_z_daily_ties",
            "nonoverlapping_pairs_peer_nonpositive_event_vs_neutral",
            "positive_residual_peak",
            "historical_amount_median",
            "sum_residual_positive_days",
            "prior_core_formal_leave_one_out_shock_and_three_day_repair",
            "independent_ranks_no_probability",
        ))
    }
}
fn default_version() -> String {
    ROLE_VERSION.into()
}
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RoleRequest {
    pub member_run_id: Uuid,
    pub context: ReportReadContext,
    #[serde(default = "default_version")]
    pub rule_version: String,
}
impl RoleRequest {
    pub fn validate(&self) -> Result<()> {
        validate_timestamp(self.context.as_of, "as_of")?;
        if self.member_run_id.is_nil()
            || self.context.input_manifest_id.is_nil()
            || self.rule_version != ROLE_VERSION
        {
            return Err(DomainError::invalid(
                "role_request",
                "explicit member run, context and registered rules required",
            ));
        }
        if self.context.mode != Mode::Exploratory {
            return Err(DomainError::new(
                "capability_missing",
                "mode",
                "roles support exploratory only",
            ));
        }
        Ok(())
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn role_request_is_explicit_and_rules_are_not_mutable() {
        let value = serde_json::json!({"member_run_id":Uuid::from_u128(1),"context":{"as_of":"2026-11-17T08:00:00Z","mode":"exploratory","input_manifest_id":Uuid::from_u128(2)}});
        let r: RoleRequest = serde_json::from_value(value.clone()).unwrap();
        r.validate().unwrap();
        for key in ["member_run_id", "rule_version", "unknown"] {
            let mut bad = value.clone();
            bad[key] = serde_json::json!("invalid");
            assert!(
                !serde_json::from_value::<RoleRequest>(bad).is_ok_and(|r| r.validate().is_ok())
            );
        }
        let mut bad = r.clone();
        bad.context.mode = Mode::StrictLive;
        assert_eq!(bad.validate().unwrap_err().code, "capability_missing");
        bad = r;
        bad.member_run_id = Uuid::nil();
        assert!(bad.validate().is_err());
        let mut rules = RoleRules::baseline();
        let hash = rules.content_hash().unwrap();
        assert_eq!(
            hash,
            "09e1b40a1598ab35a5599ea97b075cf29146d4056c92df58137f7ea94f979ee4"
        );
        assert_eq!(hash, RoleRules::baseline().content_hash().unwrap());
        rules.sessions = 19;
        assert!(rules.content_hash().is_err());
    }
}
