use super::{error::Result, market_discovery::MarketRepository, news_discovery::NewsRepository};
use crate::domain::{daily_report::*, m1_job::M1Job};
use uuid::Uuid;
pub trait ReportRepository: NewsRepository + MarketRepository {
    fn create_report_job(
        &self,
        request: &DailyReportRequest,
    ) -> impl Future<Output = Result<M1Job>> + Send;
    fn report_request(&self, job: Uuid) -> impl Future<Output = Result<DailyReportRequest>> + Send;
    fn report_components(&self, job: Uuid) -> impl Future<Output = Result<(Uuid, Uuid)>> + Send;
    fn report_input_quality(
        &self,
        manifest: Uuid,
    ) -> impl Future<Output = Result<ReportInputQuality>> + Send;
    fn start_report(
        &self,
        job: Uuid,
        news: Uuid,
        market: Uuid,
    ) -> impl Future<Output = Result<()>> + Send;
    fn stage_report_news(
        &self,
        job: Uuid,
        contexts: &[NewsMarketContext],
    ) -> impl Future<Output = Result<()>> + Send;
    fn sealed_report(&self, id: Uuid) -> impl Future<Output = Result<CandidateReport>> + Send;
}
pub async fn prepare_report(store: &impl ReportRepository, job: Uuid) -> Result<ReportSummary> {
    let request = store.report_request(job).await?;
    let (news_id, market_id) = store.report_components(job).await?;
    let news = store.news_result(news_id).await?;
    let market = store.market_result(market_id).await?;
    let input = store.manifest(request.input_manifest_id).await?;
    let quality = store.report_input_quality(input.id).await?;
    let (summary, contexts) = summarize(
        &request,
        input.content_hash.as_deref().ok_or_else(|| {
            crate::domain::error::DomainError::invalid("input", "unsealed report input")
        })?,
        &quality,
        &news,
        &market,
    )?;
    store.start_report(job, news_id, market_id).await?;
    for page in contexts.chunks(128) {
        store.stage_report_news(job, page).await?;
    }
    Ok(summary)
}
