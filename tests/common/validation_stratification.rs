//! Actual raw day inputs reuse two existing complete/empty publications and readonly single pools.
use super::*;
use dx::{
    application::{
        comparison_market_sources::ComparisonMarketRepository,
        comparison_price_sources::ComparisonPriceRepository,
        comparison_runs::ComparisonRegistration, error::AppError,
        research_queries::ResearchQueryRepository,
        validation_evaluation_source::ValidationEvaluationSource,
        validation_stratification::ValidationStratificationDay,
    },
    domain::{
        policy::content_hash,
        validation_rules::ValidationRules,
        validation_stratification::{ValidationStrataBoundaries, ValidationStratumBand},
    },
};
use std::sync::atomic::{AtomicUsize, Ordering};

pub(super) async fn assert_day(
    pool: &PgPool,
    reg: &ComparisonRegistration,
    source: &ValidationEvaluationSource<'_>,
    ordinal: usize,
) {
    let task_pool = pool.clone();
    let request = reg.request().clone();
    let (prices, market, other_prices) = tokio::spawn(async move {
        let reader = PgStore::new(task_pool);
        let prices = reader
            .comparison_price_day(&request, ordinal)
            .await
            .unwrap();
        let market = reader
            .comparison_market_day(&request, ordinal)
            .await
            .unwrap();
        let mut later = request.original.request().unwrap();
        later.read_as_of += chrono::Duration::microseconds(1);
        let other = reader.research_view(&later).await.unwrap();
        let mut changed = request;
        changed.original = other.context;
        let other_prices = reader
            .comparison_price_day(&changed, ordinal)
            .await
            .unwrap();
        (prices, market, other_prices)
    })
    .await
    .unwrap();
    let manifest = super::validation_evaluation::manifest(source.view(), false);
    let request = super::validation_planning_inventory::protocol(&manifest)
        .normalized()
        .unwrap();
    let before = serde_json::to_vec(&(&prices, &market)).unwrap();
    let count = AtomicUsize::new(0);
    let result =
        ValidationStratificationDay::prepare(&request, source, &prices, &market, 37, 0, &|| {
            count.fetch_add(1, Ordering::SeqCst);
            Ok(())
        })
        .unwrap();
    assert_eq!(result.source_hash(), source.content_hash());
    assert_eq!(result.request_hash(), content_hash(&request).unwrap());
    assert_eq!(result.original_day().ordinal, ordinal);
    assert_eq!(result.candidates().len(), prices.candidates().len());
    assert_eq!(result.candidates().len(), result.original_day().candidates);
    let original_market = market.features().unwrap();
    assert_eq!(
        result.market(),
        original_market
            .cells
            .iter()
            .find(|c| c.key == "market_proxy_momentum_5")
            .unwrap()
    );
    let bounds = ValidationStrataBoundaries::new(&request.release.stratification).unwrap();
    assert_eq!(
        result.market_band(),
        bounds.market(&result.market().value).unwrap()
    );
    for historical in [result.historical_regime(), result.historical_industry()] {
        assert_eq!(historical.status, "unsupported");
        assert_eq!(historical.band, ValidationStratumBand::Unknown);
    }
    let date = prices
        .context()
        .trigger_at
        .with_timezone(&chrono_tz::Asia::Shanghai)
        .date_naive();
    for (value, original) in result.candidates().iter().zip(prices.candidates()) {
        assert_eq!(value.sample_id, original.sample_id);
        assert_eq!(value.snapshot_id, original.snapshot_id);
        assert_eq!(value.population_member, original.population_member);
        assert_eq!(value.members_hash, content_hash(&original.members).unwrap());
        // Independent original B1 projection, including original missing/rejected amounts.
        let input = prices.price_input(&original.sample_id).unwrap();
        let amounts: Vec<_> = input
            .securities
            .iter()
            .map(|s| {
                s.observations
                    .iter()
                    .find(|o| o.session_date == date)
                    .and_then(|o| o.amount_cny.as_deref())
            })
            .collect();
        assert_eq!(value.liquidity, bounds.liquidity(&amounts).unwrap());
        let missing: Vec<_> = input
            .securities
            .iter()
            .zip(&amounts)
            .filter(|(_, a)| a.is_none())
            .map(|(s, _)| s.security_id.as_str())
            .collect();
        assert_eq!(
            value
                .missing_members
                .iter()
                .map(|m| m.security_id.as_str())
                .collect::<Vec<_>>(),
            missing
        );
    }
    let encoded = serde_json::to_vec(&result).unwrap();
    assert!(result.retained_bytes() >= encoded.len());
    let repeat =
        ValidationStratificationDay::prepare(&request, source, &prices, &market, 0, 0, &|| Ok(()))
            .unwrap();
    assert_eq!(encoded, serde_json::to_vec(&repeat).unwrap());
    let max = ValidationRules::baseline().maximum_visits;
    let used = result.reference_visits() - 37;
    assert_eq!(
        ValidationStratificationDay::prepare(
            &request,
            source,
            &prices,
            &market,
            max - used,
            0,
            &|| Ok(())
        )
        .unwrap()
        .reference_visits(),
        max
    );
    assert_eq!(
        ValidationStratificationDay::prepare(
            &request,
            source,
            &prices,
            &market,
            max - used + 1,
            0,
            &|| Ok(())
        )
        .unwrap_err()
        .code(),
        "capacity_exceeded"
    );
    let callbacks = count.load(Ordering::SeqCst);
    for stop in [0, callbacks / 2, callbacks - 1] {
        count.store(0, Ordering::SeqCst);
        assert_eq!(
            ValidationStratificationDay::prepare(
                &request,
                source,
                &prices,
                &market,
                37,
                0,
                &|| {
                    if count.fetch_add(1, Ordering::SeqCst) == stop {
                        Err(AppError::WorkTimeout)
                    } else {
                        Ok(())
                    }
                }
            )
            .unwrap_err()
            .code(),
            "work_timeout"
        );
    }
    for reserved in [usize::MAX, ValidationRules::baseline().maximum_frozen_bytes] {
        assert_eq!(
            ValidationStratificationDay::prepare(
                &request,
                source,
                &prices,
                &market,
                0,
                reserved,
                &|| Ok(())
            )
            .unwrap_err()
            .code(),
            "capacity_exceeded"
        );
    }
    assert_eq!(
        ValidationStratificationDay::prepare(
            &request,
            source,
            &other_prices,
            &market,
            0,
            0,
            &|| Ok(())
        )
        .unwrap_err()
        .code(),
        "context_conflict"
    );
    let mut changed = request.clone();
    changed.manifest.final_holdout_fold_id = "not-original".into();
    assert!(
        ValidationStratificationDay::prepare(&changed, source, &prices, &market, 0, 0, &|| Ok(()))
            .is_err()
    );
    let mut changed = request.clone();
    changed.release.stratification.market_return_5_boundaries[0] = "-0.01".into();
    let updated =
        ValidationStratificationDay::prepare(&changed, source, &prices, &market, 0, 0, &|| Ok(()))
            .unwrap();
    assert_ne!(updated.request_hash(), result.request_hash());
    assert_ne!(updated.content_hash(), result.content_hash());
    assert_eq!(updated.source_hash(), result.source_hash());
    assert_eq!(serde_json::to_vec(&(&prices, &market)).unwrap(), before);
}
