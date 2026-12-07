use super::{
    direct_inputs::*,
    error::{AppError, Result},
};
use crate::domain::{
    direct_inputs::{InputKey, InputScope},
    error::DomainError,
    market_features::{FeatureSet, features},
    market_graph::{GraphResult, graph},
    market_result::*,
    market_rules::MarketCapabilities,
    market_series::{AlignedMarket, MarketObservation, MarketReference, MarketRejection, align},
    record::Payload,
};
use uuid::Uuid;
pub trait MarketRepository: DirectInputRepository {
    fn seal_prepared_market(
        &self,
        run: Uuid,
        output: &MarketOutputManifest,
    ) -> impl Future<Output = Result<MarketRunResult>> + Send;
    fn create_market_run(
        &self,
        request: &MarketRunRequest,
    ) -> impl Future<Output = Result<MarketRun>> + Send;
    fn stage_features(
        &self,
        run: Uuid,
        features: &[crate::domain::market_features::SecurityFeature],
    ) -> impl Future<Output = Result<()>> + Send;
    fn stage_graph(
        &self,
        run: Uuid,
        graph: &GraphResult,
    ) -> impl Future<Output = Result<()>> + Send;
    fn seal_market_run(
        &self,
        run: Uuid,
        features: &FeatureSet,
        graph: &GraphResult,
        capabilities: &MarketCapabilities,
    ) -> impl Future<Output = Result<MarketRunResult>> + Send;
    fn market_result(&self, run: Uuid) -> impl Future<Output = Result<MarketRunResult>> + Send;
}
pub async fn read_market_input(
    store: &impl DirectInputRepository,
    sources: &impl DirectSource,
    request: &MarketRunRequest,
) -> Result<AlignedMarket> {
    request.validate()?;
    let manifest = store.manifest(request.input_manifest_id).await?;
    if !manifest.sealed
        || manifest.plan.as_of != request.as_of
        || manifest.plan.mode != request.mode
    {
        return Err(DomainError::new(
            "context_conflict",
            "input",
            "sealed matching market context required",
        )
        .into());
    }
    let mut observations = Vec::new();
    let mut rejections = Vec::new();
    let mut dates = std::collections::BTreeSet::new();
    let mut complete = true;
    for (ordinal, scope) in manifest.plan.units.iter().enumerate() {
        let InputScope::Market(w) = scope else {
            continue;
        };
        if w.from < request.calendar.from || w.to > request.calendar.to {
            return Err(
                DomainError::invalid("input", "market window outside frozen calendar").into(),
            );
        }
        complete &= w.securities.is_none();
        let mut date = w.from;
        while date < w.to {
            dates.insert(date);
            date = date
                .succ_opt()
                .ok_or_else(|| DomainError::invalid("date", "date overflow"))?;
        }
        let unit = store
            .sealed_unit(manifest.id, ordinal)
            .await?
            .ok_or(AppError::NotFound)?;
        let read_start = std::time::Instant::now();
        let SourceValues::Market(rows) = sources.reread(&unit).await.inspect_err(|error|{
            tracing::warn!(manifest_id=%manifest.id,input_unit=%unit.id,ordinal,code=error.code(),stage="market_source_reread","market input unit failed");
        })? else {
            return Err(DomainError::invalid("source", "unexpected source type").into());
        };
        tracing::info!(manifest_id=%manifest.id,input_unit=%unit.id,ordinal,rows=rows.len(),elapsed_ms=read_start.elapsed().as_millis(),"market input unit verified");
        let mut members = std::collections::BTreeMap::new();
        for (i, m) in unit.capture.members.iter().enumerate() {
            let InputKey::Market(key) = &m.key else {
                return Err(DomainError::invalid("input", "unexpected input key").into());
            };
            let reference = MarketReference {
                input_unit_id: unit.id,
                member_ordinal: i,
                source_content_hash: m.source_content_hash.clone(),
            };
            if let Some(error) = &m.rejection {
                rejections.push(MarketRejection {
                    security_id: key.code.clone(),
                    date: key.time.date(),
                    error: error.clone(),
                    reference,
                });
            } else {
                members.insert(key.clone(), reference);
            }
        }
        for row in rows {
            let Payload::MarketBar(bar) = row.record.fact else {
                return Err(DomainError::invalid("source", "daily bar required").into());
            };
            #[derive(serde::Deserialize)]
            struct Factor {
                adj_factor: Option<String>,
            }
            let raw: Factor = serde_json::from_str(&row.record.raw_payload.text)
                .map_err(|_| DomainError::invalid("factor", "invalid source factor projection"))?;
            let reference = members
                .remove(&row.reference.key)
                .ok_or_else(|| DomainError::invalid("input", "unlisted market row"))?;
            observations.push(MarketObservation {
                security_id: bar.security_id,
                date: bar.session_date,
                close: bar.close.to_string(),
                amount: bar.amount.to_string(),
                adj_factor: raw.adj_factor,
                reference,
            });
        }
        if !members.is_empty() {
            return Err(DomainError::new(
                "source_record_missing",
                "input",
                "missing accepted market keys",
            )
            .into());
        }
        if observations.len() + rejections.len() > 2_610_000 {
            return Err(DomainError::new(
                "capacity_exceeded",
                "market",
                "run exceeds 2610000 references",
            )
            .into());
        }
    }
    if dates.len() != request.calendar.days.len() || dates.iter().ne(request.calendar.days.keys()) {
        return Err(DomainError::invalid(
            "input",
            "market input must cover frozen calendar exactly",
        )
        .into());
    }
    Ok(align(
        &request.calendar,
        observations,
        rejections,
        complete,
    )?)
}
pub async fn prepare_market(
    store: &impl MarketRepository,
    sources: &impl DirectSource,
    request: MarketRunRequest,
) -> Result<(MarketRun, MarketOutputManifest)> {
    let (_tx, stop) = tokio::sync::watch::channel(false);
    prepare_market_with_stop(store, sources, request, stop).await
}
pub async fn prepare_market_with_stop(
    store: &impl MarketRepository,
    sources: &impl DirectSource,
    request: MarketRunRequest,
    mut stop: tokio::sync::watch::Receiver<bool>,
) -> Result<(MarketRun, MarketOutputManifest)> {
    let run = store.create_market_run(&request).await?;
    if run.sealed {
        let result = store.market_result(run.id).await?;
        let output =
            MarketOutputManifest::new(&result.features, &result.graph, &result.capabilities)?;
        return Ok((result.run, output));
    }
    let input = read_market_input(store, sources, &request).await?;
    let cancelled = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(*stop.borrow()));
    let watcher_flag = std::sync::Arc::clone(&cancelled);
    let watcher = tokio::spawn(async move {
        if stop.wait_for(|v| *v).await.is_ok() {
            watcher_flag.store(true, std::sync::atomic::Ordering::Relaxed);
        }
    });
    let worker_flag = std::sync::Arc::clone(&cancelled);
    let (features, graph) = tokio::task::spawn_blocking(move || {
        let features = features(&input, &request.rules, &request.return_policy)?;
        let start = std::time::Instant::now();
        let graph = graph(&features, &request.rules, request.session_date, || {
            worker_flag.load(std::sync::atomic::Ordering::Relaxed)
                || start.elapsed().as_secs() >= request.rules.null_seconds_budget
        })?;
        Ok::<_, DomainError>((features, graph))
    })
    .await
    .map_err(|_| {
        DomainError::new(
            "computation_failed",
            "market",
            "market computation did not finish",
        )
    })??;
    watcher.abort();
    for page in features.features.chunks(128) {
        store.stage_features(run.id, page).await?;
    }
    store.stage_graph(run.id, &graph).await?;
    let mut capabilities = MarketCapabilities::observed_daily(true);
    if features.factor_level != "market_only" {
        capabilities.factor_level = features.factor_level.clone();
    }
    let output = MarketOutputManifest::new(&features, &graph, &capabilities)?;
    Ok((run, output))
}

pub async fn discover_market(
    store: &impl MarketRepository,
    sources: &impl DirectSource,
    request: MarketRunRequest,
) -> Result<MarketRunResult> {
    let (run, output) = prepare_market(store, sources, request).await?;
    store.seal_prepared_market(run.id, &output).await
}
