//! All member inputs come from explicitly sealed local versions, never from today's source tables.
use super::{
    error::{AppError, Result},
    theme_runs::ThemeRepository,
};
use crate::domain::{
    daily_report::CandidateReport,
    error::DomainError,
    market_features::SecurityFeature,
    market_result::MarketRunRequest,
    member_pools::{FrozenPools, PoolInputs, PreviousMembership, freeze_pools},
    member_request::MemberRunRequest,
    news_result::StoredCandidate,
    selection::Revision,
    theme_evidence::ThemeEvidenceRef,
    theme_result::{ThemeLinkRow, ThemeObservation, ThemeObservationRow, ThemeRun},
};
use std::collections::{BTreeMap, BTreeSet};
use uuid::Uuid;

pub struct MemberEvidenceRows {
    pub observations: Vec<ThemeObservationRow>,
    pub links: Vec<ThemeLinkRow>,
}
pub trait MemberInputRepository: ThemeRepository {
    fn member_evidence_rows(
        &self,
        source: &ThemeRun,
        theme_id: &str,
    ) -> impl Future<Output = Result<MemberEvidenceRows>> + Send;
    fn member_news_rows(
        &self,
        report: &CandidateReport,
        ordinals: &[usize],
    ) -> impl Future<Output = Result<BTreeMap<usize, StoredCandidate>>> + Send;
    fn member_feature_rows(
        &self,
        report: &CandidateReport,
        request: &MarketRunRequest,
        codes: &[String],
    ) -> impl Future<Output = Result<Vec<SecurityFeature>>> + Send;
    fn previous_membership(
        &self,
        id: Uuid,
    ) -> impl Future<Output = Result<PreviousMembership>> + Send;
}
pub struct MemberInputs {
    pub source: ThemeRun,
    pub evidence_report: CandidateReport,
    pub freeze: CandidateReport,
    pub evaluation: CandidateReport,
    pub freeze_market: MarketRunRequest,
    pub evaluation_market: MarketRunRequest,
    pub observations: Vec<ThemeObservationRow>,
    pub links: Vec<ThemeLinkRow>,
    pub news: BTreeMap<usize, StoredCandidate>,
    pub business: BTreeMap<Uuid, Revision>,
    pub freeze_features: Vec<SecurityFeature>,
    pub evaluation_features: Vec<SecurityFeature>,
    pub pools: FrozenPools,
}
fn conflict(field: &str) -> AppError {
    DomainError::new("context_conflict", field, "sealed membership inputs differ").into()
}
pub async fn load_member_inputs(
    store: &impl MemberInputRepository,
    request: &MemberRunRequest,
) -> Result<MemberInputs> {
    request.validate()?;
    let source = store.theme_run(request.evidence_run_id).await?;
    source.validate_read(&source.context)?;
    let evidence_report = store.sealed_report(source.report_id).await?;
    let freeze = store.sealed_report(request.freeze_report_id).await?;
    let evaluation = store.sealed_report(request.evaluation_report_id).await?;
    let freeze_market = store
        .report_request(freeze.id)
        .await?
        .market_request(freeze.id);
    let evaluation_market = store
        .report_request(evaluation.id)
        .await?
        .market_request(evaluation.id);
    let rows = store
        .member_evidence_rows(&source, &request.theme_id)
        .await?;
    let previous = match request.previous_member_run_id {
        Some(id) => Some(store.previous_membership(id).await?),
        None => None,
    };
    let pools = freeze_pools(
        request,
        PoolInputs {
            evidence_run: &source,
            evidence_report: &evidence_report,
            observations: &rows.observations,
            links: &rows.links,
            freeze_report: &freeze,
            evaluation_report: &evaluation,
            freeze_calendar: &freeze_market.calendar,
            previous: previous.as_ref(),
        },
    )?;
    let codes = pools
        .discovery
        .iter()
        .map(|m| m.security_id.clone())
        .chain(
            pools
                .prior_assessments
                .iter()
                .map(|m| m.security_id.clone()),
        )
        .collect::<BTreeSet<_>>()
        .into_iter()
        .collect::<Vec<_>>();
    if codes.len() > request.rules.max_candidates {
        return Err(DomainError::new(
            "capacity_exceeded",
            "member_union",
            "at most 10000 current and prior members",
        )
        .into());
    }
    let freeze_features = store
        .member_feature_rows(&freeze, &freeze_market, &codes)
        .await?;
    let evaluation_features = if freeze.id == evaluation.id {
        freeze_features.clone()
    } else {
        store
            .member_feature_rows(&evaluation, &evaluation_market, &codes)
            .await?
    };
    // Check coordinate compatibility before any qualification or statistics can run.
    crate::domain::member_window::align_window(
        request,
        &freeze,
        &evaluation,
        &freeze_market,
        &evaluation_market,
        &evaluation_features,
        &codes,
    )?;
    let ordinals = rows
        .observations
        .iter()
        .filter_map(|o| match &o.content {
            ThemeObservation::News { observation, .. } => Some(observation.candidate_ordinal),
            _ => None,
        })
        .collect::<BTreeSet<_>>()
        .into_iter()
        .collect::<Vec<_>>();
    let news = store.member_news_rows(&evidence_report, &ordinals).await?;
    let mut business = BTreeMap::new();
    let revisions = rows
        .links
        .iter()
        .filter_map(|l| match l.evidence.evidence {
            ThemeEvidenceRef::BusinessFact { revision_id, .. } => Some(revision_id),
            _ => None,
        })
        .collect::<BTreeSet<_>>();
    if !revisions.is_empty() {
        let source_request = store.theme_request(source.id).await?;
        let context = source_request
            .business_context
            .ok_or_else(|| conflict("business_context"))?;
        let captured = store.load(context.clone()).await?;
        captured.policies.validate_context(&context)?;
        if Some(context.data_version) != source.dataset_id
            || context.as_of != source.context.as_of
            || context.mode != source.context.mode
        {
            return Err(conflict("business_dataset"));
        }
        for revision in captured.relations() {
            if revisions.contains(&revision.id) {
                business.insert(revision.id, revision.clone());
            }
        }
        if business.len() != revisions.len() {
            return Err(conflict("business_frozen_membership"));
        }
    }
    Ok(MemberInputs {
        source,
        evidence_report,
        freeze,
        evaluation,
        freeze_market,
        evaluation_market,
        observations: rows.observations,
        links: rows.links,
        news,
        business,
        freeze_features,
        evaluation_features,
        pools,
    })
}
