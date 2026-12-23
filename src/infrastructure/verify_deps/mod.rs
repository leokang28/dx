//! Zero-side-effect external data & service conformance verifier (`dx verify-deps`, RFC-0008 §4).
mod db_checks;
mod runner;
mod service_checks;
#[cfg(test)]
mod tests;

pub use db_checks::{verify_concept_catalog_db, verify_market_db_contract};
pub use runner::{run_verify_deps, verify_l2_extract_conformance};
pub use service_checks::{verify_news_feed_conformance, verify_rag_pit_conformance};

use crate::infrastructure::{
    deploy_config::CapabilityBinding,
    http_client::{OutboundHttpClient, OutboundRetryPolicy, redact_secrets},
};
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use std::time::Duration;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum VerifyCheckStatus {
    Pass,
    Warn,
    Fail,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct VerifyCheckItem {
    pub domain: String,
    pub capability: String,
    pub status: VerifyCheckStatus,
    pub detail: String,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct VerifyDepsReport {
    pub overall: VerifyCheckStatus,
    pub deploy_profile: String,
    pub checked_at: DateTime<Utc>,
    pub passed: usize,
    pub warned: usize,
    pub failed: usize,
    pub checks: Vec<VerifyCheckItem>,
}

impl VerifyDepsReport {
    pub fn from_checks(deploy_profile: &str, checks: Vec<VerifyCheckItem>) -> Self {
        let passed = checks
            .iter()
            .filter(|c| c.status == VerifyCheckStatus::Pass)
            .count();
        let warned = checks
            .iter()
            .filter(|c| c.status == VerifyCheckStatus::Warn)
            .count();
        let failed = checks
            .iter()
            .filter(|c| c.status == VerifyCheckStatus::Fail)
            .count();
        let overall = if failed > 0 {
            VerifyCheckStatus::Fail
        } else if warned > 0 {
            VerifyCheckStatus::Warn
        } else {
            VerifyCheckStatus::Pass
        };
        Self {
            overall,
            deploy_profile: deploy_profile.to_string(),
            checked_at: Utc::now(),
            passed,
            warned,
            failed,
            checks,
        }
    }
}

pub(super) fn client_from_binding(
    binding: &CapabilityBinding,
) -> Result<OutboundHttpClient, String> {
    let url = binding
        .url
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .ok_or_else(|| "missing url for enabled capability".to_string())?;
    if let Some(ref tok_env) = binding.token_env
        && !tok_env.trim().is_empty()
        && binding.resolved_token().is_none()
    {
        return Err(format!("required token env '{tok_env}' is unset or empty"));
    }
    let auth = binding.to_outbound_auth();
    let policy = OutboundRetryPolicy {
        timeout: Duration::from_secs(binding.timeout_secs.clamp(2, 30)),
        max_retries: 0,
        base_backoff: Duration::from_millis(200),
        cb_threshold: 5,
        cb_cooldown: Duration::from_secs(10),
    };
    OutboundHttpClient::new(url, auth, policy).map_err(|e| redact_secrets(&e.to_string()))
}

pub(super) fn percent_encode(s: &str) -> String {
    let mut out = String::with_capacity(s.len() + 8);
    for b in s.bytes() {
        match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => {
                out.push(b as char);
            }
            _ => out.push_str(&format!("%{b:02X}")),
        }
    }
    out
}
