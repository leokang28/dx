//! Frozen threshold binding reuses the existing real catalog, complete plan and source.
use dx::application::{
    error::AppError,
    validation_dependencies::ValidationDependencySource,
    validation_evaluation_pages::ValidationEvaluationProgress,
    validation_evaluation_source::ValidationEvaluationSource,
    validation_manifest::ValidationScenarioKind,
    validation_product_catalog::{ValidationCatalogProduct, ValidationProductCatalog},
    validation_statistics_encoding::ValidationStatisticsEncoding,
    validation_threshold::ValidationThresholdSource,
    validation_threshold_agreement::{
        ValidationFrozenThresholdCatalog, ValidationThresholdAgreementCollector,
    },
    validation_work_plan::ValidationStatisticsPlan,
};
use dx::domain::validation_hypotheses::ValidationHypothesisScope;
use std::sync::atomic::{AtomicUsize, Ordering};

pub(super) fn verify(
    catalog: &ValidationProductCatalog<'_, '_>,
    encoding: &ValidationStatisticsEncoding,
    plan: &ValidationStatisticsPlan,
    source: &ValidationEvaluationSource<'_>,
    dependencies: &ValidationDependencySource<'_>,
    reserved: usize,
) {
    let start = std::time::Instant::now();
    let mut verified = 0;
    for scenario in &catalog.request().manifest.scenarios {
        if !matches!(
            scenario.evaluation,
            ValidationScenarioKind::Threshold { .. }
        ) {
            continue;
        }
        let make =
            |bytes, visits, check: &(dyn Fn() -> dx::application::error::Result<()> + Sync)| {
                ValidationFrozenThresholdCatalog::from_encoding(
                    encoding,
                    plan,
                    &scenario.scenario_id,
                    visits,
                    bytes,
                    check,
                )
            };
        let frozen = make(reserved, encoding.reference_visits(), &|| Ok(())).unwrap();
        assert_eq!(frozen.catalog_hash(), catalog.content_hash());
        assert_eq!(frozen.plan_hash(), plan.content_hash());
        assert_eq!(frozen.statistics_hash(), encoding.content_hash());
        let declared = &catalog.scopes()[frozen.scope_index()];
        assert_eq!(
            declared.scope,
            ValidationHypothesisScope::ScenarioTest {
                scenario_id: scenario.scenario_id.clone()
            }
        );
        assert_eq!(declared.input_sources, [frozen.source_index()]);
        assert_eq!(
            frozen
                .contrasts()
                .iter()
                .map(|p| (p.candidate, p.baseline))
                .collect::<Vec<_>>(),
            declared.contrasts
        );
        assert_eq!(
            catalog.products()[frozen.scope_product_index()],
            ValidationCatalogProduct::ScopeResult {
                scope_index: frozen.scope_index()
            }
        );
        for p in frozen.contrasts() {
            assert_eq!(
                catalog.products()[p.product_index],
                ValidationCatalogProduct::PairedTest {
                    scope_index: frozen.scope_index(),
                    candidate: p.candidate,
                    baseline: p.baseline
                }
            );
        }
        let held =
            reserved + encoding.retained_bytes() + plan.retained_bytes() + frozen.retained_bytes();
        let threshold = ValidationThresholdSource::bind(
            &catalog.request().manifest,
            &scenario.scenario_id,
            source,
            frozen.reference_visits(),
            held,
            &|| Ok(()),
        )
        .unwrap();
        let prefix = threshold.reference_visits();
        let live = ValidationThresholdAgreementCollector::new(
            &threshold,
            dependencies,
            catalog,
            prefix,
            held,
            &|| Ok(()),
        )
        .unwrap()
        .into_continuation();
        let stored = ValidationThresholdAgreementCollector::new_frozen(
            &threshold,
            dependencies,
            &frozen,
            prefix,
            held + live.retained_bytes().unwrap(),
            &|| Ok(()),
        )
        .unwrap()
        .into_continuation();
        assert_eq!(
            serde_json::to_vec(&live).unwrap(),
            serde_json::to_vec(&stored).unwrap()
        );
        let prefix = live.reference_visits().max(stored.reference_visits());
        let stored_bytes = stored.retained_bytes().unwrap();
        let from_live = live
            .resume_frozen(
                &threshold,
                dependencies,
                &frozen,
                prefix,
                held + stored_bytes,
                &|| Ok(()),
            )
            .unwrap();
        let from_stored = stored
            .resume(
                &threshold,
                dependencies,
                catalog,
                prefix,
                held + from_live.retained_bytes().unwrap(),
                &|| Ok(()),
            )
            .unwrap();
        assert_eq!(from_live.accepted_pages(), 0);
        assert_eq!(from_stored.accepted_pages(), 0);
        if source.view().plan.input_pages().is_empty() {
            let scan = ValidationEvaluationProgress::new(source)
                .unwrap()
                .finish(&|| Ok(()))
                .unwrap();
            let visits = from_live
                .reference_visits()
                .max(from_stored.reference_visits());
            let first = from_live
                .finish(
                    &scan,
                    visits,
                    held + from_stored.retained_bytes().unwrap(),
                    &|| Ok(()),
                )
                .unwrap();
            let second = from_stored
                .finish(
                    &scan,
                    visits,
                    held + from_live.retained_bytes().unwrap() + first.retained_bytes(),
                    &|| Ok(()),
                )
                .unwrap();
            assert_eq!(
                serde_json::to_vec(&first).unwrap(),
                serde_json::to_vec(&second).unwrap()
            );
        }
        assert_eq!(
            serde_json::to_vec(&from_live.into_continuation()).unwrap(),
            serde_json::to_vec(&from_stored.into_continuation()).unwrap()
        );
        drop(threshold);
        drop(frozen);
        // Boundary variants share the smallest real source; nonempty sources only prove the binding.
        if source.view().plan.input_pages().is_empty() {
            assert_eq!(
                make(usize::MAX, encoding.reference_visits(), &|| Ok(()))
                    .unwrap_err()
                    .code(),
                "capacity_exceeded"
            );
            assert!(make(reserved, encoding.reference_visits() - 1, &|| Ok(())).is_err());
            let calls = AtomicUsize::new(0);
            make(reserved, encoding.reference_visits(), &|| {
                calls.fetch_add(1, Ordering::SeqCst);
                Ok(())
            })
            .unwrap();
            let total = calls.load(Ordering::SeqCst);
            for failure in [1, total / 2, total] {
                let calls = AtomicUsize::new(0);
                let error = make(reserved, encoding.reference_visits(), &|| {
                    if calls.fetch_add(1, Ordering::SeqCst) + 1 == failure {
                        Err(AppError::WorkTimeout)
                    } else {
                        Ok(())
                    }
                })
                .unwrap_err();
                assert!(matches!(error, AppError::WorkTimeout));
            }
        }
        verified += 1;
    }
    assert!(
        verified > 0,
        "the existing physical fixture includes a threshold scenario"
    );
    eprintln!(
        "frozen threshold catalog: {verified} actual scopes, all directed products and exact live/frozen state/rebinding preserved; pages={} elapsed={:.3}s",
        source.view().plan.input_pages().len(),
        start.elapsed().as_secs_f64()
    );
}
