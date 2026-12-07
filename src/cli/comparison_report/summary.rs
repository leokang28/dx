use super::{integrity::*, models::Models, wire::*};
use crate::{
    application::{comparison_queries::ComparisonView, comparison_work_plan::ComparisonWorkKind},
    domain::{
        comparison_delay::COMPARISON_DELAY_VERSION,
        comparison_detection::COMPARISON_DETECTION_VERSION, episode_contract::digest,
        policy::content_hash, research_capabilities::ResearchBaseline,
        research_partitions::ResearchStage,
    },
};
use anyhow::{Result, ensure};
use chrono::{DateTime, NaiveDate, Utc};
use serde::Serialize;

#[derive(Serialize)]
pub(super) struct SamplePoint {
    pub(super) sample_id: String,
    pub(super) trigger_at: DateTime<Utc>,
}
#[derive(Serialize)]
pub(super) struct SummaryCheck {
    policy_hash: String,
    schema_hash: String,
    track: crate::domain::research_request::ResearchTrack,
    source_dates: Vec<NaiveDate>,
    identities: Vec<ComparisonDetectorIdentity>,
    plan_hash: String,
    expected_input_hash: String,
    input_hash: String,
    pub(super) model_set_hash: String,
    registered_samples: usize,
}
impl SummaryCheck {
    pub(super) fn new(
        view: &ComparisonView,
        models: &Models,
        payload: &ComparisonSummaryPayload,
    ) -> Result<Self> {
        context(view, &payload.context, &payload.index)?;
        let body = &payload.summary;
        ensure!(
            !view.partial
                && matches!(payload.index.unit.work, ComparisonWorkKind::Summary)
                && body.version == "m4-comparison-summary-preparation-v1"
                && body.job_id == view.context.job_id
                && body.header_hash == view.context.header_hash
                && body.unit == payload.index.unit
                && body.source_content_hash == payload.index.content_hash
                && digest(&body.model_set_hash)
                && body.original_counts == view.original.counts
                && Some(&body.training_publication) == models.training.as_ref(),
            "comparison_report_summary_context"
        );
        models.publications(&body.model_publications)?;
        let pages: Vec<_> = view
            .units
            .iter()
            .filter(|u| matches!(u.unit.work, ComparisonWorkKind::Prediction { .. }))
            .collect();
        ensure!(
            body.prediction_publications.len() == pages.len(),
            "comparison_report_summary_pages"
        );
        for (publication, index) in body.prediction_publications.iter().zip(pages) {
            indexed_publication(view, publication, index)?;
        }
        let detection = &body.detection;
        let delay = &body.delay;
        root(detection, COMPARISON_DETECTION_VERSION, true)?;
        root(delay, COMPARISON_DELAY_VERSION, true)?;
        let count = view.original.counts.registered;
        ensure!(
            detection.declared_sample_count == count
                && delay.registered_samples == count
                && detection.schema_hash == view.cohorts.model_schema_hash
                && detection.track == view.original.configuration.track
                && delay.detection_summary_hash == detection.content_hash
                && !detection.research_eligible
                && !delay.research_eligible
                && delay.event_lead_lag.is_none()
                && delay.event_lead_lag_reason == "no_event_onset_evidence"
                && detection.detectors.len() == 8
                && delay.detectors.len() == 8
                && detection.source_dates.windows(2).all(|w| w[0] < w[1]),
            "comparison_report_summary_binding"
        );
        let expected_policy = crate::domain::comparison_trigger::ComparisonTriggerPolicy::new(
            &view.original.configuration.target,
            &view.configuration.score_threshold,
            view.configuration.outcome_event.as_ref(),
            &view.configuration.rules,
        )?;
        ensure!(
            detection.policy_hash == expected_policy.content_hash(),
            "comparison_report_summary_policy"
        );
        let baselines = [
            ResearchBaseline::B0,
            ResearchBaseline::B0,
            ResearchBaseline::B1,
            ResearchBaseline::B2,
            ResearchBaseline::B3,
            ResearchBaseline::B4,
            ResearchBaseline::B5,
            ResearchBaseline::B6,
        ];
        let mut identities = Vec::with_capacity(8);
        for ((detector, delayed), baseline) in detection
            .detectors
            .iter()
            .zip(&delay.detectors)
            .zip(baselines)
        {
            let identity = &detector.identity;
            let model = &models.entries[&baseline];
            ensure!(
                identity.baseline == baseline
                    && identity.model_hash == model.model_hash
                    && identity.tuning_hash == model.tuning_hash
                    && identity.original_capability == view.cohorts.model_capabilities[&baseline]
                    && identity == delayed
                    && detector.total.all.registered == count
                    && detector.days.keys().copied().collect::<Vec<_>>() == detection.source_dates,
                "comparison_report_detector_binding"
            );
            scope(&detector.total, count)?;
            for day in detector.days.values() {
                scope(day, count)?;
            }
            identities.push(identity.clone());
        }
        ensure!(
            delay.episodes.len() <= count
                && delay
                    .episodes
                    .windows(2)
                    .all(|w| w[0].episode_id < w[1].episode_id),
            "comparison_report_delay_episodes"
        );
        let mut registered = 0usize;
        for episode in &delay.episodes {
            ensure!(
                episode.registered <= count
                    && episode.population <= episode.registered
                    && episode.scopes.iter().all(|s| s.detectors.len() == 8),
                "comparison_report_delay_denominator"
            );
            registered = registered
                .checked_add(episode.registered)
                .ok_or_else(|| anyhow::anyhow!("comparison_report_delay_denominator"))?;
        }
        ensure!(registered == count, "comparison_report_delay_denominator");
        Ok(Self {
            policy_hash: detection.policy_hash.clone(),
            schema_hash: detection.schema_hash.clone(),
            track: detection.track,
            source_dates: detection.source_dates.clone(),
            identities,
            plan_hash: detection.plan_hash.clone(),
            input_hash: detection.plan_hash.clone(),
            expected_input_hash: detection.input_hash.clone(),
            model_set_hash: body.model_set_hash.clone(),
            registered_samples: count,
        })
    }
    pub(super) fn accept(&mut self, sample: &ComparisonBoundTriggerSample) -> Result<()> {
        self.input_hash = content_hash(&(
            COMPARISON_DETECTION_VERSION,
            &self.input_hash,
            sample.ordinal,
            sample
                .triggers
                .iter()
                .map(|r| &r.content_hash)
                .collect::<Vec<_>>(),
        ))?;
        Ok(())
    }
    pub(super) fn finish(&self, points: &[SamplePoint]) -> Result<()> {
        ensure!(
            points.len() == self.registered_samples
                && self.input_hash == self.expected_input_hash
                && self.plan_hash
                    == content_hash(&(
                        COMPARISON_DETECTION_VERSION,
                        &self.policy_hash,
                        &self.schema_hash,
                        self.track,
                        points,
                        &self.source_dates,
                        &self.identities
                    ))?,
            "comparison_report_summary_complete_input"
        );
        Ok(())
    }
}
fn scope(value: &ComparisonDetectionScopes, maximum: usize) -> Result<()> {
    ensure!(
        value.stages.keys().copied().collect::<Vec<_>>() == ResearchStage::ALL
            && value.all.registered <= maximum
            && value.outside_partitions.registered <= maximum
            && value
                .stages
                .values()
                .all(|v| v.counts.registered <= maximum),
        "comparison_report_detection_scopes"
    );
    let expected = value
        .stages
        .values()
        .try_fold(value.outside_partitions.registered, |n, v| {
            n.checked_add(v.counts.registered)
        })
        .ok_or_else(|| anyhow::anyhow!("comparison_report_detection_scopes"))?;
    ensure!(
        value.all.registered == expected,
        "comparison_report_detection_scopes"
    );
    Ok(())
}
