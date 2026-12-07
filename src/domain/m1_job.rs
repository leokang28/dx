//! Typed M1 durable work, isolated from the M0 replay contract.
use super::{direct_inputs::InputPlan, replay::RetryPolicy};
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use uuid::Uuid;

pub fn capture_retry() -> RetryPolicy {
    RetryPolicy {
        unit_timeout_seconds: 60,
        progress_timeout_seconds: 180,
        ..Default::default()
    }
}
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CaptureJobRequest {
    pub intent_key: String,
    pub plan: InputPlan,
    #[serde(default = "capture_retry")]
    pub retry: RetryPolicy,
}
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct M1Job {
    pub id: Uuid,
    pub kind: String,
    pub manifest_id: Uuid,
    pub state: String,
    pub checkpoint: usize,
    pub total_units: usize,
    pub generation: i64,
    pub attempt_count: i32,
    pub retry: RetryPolicy,
    pub build_fingerprint: String,
    pub deadline_at: DateTime<Utc>,
    pub last_error: Option<String>,
}
#[derive(Clone, Debug)]
pub struct M1Lease {
    pub job: M1Job,
    pub owner_token: Uuid,
}
#[derive(Clone, Debug)]
pub enum M1Commit {
    InputUnit(Uuid),
    InputManifest,
    NewsRun {
        id: Uuid,
        similarities: super::news_similarity::SimilarityResult,
    },
    MarketRun {
        id: Uuid,
        output: Box<super::market_result::MarketOutputManifest>,
    },
    Report {
        id: Uuid,
        summary: Box<super::daily_report::ReportSummary>,
    },
    ThemeRun {
        id: Uuid,
        output: Box<super::theme_result::ThemeOutputManifest>,
    },
    MemberRun {
        id: Uuid,
        output: Box<super::member_result::MemberOutputManifest>,
    },
    EpisodeRun {
        id: Uuid,
        output: Box<super::episode_tracking::EpisodeStep>,
    },
    StateRun {
        id: Uuid,
        output: Box<super::state_tracking::StateResult>,
    },
    OutcomeRun {
        id: Uuid,
        output: Box<super::outcome_result::OutcomeResult>,
    },
}
