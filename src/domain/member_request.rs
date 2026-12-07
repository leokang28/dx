use super::{
    daily_report::ReportReadContext,
    error::{DomainError, Result},
    member_rules::MemberRules,
    policy::content_hash,
    replay::RetryPolicy,
    time::{Mode, validate_timestamp},
};
use serde::{Deserialize, Serialize};
use uuid::Uuid;
fn retry() -> RetryPolicy {
    RetryPolicy {
        unit_timeout_seconds: 300,
        progress_timeout_seconds: 360,
        ..Default::default()
    }
}
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct MemberRunRequest {
    pub intent_key: String,
    pub evidence_run_id: Uuid,
    pub theme_id: String,
    pub freeze_report_id: Uuid,
    pub evaluation_report_id: Uuid,
    pub evaluation_context: ReportReadContext,
    pub previous_member_run_id: Option<Uuid>,
    pub rules: MemberRules,
    pub numeric_environment: String,
    #[serde(default = "retry")]
    pub retry: RetryPolicy,
}
impl MemberRunRequest {
    fn validate_shape(&self) -> Result<()> {
        self.rules.validate()?;
        self.retry.validate()?;
        validate_timestamp(self.evaluation_context.as_of, "as_of")?;
        if self.intent_key.trim().is_empty()
            || self.intent_key.len() > 128
            || [
                self.evidence_run_id,
                self.freeze_report_id,
                self.evaluation_report_id,
                self.evaluation_context.input_manifest_id,
            ]
            .iter()
            .any(Uuid::is_nil)
            || self.previous_member_run_id.is_some_and(|id| id.is_nil())
            || self.theme_id.len() != 64
            || !self
                .theme_id
                .bytes()
                .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
        {
            return Err(DomainError::invalid(
                "member_request",
                "bounded intent and explicit source identities required",
            ));
        }
        if self.evaluation_context.mode != Mode::Exploratory {
            return Err(DomainError::new(
                "capability_missing",
                "mode",
                "M1-derived membership supports exploratory only",
            ));
        }
        Ok(())
    }
    pub fn validate(&self) -> Result<()> {
        self.validate_shape()?;
        if self.numeric_environment != env!("DX_NUMERIC_ENV") {
            return Err(DomainError::new(
                "context_conflict",
                "numeric_environment",
                "registered computation environment differs",
            ));
        }
        Ok(())
    }
    /// Reconstitution checks retain the recorded ABI; execution still calls validate().
    pub(crate) fn validate_recorded(&self) -> Result<()> {
        self.validate_shape()?;
        if !super::episode_contract::digest(&self.numeric_environment) {
            return Err(DomainError::new(
                "context_conflict",
                "numeric_environment",
                "recorded numeric environment digest required",
            ));
        }
        Ok(())
    }
    pub fn business_hash(&self) -> Result<String> {
        self.validate()?;
        self.business_hash_recorded(env!("DX_BUILD_FINGERPRINT"))
    }
    pub(crate) fn business_hash_recorded(&self, build: &str) -> Result<String> {
        self.validate_recorded()?;
        if !super::episode_contract::digest(build) {
            return Err(DomainError::invalid(
                "member_build",
                "recorded build digest required",
            ));
        }
        content_hash(&(
            self.evidence_run_id,
            &self.theme_id,
            self.freeze_report_id,
            self.evaluation_report_id,
            &self.evaluation_context,
            self.previous_member_run_id,
            self.rules.content_hash()?,
            &self.numeric_environment,
            build,
        ))
    }
    pub fn request_hash(&self) -> Result<String> {
        content_hash(&(self.business_hash()?, &self.retry))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn request() -> MemberRunRequest {
        MemberRunRequest {
            intent_key: "synthetic-member-contract".into(),
            evidence_run_id: Uuid::from_u128(1),
            theme_id: "a".repeat(64),
            freeze_report_id: Uuid::from_u128(2),
            evaluation_report_id: Uuid::from_u128(3),
            evaluation_context: ReportReadContext {
                as_of: "2026-11-17T08:00:00Z".parse().unwrap(),
                mode: Mode::Exploratory,
                input_manifest_id: Uuid::from_u128(4),
            },
            previous_member_run_id: None,
            rules: MemberRules::baseline(),
            numeric_environment: env!("DX_NUMERIC_ENV").into(),
            retry: retry(),
        }
    }
    #[test]
    fn run_identity_separates_frozen_business_from_retry_intent() {
        let r = request();
        let mut repeated = r.clone();
        repeated.intent_key = "independent".into();
        assert_eq!(
            r.business_hash().unwrap(),
            repeated.business_hash().unwrap()
        );
        assert_eq!(r.request_hash().unwrap(), repeated.request_hash().unwrap());
        repeated.retry.max_attempts += 1;
        assert_eq!(
            r.business_hash().unwrap(),
            repeated.business_hash().unwrap()
        );
        assert_ne!(r.request_hash().unwrap(), repeated.request_hash().unwrap());
        repeated.previous_member_run_id = Some(Uuid::from_u128(5));
        assert_ne!(
            r.business_hash().unwrap(),
            repeated.business_hash().unwrap()
        );
        let mut different = r.clone();
        different.freeze_report_id = Uuid::from_u128(6);
        assert_ne!(
            r.business_hash().unwrap(),
            different.business_hash().unwrap()
        );
    }
    #[test]
    fn explicit_valid_context_and_registered_rules_are_required() {
        let r = request();
        let value = serde_json::to_value(&r).unwrap();
        for (key, bad) in [
            ("intent_key", serde_json::json!(" ")),
            ("evidence_run_id", serde_json::json!(Uuid::nil())),
            ("theme_id", serde_json::json!("wrong")),
            ("numeric_environment", serde_json::json!("other")),
            ("previous_member_run_id", serde_json::json!(Uuid::nil())),
        ] {
            let mut changed = value.clone();
            changed[key] = bad;
            assert!(
                serde_json::from_value::<MemberRunRequest>(changed)
                    .unwrap()
                    .validate()
                    .is_err()
            );
        }
        let mut strict = r.clone();
        strict.evaluation_context.mode = Mode::StrictLive;
        assert_eq!(strict.validate().unwrap_err().code, "capability_missing");
        let mut bad = value.clone();
        bad["evaluation_context"]["as_of"] = serde_json::json!("2000-01-01T00:00:00.000000001Z");
        assert!(
            serde_json::from_value::<MemberRunRequest>(bad)
                .unwrap()
                .validate()
                .is_err()
        );
        let mut unknown = value;
        unknown["probability"] = serde_json::json!(0.7);
        assert!(serde_json::from_value::<MemberRunRequest>(unknown).is_err());
    }
}
