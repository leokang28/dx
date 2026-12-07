use super::{
    error::{DomainError, Result},
    policy::ReadContext,
    record::required,
    time::validate_timestamp,
};
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use uuid::Uuid;

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RetryPolicy {
    pub lease_seconds: u32,
    pub heartbeat_seconds: u32,
    pub unit_timeout_seconds: u32,
    pub progress_timeout_seconds: u32,
    pub max_attempts: u32,
    pub total_timeout_seconds: u32,
    pub backoff_seconds: u32,
    pub max_backoff_seconds: u32,
}
impl Default for RetryPolicy {
    fn default() -> Self {
        Self {
            lease_seconds: 30,
            heartbeat_seconds: 5,
            unit_timeout_seconds: 10,
            progress_timeout_seconds: 60,
            max_attempts: 3,
            total_timeout_seconds: 3600,
            backoff_seconds: 1,
            max_backoff_seconds: 30,
        }
    }
}
impl RetryPolicy {
    pub fn validate(&self) -> Result<()> {
        if !(3..=300).contains(&self.lease_seconds)
            || self.heartbeat_seconds == 0
            || self.heartbeat_seconds.saturating_mul(2) >= self.lease_seconds
            || !(1..=300).contains(&self.unit_timeout_seconds)
            || self.progress_timeout_seconds < self.unit_timeout_seconds
            || self.progress_timeout_seconds > 3600
            || !(1..=10).contains(&self.max_attempts)
            || self.total_timeout_seconds < self.lease_seconds
            || self.total_timeout_seconds > 86400
            || self.backoff_seconds == 0
            || self.max_backoff_seconds < self.backoff_seconds
            || self.max_backoff_seconds > 300
        {
            return Err(DomainError::invalid(
                "retry",
                "invalid bounded lease, heartbeat, work, progress or retry budget",
            ));
        }
        Ok(())
    }
}
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct JobRequest {
    pub idempotency_key: String,
    pub context: ReadContext,
    pub range_start: DateTime<Utc>,
    pub range_end: DateTime<Utc>,
    #[serde(default)]
    pub retry: RetryPolicy,
    pub expected_build: Option<String>,
}
impl JobRequest {
    pub fn validate(&self) -> Result<()> {
        required(&self.idempotency_key, "idempotency_key")?;
        self.context.validate()?;
        self.retry.validate()?;
        validate_timestamp(self.range_start, "range_start")?;
        validate_timestamp(self.range_end, "range_end")?;
        if self.idempotency_key.len() > 200
            || self.range_start > self.range_end
            || self.context.as_of > self.range_start
            || self
                .range_end
                .signed_duration_since(self.range_start)
                .num_days()
                > 365
        {
            return Err(DomainError::invalid(
                "range",
                "bounded range and planning as_of <= range_start required",
            ));
        }
        Ok(())
    }
}
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct FrozenRun {
    pub request: JobRequest,
    pub ticks: Vec<DateTime<Utc>>,
    pub build_fingerprint: String,
    pub dataset_hash: String,
}
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Job {
    pub quality_summary: Option<serde_json::Value>,
    pub id: Uuid,
    pub state: String,
    pub checkpoint: u32,
    pub tick_count: u32,
    pub attempt_count: u32,
    pub generation: i64,
    pub deadline_at: DateTime<Utc>,
    pub last_error: Option<String>,
    pub empty_result: Option<bool>,
    pub frozen: FrozenRun,
}

#[derive(Clone, Debug)]
pub struct Lease {
    pub job: Job,
    pub owner_token: Uuid,
    pub generation: i64,
}

pub fn retry_delay_seconds(policy: &RetryPolicy, attempt: u32, seed: u64) -> u32 {
    let multiplier = 1_u32
        .checked_shl(attempt.saturating_sub(1).min(30))
        .unwrap_or(u32::MAX);
    let base = policy
        .backoff_seconds
        .saturating_mul(multiplier)
        .min(policy.max_backoff_seconds);
    let floor = (base / 2).max(1);
    floor + (seed % u64::from(base - floor + 1)) as u32
}
