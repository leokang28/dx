//! Consumer checks reuse existing small complete/empty publications; cross-128 rules are unit tested.
use super::*;
use dx::{
    application::{
        comparison_market_sources::ComparisonMarketRepository,
        comparison_model_restoration::RestoredComparisonModels,
        comparison_prediction_publication::ComparisonPredictionReadRepository,
        comparison_price_sources::ComparisonPriceRepository,
        comparison_queries::ComparisonQueryRepository,
        comparison_runs::{ComparisonRegistration, ComparisonRepository},
        error::AppError,
        research_runs::ResearchRepository,
        validation_dependencies::ValidationDependencySource,
        validation_evaluation_pages::ValidationEvaluationProgress,
        validation_evaluation_source::ValidationEvaluationSource,
        validation_strata_population::ValidationStrataCollector,
        validation_stratification::ValidationStratificationDay,
    },
    domain::{policy::content_hash, validation_rules::ValidationRules},
};
use std::sync::atomic::{AtomicUsize, Ordering};

pub(super) async fn assert_population(
    pool: &PgPool,
    writer: &PgPool,
    reg: &ComparisonRegistration,
    source: &ValidationEvaluationSource<'_>,
    models: &RestoredComparisonModels,
) {
    let reader = PgStore::new(pool.clone());
    // Reuse the exact physical publication/models while covering a complete threshold manifest.
    // The original caller's source is unchanged; no second upstream job or population is created.
    let mut request = super::validation_planning_inventory::protocol(
        &super::validation_threshold::manifest(source.view()),
    )
    .normalized()
    .unwrap();
    // This fixture now verifies complete physical registration and response recovery.
    // Freeze its integration budget before building the parent; never rewrite a saved retry.
    request.retry.unit_timeout_seconds = 300;
    request.retry.progress_timeout_seconds = 300;
    // Optional scenes remain in the full output; history is explicitly required despite missing evidence.
    request
        .release
        .required_scenario_ids
        .retain(|id| id == "main");
    request
        .release
        .required_strata
        .push(dx::domain::validation_release::ValidationRequiredStratum::HistoricalIndustry);
    let request = request.normalized().unwrap();
    let origin = reader
        .comparison_fixed_origin(&source.view().context)
        .await
        .unwrap();
    let bound = ValidationEvaluationSource::bind(
        &request.manifest,
        "main",
        &origin,
        models,
        &ValidationRules::baseline(),
        source.retained_bytes(),
        &|| Ok(()),
    )
    .unwrap();
    let source = &bound;
    let original = Box::new(
        reader
            .research_registration(source.view().original.context.job_id)
            .await
            .unwrap(),
    );
    let dependencies = ValidationDependencySource::bind(source, &original, 0, &|| Ok(())).unwrap();
    let mut selected =
        ValidationStrataCollector::new(&request, source, &dependencies, 0, 0, &|| Ok(())).unwrap();
    let mut repeated = ValidationStrataCollector::new(
        &request,
        source,
        &dependencies,
        0,
        selected.retained_bytes().unwrap(),
        &|| Ok(()),
    )
    .unwrap();
    let missing = ValidationStrataCollector::new(
        &request,
        source,
        &dependencies,
        0,
        selected.retained_bytes().unwrap() + repeated.retained_bytes().unwrap(),
        &|| Ok(()),
    )
    .unwrap();
    let missing_bytes = missing.retained_bytes().unwrap();
    let max = ValidationRules::baseline().maximum_frozen_bytes;
    let mut visits = selected
        .reference_visits()
        .max(repeated.reference_visits())
        .max(missing.reference_visits());
    assert!(
        ValidationStrataCollector::new(
            &request,
            source,
            &dependencies,
            visits,
            usize::MAX,
            &|| Ok(())
        )
        .is_err()
    );
    let original_hash = content_hash(&(&original, reg.header())).unwrap();
    let total_days = serde_json::to_value(reg.header()).unwrap()["days"]
        .as_array()
        .unwrap()
        .len();
    for ordinal in 0..total_days {
        let pool = pool.clone();
        let req = reg.request().clone();
        let (prices, market) = tokio::spawn(async move {
            let reader = PgStore::new(pool);
            let prices = reader.comparison_price_day(&req, ordinal).await.unwrap();
            let market = reader.comparison_market_day(&req, ordinal).await.unwrap();
            (prices, market)
        })
        .await
        .unwrap();
        let material_bytes = serde_json::to_vec(&(&prices, &market)).unwrap().len();
        let day = ValidationStratificationDay::prepare(
            &request,
            source,
            &prices,
            &market,
            visits,
            dependencies.retained_bytes()
                + selected.retained_bytes().unwrap()
                + repeated.retained_bytes().unwrap()
                + missing_bytes,
            &|| Ok(()),
        )
        .unwrap();
        visits = day.reference_visits();
        let before = selected.fingerprint().unwrap();
        assert!(selected.accept_day(&day, visits, max, &|| Ok(())).is_err());
        assert!(
            selected
                .accept_day(&day, visits - 1, material_bytes, &|| Ok(()))
                .is_err()
        );
        assert_eq!(selected.fingerprint().unwrap(), before);
        let calls = AtomicUsize::new(0);
        repeated
            .accept_day(
                &day,
                visits,
                material_bytes + selected.retained_bytes().unwrap() + missing_bytes,
                &|| {
                    calls.fetch_add(1, Ordering::SeqCst);
                    Ok(())
                },
            )
            .unwrap();
        let last = calls.load(Ordering::SeqCst) - 1;
        calls.store(0, Ordering::SeqCst);
        assert_eq!(
            selected
                .accept_day(
                    &day,
                    visits,
                    material_bytes + repeated.retained_bytes().unwrap() + missing_bytes,
                    &|| {
                        if calls.fetch_add(1, Ordering::SeqCst) == last {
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
        assert_eq!(selected.fingerprint().unwrap(), before);
        visits = visits.max(repeated.reference_visits());
        selected
            .accept_day(
                &day,
                visits,
                material_bytes + repeated.retained_bytes().unwrap() + missing_bytes,
                &|| Ok(()),
            )
            .unwrap();
        visits = selected.reference_visits();
        assert!(
            selected
                .accept_day(&day, visits, material_bytes, &|| Ok(()))
                .is_err()
        );
        assert_eq!(selected.accepted_days(), ordinal + 1);
        let mut other = request.clone();
        other.random_seed = "fedcba9876543210".into();
        let mut wrong = ValidationStrataCollector::new(
            &other,
            source,
            &dependencies,
            visits,
            material_bytes
                + day.retained_bytes()
                + selected.retained_bytes().unwrap()
                + repeated.retained_bytes().unwrap()
                + missing_bytes,
            &|| Ok(()),
        )
        .unwrap();
        assert!(
            wrong
                .accept_day(&day, wrong.reference_visits(), material_bytes, &|| Ok(()))
                .is_err()
        );
    }
    let mut scan = ValidationEvaluationProgress::new(source).unwrap();
    let mut calibrations = super::validation_release_calibrations::FullCalibrations::new(source);
    let mut expected = Vec::new();
    for ordinal in 0..source.view().plan.input_pages().len() {
        let prediction =
            super::comparison_pages::page(&reader, reg, source.view(), models, ordinal).await;
        let publication = reader
            .comparison_prediction_publication(reg, models, &prediction.prediction, 0)
            .await
            .unwrap();
        let input = reader.comparison_input_page(reg, ordinal).await.unwrap();
        let page = scan
            .accept(
                &input,
                &prediction,
                &publication,
                dependencies.retained_bytes()
                    + selected.retained_bytes().unwrap()
                    + repeated.retained_bytes().unwrap()
                    + missing_bytes,
                &|| Ok(()),
            )
            .unwrap();
        drop((input, prediction, publication));
        calibrations.accept(
            &page,
            dependencies.retained_bytes()
                + selected.retained_bytes().unwrap()
                + repeated.retained_bytes().unwrap()
                + missing_bytes,
        );
        let before = selected.fingerprint().unwrap();
        assert!(
            selected
                .accept_page(&page, visits, max, &|| Ok(()))
                .is_err()
        );
        assert_eq!(selected.fingerprint().unwrap(), before);
        let calls = AtomicUsize::new(0);
        repeated
            .accept_page(
                &page,
                visits,
                selected.retained_bytes().unwrap() + missing_bytes,
                &|| {
                    calls.fetch_add(1, Ordering::SeqCst);
                    Ok(())
                },
            )
            .unwrap();
        let last = calls.load(Ordering::SeqCst) - 1;
        calls.store(0, Ordering::SeqCst);
        assert_eq!(
            selected
                .accept_page(
                    &page,
                    visits,
                    repeated.retained_bytes().unwrap() + missing_bytes,
                    &|| {
                        if calls.fetch_add(1, Ordering::SeqCst) == last {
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
        assert_eq!(selected.fingerprint().unwrap(), before);
        visits = visits.max(repeated.reference_visits());
        selected
            .accept_page(
                &page,
                visits,
                repeated.retained_bytes().unwrap() + missing_bytes,
                &|| Ok(()),
            )
            .unwrap();
        visits = selected.reference_visits();
        assert!(selected.accept_page(&page, visits, 0, &|| Ok(())).is_err());
        for row in page.rows() {
            expected.push((
                row.original().sample_id.clone(),
                row.content_hash().to_owned(),
                row.original().dependency.combined_group_id.clone(),
            ));
        }
    }
    let scan = scan.finish(&|| Ok(())).unwrap();
    let complete_calibrations = calibrations.finish(
        &scan,
        dependencies.retained_bytes()
            + selected.retained_bytes().unwrap()
            + repeated.retained_bytes().unwrap()
            + missing_bytes,
    );
    drop(calibrations);
    assert!(
        missing.finish(&scan, visits, 0, &|| Ok(())).is_err(),
        "even an empty population requires original days"
    );
    let before = selected.fingerprint().unwrap();
    let held = repeated.retained_bytes().unwrap() + missing_bytes;
    assert!(selected.finish(&scan, visits, max, &|| Ok(())).is_err());
    assert_eq!(selected.fingerprint().unwrap(), before);
    let calls = AtomicUsize::new(0);
    let result = selected
        .finish(&scan, visits, held, &|| {
            calls.fetch_add(1, Ordering::SeqCst);
            Ok(())
        })
        .unwrap();
    let last = calls.load(Ordering::SeqCst) - 1;
    calls.store(0, Ordering::SeqCst);
    assert_eq!(
        selected
            .finish(&scan, visits, held + result.retained_bytes(), &|| {
                if calls.fetch_add(1, Ordering::SeqCst) == last {
                    Err(AppError::WorkTimeout)
                } else {
                    Ok(())
                }
            })
            .unwrap_err()
            .code(),
        "work_timeout"
    );
    assert_eq!(selected.fingerprint().unwrap(), before);
    let repeat = repeated
        .finish(
            &scan,
            visits,
            selected.retained_bytes().unwrap() + missing_bytes + result.retained_bytes(),
            &|| Ok(()),
        )
        .unwrap();
    assert_eq!(
        serde_json::to_vec(&result).unwrap(),
        serde_json::to_vec(&repeat).unwrap()
    );
    assert_eq!(result.request_hash(), content_hash(&request).unwrap());
    assert_eq!(result.dependency_source_hash(), dependencies.content_hash());
    assert_eq!(
        result.scan().original_counts(),
        &source.view().original.counts
    );
    assert_eq!(result.scan().page_chain_hash(), scan.page_chain_hash());
    assert_eq!(result.days().len(), total_days);
    assert_eq!(result.rows().len(), expected.len());
    for (row, (sample, hash, group)) in result.rows().iter().zip(&expected) {
        assert_eq!(
            &result.days()[row.day_ordinal].candidates[row.candidate_ordinal].sample_id,
            sample
        );
        assert_eq!(&row.original_row_hash, hash);
        assert_eq!(&row.original_group_id, group);
    }
    assert_eq!(result.purposes().len(), 5);
    assert_eq!(
        result
            .purposes()
            .values()
            .map(|p| p.registered)
            .sum::<usize>(),
        source.view().original.counts.registered
    );
    assert_eq!(
        content_hash(&(&original, reg.header())).unwrap(),
        original_hash
    );
    let (statistics, plan) = super::validation_strata_inventory::assert_complete(
        &request,
        source,
        &dependencies,
        &result,
        models,
        &complete_calibrations,
        selected.retained_bytes().unwrap()
            + repeated.retained_bytes().unwrap()
            + missing_bytes
            + repeat.retained_bytes(),
    );
    super::validation_statistics_storage::verify(writer, statistics, Some(plan.into())).await;
}
