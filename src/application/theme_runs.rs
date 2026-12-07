//! Project only frozen local evidence; no source rereads or network calls are needed.
use super::{daily_report::ReportRepository, error::Result, reading::InputRepository};
use crate::domain::{
    error::DomainError,
    m1_job::M1Job,
    theme_evidence::{MAX_THEME_LINKS, ThemeOrigin},
    theme_market::project_market_groups,
    theme_news::project_news_candidate,
    theme_result::*,
};
use chrono::{DateTime, Utc};
use uuid::Uuid;

/// An explicit source capability for the local-only CLI execution path. The
/// shared worker still owns leasing and publication; accidental rereads fail.
pub struct FrozenEvidenceOnly;
impl super::direct_inputs::DirectSource for FrozenEvidenceOnly {
    async fn capture(
        &self,
        _: &crate::domain::direct_inputs::InputScope,
    ) -> Result<crate::domain::direct_inputs::CapturedUnit> {
        Err(DomainError::new(
            "capability_missing",
            "source",
            "this execution accepts frozen local evidence only",
        )
        .into())
    }
    async fn reread(
        &self,
        _: &super::direct_inputs::StoredUnit,
    ) -> Result<super::direct_inputs::SourceValues> {
        Err(DomainError::new(
            "capability_missing",
            "source",
            "this execution accepts frozen local evidence only",
        )
        .into())
    }
}

pub trait ThemeRepository: ReportRepository + InputRepository {
    fn create_theme_job(
        &self,
        request: &ThemeRunRequest,
    ) -> impl Future<Output = Result<M1Job>> + Send;
    fn theme_request(&self, id: Uuid) -> impl Future<Output = Result<ThemeRunRequest>> + Send;
    fn market_observed_at(
        &self,
        report: Uuid,
    ) -> impl Future<Output = Result<DateTime<Utc>>> + Send;
    fn start_theme_run(
        &self,
        id: Uuid,
        output: &ThemeOutputManifest,
    ) -> impl Future<Output = Result<ThemeRun>> + Send;
    fn stage_theme_observations(
        &self,
        id: Uuid,
        rows: &[ThemeObservationRow],
    ) -> impl Future<Output = Result<()>> + Send;
    fn stage_theme_links(
        &self,
        id: Uuid,
        rows: &[ThemeLinkRow],
    ) -> impl Future<Output = Result<()>> + Send;
    fn theme_run(&self, id: Uuid) -> impl Future<Output = Result<ThemeRun>> + Send;
}

pub struct PreparedTheme {
    pub observations: Vec<ThemeObservationRow>,
    pub links: Vec<ThemeLinkRow>,
    pub output: ThemeOutputManifest,
}

pub async fn project_theme(
    store: &impl ThemeRepository,
    request: &ThemeRunRequest,
) -> Result<PreparedTheme> {
    request.validate()?;
    let report = store.sealed_report(request.report_id).await?;
    request.context.validate_report(&report)?;
    let news = store.news_result(report.news_run_id).await?;
    let market = store.market_result(report.market_run_id).await?;
    if news.candidates.len() > 10000 || market.features.features.len() > 10000 {
        return Err(DomainError::new(
            "capacity_exceeded",
            "theme_input",
            "source candidate budget exceeded",
        )
        .into());
    }
    let mut observations = Vec::new();
    let mut links = Vec::new();
    for candidate in &news.candidates {
        let projection = project_news_candidate(
            report.id,
            request.context.as_of,
            request.context.mode,
            candidate,
        )?;
        let observation = ThemeObservationRow::new(ThemeObservation::News {
            news_run_id: report.news_run_id,
            observation: projection.observation,
        })?;
        append(&mut observations, &mut links, observation, projection.links)?;
        tokio::task::yield_now().await;
    }
    let market = project_market_groups(
        report.id,
        &request.context,
        store.market_observed_at(report.id).await?,
        &market.run,
        &market.graph,
        &market.capabilities,
    )?;
    let mut by_group = std::collections::BTreeMap::new();
    for link in market.links {
        let ThemeOrigin::MarketGroup { group_id } = &link.origin else {
            unreachable!("market projection");
        };
        by_group
            .entry(group_id.clone())
            .or_insert_with(Vec::new)
            .push(link);
    }
    for group in market.observations {
        let ThemeOrigin::MarketGroup { group_id } = &group.origin else {
            unreachable!("market projection");
        };
        let group_links = by_group.remove(group_id).unwrap_or_default();
        let observation = ThemeObservationRow::new(ThemeObservation::Group {
            market_run_id: report.market_run_id,
            observation: group,
        })?;
        append(&mut observations, &mut links, observation, group_links)?;
        tokio::task::yield_now().await;
    }
    let business = super::theme_evidence::read_business_evidence(
        store,
        request.business_context.clone(),
        &request.context,
    )
    .await?;
    if business.links.len() > 10000 {
        return Err(DomainError::new(
            "capacity_exceeded",
            "business_observations",
            "at most 10000 business observations",
        )
        .into());
    }
    for link in business.links {
        let observation =
            ThemeObservationRow::new(ThemeObservation::Business { link: link.clone() })?;
        append(&mut observations, &mut links, observation, vec![link])?;
        tokio::task::yield_now().await;
    }
    observations.sort_by(|a, b| a.id.cmp(&b.id));
    links.sort_by(|a, b| a.id.cmp(&b.id));
    let summary = ThemeSummary {
        counts: ThemeCounts::from_rows(&observations, &links),
        market: ThemeMarketSummary {
            status: market.status,
            graph_status: market.graph_status,
            null_status: market.null_status,
            null_reason: market.null_reason,
        },
        business: ThemeBusinessSummary {
            status: business.status,
            dataset_hash: business.dataset_hash,
            provenance: business.provenance,
            non_business_relations: business.non_business_relations,
            excluded_relations: business.excluded_relations,
            retracted_relations: business.retracted_relations,
            unavailable_evidence_relations: business.unavailable_evidence_relations,
            source_selection_conflicts: business.source_selection_conflicts,
            limitations: business.limitations,
        },
        limitations: vec![
            "exploratory_only".into(),
            "links_are_not_causal_attribution".into(),
            "group_members_not_independently_validated".into(),
        ],
    };
    let output = ThemeOutputManifest::new(request, &observations, &links, summary)?;
    Ok(PreparedTheme {
        observations,
        links,
        output,
    })
}
fn append(
    observations: &mut Vec<ThemeObservationRow>,
    links: &mut Vec<ThemeLinkRow>,
    observation: ThemeObservationRow,
    evidence: Vec<crate::domain::theme_evidence::ThemeLinkEvidence>,
) -> Result<()> {
    if observations.len() >= MAX_THEME_OBSERVATIONS
        || links.len() + evidence.len() > MAX_THEME_LINKS
    {
        return Err(DomainError::new(
            "capacity_exceeded",
            "theme_output",
            "evidence output budget exceeded",
        )
        .into());
    }
    for e in evidence {
        links.push(ThemeLinkRow::new(&observation, e)?);
    }
    observations.push(observation);
    Ok(())
}
pub async fn prepare_theme(store: &impl ThemeRepository, id: Uuid) -> Result<ThemeOutputManifest> {
    let request = store.theme_request(id).await?;
    let prepared = project_theme(store, &request).await?;
    let run = store.start_theme_run(id, &prepared.output).await?;
    if !run.sealed {
        for page in prepared.observations.chunks(128) {
            store.stage_theme_observations(id, page).await?;
        }
        for page in prepared.links.chunks(128) {
            store.stage_theme_links(id, page).await?;
        }
    }
    Ok(prepared.output)
}
