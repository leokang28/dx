//! Context-bound actual sample bodies; exclusion projections retain their source batch.
use super::facts::PgStore;
use crate::application::{
    error::{AppError, Result},
    research_pages::*,
    research_persistence::ResearchPersistenceRepository,
    research_queries::ResearchQueryRepository,
};
use std::time::Duration;

impl ResearchPageRepository for PgStore {
    async fn research_sample_page(
        &self,
        request: &ResearchPageRequest,
    ) -> Result<ResearchSamplePage> {
        request.validate()?;
        tokio::time::timeout(Duration::from_secs(120), async {
            let view = self.research_fixed_view(&request.context).await?;
            let batch = self
                .research_batch(request.context.job_id, request.batch)
                .await?;
            ResearchSamplePage::new(&view, batch)
        })
        .await
        .map_err(|_| AppError::WorkTimeout)?
    }
    async fn research_exclusion_page(
        &self,
        request: &ResearchPageRequest,
    ) -> Result<ResearchExclusionPage> {
        request.validate()?;
        tokio::time::timeout(Duration::from_secs(120), async {
            let view = self.research_fixed_view(&request.context).await?;
            let batch = self
                .research_batch(request.context.job_id, request.batch)
                .await?;
            let page = ResearchSamplePage::new(&view, batch)?;
            ResearchExclusionPage::from_samples(&view, &page)
        })
        .await
        .map_err(|_| AppError::WorkTimeout)?
    }
}
