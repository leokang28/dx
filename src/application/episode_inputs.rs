//! Complete local M2 inputs; discovery never reads live sources or future member results.
use super::error::Result;
use crate::domain::{
    daily_report::{CandidateReport, DailyReportRequest, ReportReadContext},
    episode_contract::{EpisodeContext, EpisodeObservation},
    episode_projection::{EpisodeSource, project_episode_source},
    record::Provenance,
    theme_result::{ThemeLinkRow, ThemeObservationRow, ThemeRun},
};
use uuid::Uuid;

pub struct FrozenEpisodeSource {
    pub run: ThemeRun,
    pub report: CandidateReport,
    pub report_request: DailyReportRequest,
    pub business_hash: String,
    pub observations: Vec<ThemeObservationRow>,
    pub links: Vec<ThemeLinkRow>,
}

impl FrozenEpisodeSource {
    pub fn project(&self, context: &EpisodeContext) -> Result<Vec<EpisodeObservation>> {
        Ok(project_episode_source(
            context,
            EpisodeSource {
                run: &self.run,
                report: &self.report,
                business_hash: &self.business_hash,
                observations: &self.observations,
                links: &self.links,
                // M1 source adapters use source security IDs. Mixed synthetic business facts
                // are rejected by the domain projection instead of relabelled as source data.
                provenance: Provenance::Source,
            },
        )?)
    }
}

pub trait EpisodeSourceRepository {
    fn episode_source(
        &self,
        id: Uuid,
        context: &ReportReadContext,
    ) -> impl Future<Output = Result<FrozenEpisodeSource>> + Send;
}
