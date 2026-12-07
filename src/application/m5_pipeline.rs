//! M5 Post-Close Pipeline, Daily Snapshot, Structured Hypothesis & Shadow Parity Repository Port.
use super::error::Result;
use crate::domain::{
    m5_changes::{PostCloseChange, Severity},
    m5_hypothesis::{
        CreateHypothesisRequest, Hypothesis, HypothesisEvaluation, HypothesisStatus, TargetKind,
        UpdateHypothesisRequest,
    },
    m5_snapshot::{
        DailySnapshot, DataQuality, PublishSnapshotRequest, SecurityAttributionEntry,
        ShadowObservation, SnapshotStatus, ThemeSummaryEntry,
    },
    time::Mode,
};
use chrono::{DateTime, NaiveDate, Utc};
use serde::{Deserialize, Serialize};
use uuid::Uuid;

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct SnapshotDateItem {
    pub snapshot_id: Uuid,
    pub trade_date: NaiveDate,
    pub as_of: DateTime<Utc>,
    pub mode: Mode,
    pub snapshot_version: i32,
    pub status: SnapshotStatus,
    pub data_quality: DataQuality,
    pub active_theme_count: usize,
    pub published_at: DateTime<Utc>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct PublishSnapshotResult {
    pub snapshot: DailySnapshot,
    pub evaluations: Vec<HypothesisEvaluation>,
    pub changes: Vec<PostCloseChange>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct ThemeTimelinePoint {
    pub snapshot_id: Uuid,
    pub trade_date: NaiveDate,
    pub as_of: DateTime<Utc>,
    pub mode: Mode,
    pub data_quality: DataQuality,
    pub theme: ThemeSummaryEntry,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct SecurityAttributionView {
    pub snapshot_id: Uuid,
    pub trade_date: NaiveDate,
    pub as_of: DateTime<Utc>,
    pub mode: Mode,
    pub data_quality: DataQuality,
    pub security_id: String,
    pub attribution: Option<SecurityAttributionEntry>,
    pub hypotheses: Vec<Hypothesis>,
}

pub trait M5Repository {
    fn publish_daily_snapshot(
        &self,
        req: &PublishSnapshotRequest,
    ) -> impl Future<Output = Result<PublishSnapshotResult>> + Send;

    fn catch_up_snapshots(
        &self,
        from: NaiveDate,
        to: NaiveDate,
        mode: Mode,
    ) -> impl Future<Output = Result<Vec<PublishSnapshotResult>>> + Send;

    fn list_snapshot_dates(
        &self,
        mode: Option<Mode>,
        limit: usize,
    ) -> impl Future<Output = Result<Vec<SnapshotDateItem>>> + Send;

    fn get_snapshot(
        &self,
        trade_date: Option<NaiveDate>,
        mode: Mode,
        version: Option<i32>,
    ) -> impl Future<Output = Result<DailySnapshot>> + Send;

    fn get_snapshot_by_id(&self, id: Uuid) -> impl Future<Output = Result<DailySnapshot>> + Send;

    fn theme_timeline(
        &self,
        theme_or_episode_id: &str,
        mode: Mode,
        limit: usize,
    ) -> impl Future<Output = Result<Vec<ThemeTimelinePoint>>> + Send;

    fn security_attribution(
        &self,
        security_id: &str,
        trade_date: Option<NaiveDate>,
        mode: Mode,
    ) -> impl Future<Output = Result<SecurityAttributionView>> + Send;

    fn event_detail(
        &self,
        event_id: &str,
    ) -> impl Future<Output = Result<serde_json::Value>> + Send;

    fn create_hypothesis(
        &self,
        req: &CreateHypothesisRequest,
    ) -> impl Future<Output = Result<Hypothesis>> + Send;

    fn list_hypotheses(
        &self,
        status: Option<HypothesisStatus>,
        target_kind: Option<TargetKind>,
        target_id: Option<&str>,
    ) -> impl Future<Output = Result<Vec<Hypothesis>>> + Send;

    fn get_hypothesis(&self, id: Uuid) -> impl Future<Output = Result<Hypothesis>> + Send;

    fn update_hypothesis(
        &self,
        id: Uuid,
        req: &UpdateHypothesisRequest,
    ) -> impl Future<Output = Result<Hypothesis>> + Send;

    fn list_hypothesis_evaluations(
        &self,
        hypothesis_id: Uuid,
        limit: usize,
    ) -> impl Future<Output = Result<Vec<HypothesisEvaluation>>> + Send;

    fn evaluate_hypotheses_for_snapshot(
        &self,
        snapshot_id: Uuid,
    ) -> impl Future<Output = Result<(Vec<HypothesisEvaluation>, Vec<PostCloseChange>)>> + Send;

    fn list_changes(
        &self,
        trade_date: Option<NaiveDate>,
        severity: Option<Severity>,
        limit: usize,
    ) -> impl Future<Output = Result<Vec<PostCloseChange>>> + Send;

    fn verify_replay_parity(
        &self,
        live_snapshot_id: Uuid,
        replay_snapshot_id: Option<Uuid>,
        notes: &str,
    ) -> impl Future<Output = Result<ShadowObservation>> + Send;

    fn list_shadow_observations(
        &self,
        limit: usize,
    ) -> impl Future<Output = Result<Vec<ShadowObservation>>> + Send;
}
