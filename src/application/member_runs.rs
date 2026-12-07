use super::{
    error::Result,
    member_inputs::{MemberInputRepository, MemberInputs},
};
use crate::domain::{
    m1_job::M1Job,
    member_core::{CoreInputs, qualify_core},
    member_null::{MemberStop, evaluate_response},
    member_reference::{freeze_references, relative_strength},
    member_request::MemberRunRequest,
    member_response::prepare_responses,
    member_result::*,
    member_state::derive_members,
    member_window::align_window,
    policy::content_hash,
};
use std::collections::BTreeMap;
use uuid::Uuid;

pub trait MemberRepository: MemberInputRepository {
    fn create_member_job(
        &self,
        request: &MemberRunRequest,
    ) -> impl Future<Output = Result<M1Job>> + Send;
    fn member_request(&self, id: Uuid) -> impl Future<Output = Result<MemberRunRequest>> + Send;
    fn start_member_run(
        &self,
        id: Uuid,
        output: &MemberOutputManifest,
    ) -> impl Future<Output = Result<MemberRun>> + Send;
    fn stage_member_observations(
        &self,
        id: Uuid,
        rows: &[MemberObservationRef],
    ) -> impl Future<Output = Result<()>> + Send;
    fn stage_member_pool(
        &self,
        id: Uuid,
        rows: &[FrozenSecurity],
    ) -> impl Future<Output = Result<()>> + Send;
    fn stage_member_links(
        &self,
        id: Uuid,
        rows: &[MemberLinkRef],
    ) -> impl Future<Output = Result<()>> + Send;
    fn stage_member_results(
        &self,
        id: Uuid,
        rows: &[crate::domain::member_state::MemberState],
    ) -> impl Future<Output = Result<()>> + Send;
    fn member_run(&self, id: Uuid) -> impl Future<Output = Result<MemberRun>> + Send;
}
pub struct PreparedMembers {
    pub rows: MemberRows,
    pub output: MemberOutputManifest,
}

// Dropping the async owner (timeout, shutdown, lost lease) also stops its CPU work.
struct CancelComputation(std::sync::Arc<std::sync::atomic::AtomicBool>);
impl Drop for CancelComputation {
    fn drop(&mut self) {
        self.0.store(true, std::sync::atomic::Ordering::Relaxed);
    }
}
pub async fn prepare_members(
    store: &impl MemberRepository,
    id: Uuid,
    stop: tokio::sync::watch::Receiver<bool>,
) -> Result<MemberOutputManifest> {
    let request = store.member_request(id).await?;
    let inputs = super::member_inputs::load_member_inputs(store, &request).await?;
    let cancelled = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
    let _cancel_on_drop = CancelComputation(cancelled.clone());
    let prepared = tokio::task::spawn_blocking(move || {
        let start = std::time::Instant::now();
        let budget =
            std::time::Duration::from_secs(u64::from(request.rules.compute_seconds_budget));
        let prepared = project_members(&request, &inputs, || {
            if cancelled.load(std::sync::atomic::Ordering::Relaxed) || *stop.borrow() {
                Some(MemberStop::Cancelled)
            } else if start.elapsed() >= budget {
                Some(MemberStop::TimeBudget)
            } else {
                None
            }
        })?;
        if cancelled.load(std::sync::atomic::Ordering::Relaxed) || *stop.borrow() {
            return Err(crate::domain::error::DomainError::new(
                "cancelled",
                "members",
                "member computation stopped",
            )
            .into());
        }
        if start.elapsed() >= budget {
            return Err(super::error::AppError::WorkTimeout);
        }
        Ok::<_, super::error::AppError>(prepared)
    })
    .await
    .map_err(|_| {
        crate::domain::error::DomainError::new(
            "computation_failed",
            "members",
            "member computation did not finish",
        )
    })??;
    match prepared.output.summary.null.reason.as_deref() {
        Some("compute_time_budget") => return Err(super::error::AppError::WorkTimeout),
        Some("cancelled") => {
            return Err(crate::domain::error::DomainError::new(
                "cancelled",
                "members",
                "member computation stopped",
            )
            .into());
        }
        _ => {}
    }
    stage_members(store, id, &prepared).await
}
pub fn project_members(
    request: &MemberRunRequest,
    input: &MemberInputs,
    stop: impl FnMut() -> Option<MemberStop>,
) -> Result<PreparedMembers> {
    let references = freeze_references(
        &input.pools,
        input.freeze.session_date,
        &input.freeze_features,
        &request.rules,
    )?;
    let core = qualify_core(
        request,
        &input.pools,
        CoreInputs {
            source: &input.source,
            freeze: &input.freeze,
            evaluation: &input.evaluation,
            calendar: &input.evaluation_market.calendar,
            links: &input.links,
            news: &input.news,
            business: &input.business,
        },
    )?;
    let mut codes = input
        .pools
        .discovery
        .iter()
        .map(|m| m.security_id.clone())
        .chain(
            input
                .pools
                .prior_assessments
                .iter()
                .map(|m| m.security_id.clone()),
        )
        .collect::<Vec<_>>();
    codes.sort();
    codes.dedup();
    let window = align_window(
        request,
        &input.freeze,
        &input.evaluation,
        &input.freeze_market,
        &input.evaluation_market,
        &input.evaluation_features,
        &codes,
    )?;
    let prepared = prepare_responses(&input.pools, &references, &window, &request.rules)?;
    let response = evaluate_response(&prepared, &request.rules, stop)?;
    let strength = relative_strength(
        &codes,
        &references,
        input.evaluation.session_date,
        &input.evaluation_features,
        &request.rules,
    )?;
    let members = derive_members(
        request,
        &input.pools,
        &core,
        &response,
        &strength,
        &input.evaluation,
        &input.evaluation_market.calendar,
    )?;
    let discovery = input
        .pools
        .discovery
        .iter()
        .map(|m| (&m.security_id, m))
        .collect::<BTreeMap<_, _>>();
    let prior = input
        .pools
        .prior_assessments
        .iter()
        .map(|m| (&m.security_id, m))
        .collect::<BTreeMap<_, _>>();
    let formal_exclusions = references
        .formal_exclusions
        .iter()
        .map(|e| (&e.security_id, &e.reason))
        .collect::<BTreeMap<_, _>>();
    let bootstrap_exclusions = references
        .bootstrap_exclusions
        .iter()
        .map(|e| (&e.security_id, &e.reason))
        .collect::<BTreeMap<_, _>>();
    let freeze_hashes = input
        .freeze_features
        .iter()
        .map(|f| Ok((&f.security_id, content_hash(f)?)))
        .collect::<crate::domain::error::Result<BTreeMap<_, _>>>()?;
    let evaluation_hashes = input
        .evaluation_features
        .iter()
        .map(|f| Ok((&f.security_id, content_hash(f)?)))
        .collect::<crate::domain::error::Result<BTreeMap<_, _>>>()?;
    let frozen = codes
        .into_iter()
        .map(|code| FrozenSecurity {
            discovered: discovery.contains_key(&code),
            discovery_link_ids: discovery
                .get(&code)
                .map(|m| m.link_ids.clone())
                .unwrap_or_default(),
            prior: prior.get(&code).copied().cloned(),
            formal_rank: references
                .formal
                .iter()
                .position(|m| m.security_id == code)
                .map(|i| (i + 1) as u16),
            response_rank: references
                .response
                .iter()
                .position(|m| m.security_id == code)
                .map(|i| (i + 1) as u16),
            formal_exclusion: formal_exclusions.get(&code).copied().cloned(),
            bootstrap_exclusion: bootstrap_exclusions.get(&code).copied().cloned(),
            freeze_feature_hash: freeze_hashes.get(&code).cloned(),
            evaluation_feature_hash: evaluation_hashes.get(&code).cloned(),
            security_id: code,
        })
        .collect();
    let observations = input
        .observations
        .iter()
        .map(|o| {
            Ok(MemberObservationRef {
                observation_id: o.id.clone(),
                source_hash: content_hash(&o.content)?,
            })
        })
        .collect::<crate::domain::error::Result<Vec<_>>>()?;
    let links = input
        .links
        .iter()
        .map(|l| {
            Ok(MemberLinkRef {
                link_id: l.id.clone(),
                observation_id: l.observation_id.clone(),
                security_id: l.evidence.security_id.clone(),
                source_hash: content_hash(&l.evidence)?,
            })
        })
        .collect::<crate::domain::error::Result<Vec<_>>>()?;
    let frozen_context = MemberFrozenContext {
        origin: input.pools.origin.clone(),
        evidence_context: input.source.context.clone(),
        freeze_context: crate::domain::daily_report::ReportReadContext {
            as_of: input.freeze.as_of,
            mode: input.freeze.mode,
            input_manifest_id: input.freeze.input_manifest_id,
        },
        evidence_content_hash: input.pools.evidence_content_hash.clone(),
        freeze_report_hash: input.pools.freeze_report_hash.clone(),
        evaluation_report_hash: input.pools.evaluation_report_hash.clone(),
        previous_content_hash: input.pools.previous_content_hash.clone(),
        formal_references: references.formal,
        response_kind: references.response_kind,
        response_references: references.response,
        window: MemberWindowContext::new(&window)?,
    };
    let summary = MemberSummary {
        counts: MemberCounts::from_rows(&members),
        null: response.null,
        limitations: vec![
            "exploratory_only".into(),
            "new_confirmation_starts_at_evaluation".into(),
            "core_is_fact_qualification_not_price_causality".into(),
            "response_is_not_prediction_probability".into(),
            "market_only_does_not_control_industry_or_style".into(),
        ],
    };
    let rows = MemberRows {
        observations,
        links,
        frozen,
        members,
    };
    let output = MemberOutputManifest::new(request, &rows, frozen_context, summary)?;
    Ok(PreparedMembers { rows, output })
}
pub async fn stage_members(
    store: &impl MemberRepository,
    id: Uuid,
    prepared: &PreparedMembers,
) -> Result<MemberOutputManifest> {
    let run = store.start_member_run(id, &prepared.output).await?;
    if !run.sealed {
        for rows in prepared.rows.observations.chunks(128) {
            store.stage_member_observations(id, rows).await?;
        }
        for rows in prepared.rows.frozen.chunks(128) {
            store.stage_member_pool(id, rows).await?;
        }
        for rows in prepared.rows.links.chunks(128) {
            store.stage_member_links(id, rows).await?;
        }
        for rows in prepared.rows.members.chunks(128) {
            store.stage_member_results(id, rows).await?;
        }
    }
    Ok(prepared.output.clone())
}
