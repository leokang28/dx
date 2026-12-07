//! Actual unit-at-a-time first pass agrees with the original uninterrupted collector.
use super::Case;
use dx::{
    application::{
        error::AppError,
        validation_dependencies::ValidationDependencySource,
        validation_input_restoration::ValidationSavedInputReader,
        validation_published_inputs::{
            RestoredValidationPublicationPrefix, ValidationInputPublicationRestoration,
            ValidationPublishedInputQuery, ValidationPublishedInputReader,
            ValidationPublishedInputRepository,
        },
        validation_statistics_registration::ValidationStatisticsQuery,
        validation_threshold::ValidationThresholdSource,
        validation_threshold_agreement::{
            ValidationFrozenThresholdCatalog, ValidationThresholdAgreementCollector,
        },
        validation_threshold_preparation::{
            ValidationThresholdPreparation, prepare_validation_threshold_detection,
        },
        validation_work_plan::{ValidationStatisticsPlan, ValidationStatisticsWork},
    },
    domain::{validation_rules::ValidationRules, validation_scope::ValidationComponent},
    infrastructure::facts::PgStore,
};
use sqlx::PgPool;
use std::sync::{
    Arc,
    atomic::{AtomicBool, Ordering},
};

#[path = "validation_threshold_delay_units.rs"]
mod delay;

fn request<'a>(
    case: &'a Case<'_>,
    plan: &'a ValidationStatisticsPlan,
    unit: usize,
    extra: usize,
) -> ValidationThresholdPreparation<'a> {
    let q = super::calibration::request(case, plan, 0, ValidationComponent::B0Historical);
    ValidationThresholdPreparation {
        protocol_id: q.protocol_id,
        scenario_id: "threshold",
        unit_ordinal: unit,
        plan,
        encoding: q.encoding,
        previous_usage: q.previous_usage,
        reserved_bytes: q.reserved_bytes + extra,
        timeout_seconds: 300,
    }
}

async fn original(store: &PgStore, q: &ValidationThresholdPreparation<'_>) -> Vec<u8> {
    let frozen = ValidationFrozenThresholdCatalog::from_encoding(
        q.encoding,
        q.plan,
        q.scenario_id,
        q.previous_usage.reference_visits,
        q.reserved_bytes,
        &|| Ok(()),
    )
    .unwrap();
    let reader = store
        .published_validation_inputs(
            ValidationPublishedInputQuery {
                statistics: ValidationStatisticsQuery {
                    protocol_id: q.protocol_id,
                    expected: q.encoding,
                    reserved_bytes: q.reserved_bytes
                        + q.plan.retained_bytes()
                        + frozen.retained_bytes(),
                    previous_source_bytes: q.previous_usage.source_bytes,
                    previous_visits: frozen.reference_visits(),
                    timeout_seconds: 300,
                },
                source_index: frozen.source_index(),
            },
            &|| Ok(()),
        )
        .await
        .unwrap();
    let output = {
        let check = || reader.check();
        let inputs = reader.inputs();
        let source = inputs
            .source(
                q.reserved_bytes
                    + q.encoding.retained_bytes()
                    + q.plan.retained_bytes()
                    + frozen.retained_bytes(),
                &check,
            )
            .unwrap();
        let deps =
            ValidationDependencySource::bind(&source, inputs.original().research(), 0, &check)
                .unwrap();
        let dirs = reader.statistics().retained_bytes()
            + reader.saved().retained_bytes()
            + reader.publication().retained_bytes();
        let threshold = ValidationThresholdSource::bind(
            &inputs.registration().document().request().manifest,
            q.scenario_id,
            &source,
            reader.usage().unwrap().reference_visits,
            dirs + deps.retained_bytes(),
            &check,
        )
        .unwrap();
        let mut collector = ValidationThresholdAgreementCollector::new_frozen(
            &threshold,
            &deps,
            &frozen,
            threshold.reference_visits(),
            dirs,
            &check,
        )
        .unwrap();
        let mut restore = ValidationInputPublicationRestoration::new(
            inputs,
            reader.saved(),
            reader.publication(),
            &source,
            &deps,
            collector.retained_bytes().unwrap(),
            &check,
        )
        .unwrap();
        for ordinal in 0..reader.saved().expected_pages() {
            let raw = reader
                .page(
                    ordinal,
                    source.retained_bytes()
                        + deps.retained_bytes()
                        + collector.retained_bytes().unwrap()
                        + restore.retained_bytes(),
                )
                .await
                .unwrap();
            let page = restore
                .accept(&raw, collector.retained_bytes().unwrap(), &check)
                .unwrap();
            assert!(page.published());
            let visits = reader
                .usage()
                .unwrap()
                .reference_visits
                .max(collector.reference_visits());
            let held =
                dirs + raw.retained_bytes() + page.retained_bytes() + restore.retained_bytes();
            let derived = threshold
                .project(
                    page.prepared().evaluation(),
                    visits,
                    held + deps.retained_bytes() + collector.retained_bytes().unwrap(),
                    &check,
                )
                .unwrap();
            collector
                .accept(
                    page.prepared().evaluation(),
                    &derived,
                    derived.reference_visits(),
                    held,
                    &check,
                )
                .unwrap();
        }
        let raw = reader
            .scan(
                source.retained_bytes()
                    + deps.retained_bytes()
                    + collector.retained_bytes().unwrap()
                    + restore.retained_bytes(),
            )
            .await
            .unwrap();
        let RestoredValidationPublicationPrefix::Complete(scan) = restore
            .finish(raw.as_ref(), collector.retained_bytes().unwrap(), &check)
            .unwrap()
        else {
            panic!("actual complete scan")
        };
        let result = collector
            .finish(
                scan.prepared().scan(),
                reader
                    .usage()
                    .unwrap()
                    .reference_visits
                    .max(collector.reference_visits()),
                dirs,
                &check,
            )
            .unwrap();
        serde_json::to_vec(&result).unwrap()
    };
    reader.close().await.unwrap();
    output
}

pub(super) async fn verify(
    pool: &PgPool,
    case: &Case<'_>,
    plan: &ValidationStatisticsPlan,
    reserved: usize,
) {
    let started = std::time::Instant::now();
    let one = sqlx::postgres::PgPoolOptions::new()
        .max_connections(1)
        .connect_with(
            pool.connect_options()
                .as_ref()
                .clone()
                .application_name("dx-threshold-preparation")
                .options([("default_transaction_read_only", "on")]),
        )
        .await
        .unwrap();
    let store = PgStore::for_fixtures(one.clone());
    let units: Vec<_> = plan
        .units()
        .iter()
        .filter(|u| {
            matches!(
                u.work,
                ValidationStatisticsWork::ThresholdDetectionPage { .. }
                    | ValidationStatisticsWork::ThresholdDetectionComplete { .. }
            )
        })
        .collect();
    assert!(!units.is_empty());
    assert_eq!(
        units
            .iter()
            .filter(|u| matches!(
                u.work,
                ValidationStatisticsWork::ThresholdDetectionComplete { .. }
            ))
            .count(),
        1
    );
    let expected = Box::pin(original(
        &store,
        &request(case, plan, units[0].ordinal, reserved),
    ))
    .await;
    let extra = reserved + expected.capacity();
    let mut usage = request(case, plan, units[0].ordinal, extra).previous_usage;
    let mut previous = None;
    let mut complete = None;
    for (index, unit) in units.iter().enumerate() {
        let mut q = request(case, plan, unit.ordinal, extra);
        q.previous_usage = usage;
        let first = Box::pin(prepare_validation_threshold_detection(
            &store,
            q,
            previous.take(),
            &|| Ok(()),
        ))
        .await
        .unwrap();
        assert_eq!(first.unit_ordinal(), unit.ordinal);
        assert_eq!(first.unit_hash(), unit.content_hash);
        assert_eq!(first.scenario_id(), "threshold");
        assert!(first.usage().source_bytes > usage.source_bytes);
        assert!(first.usage().reference_visits > usage.reference_visits);
        assert_eq!(
            first.usage().workspace_peak_bytes,
            ValidationRules::baseline().maximum_frozen_bytes
        );
        if index == 0 && first.population().is_none() {
            Box::pin(delay::reject_incomplete(&store, case, plan, &first, extra)).await;
        }
        let result = if index == 0 {
            // Repeat the same original unit with a strictly higher read prefix. Complete
            // canonical bytes must stay equal even when the numerical state contains visits.
            let content = first.content().to_owned();
            let hash = first.content_hash().to_owned();
            usage = first.usage();
            drop(first);
            let mut q = request(
                case,
                plan,
                unit.ordinal,
                extra + content.capacity() + hash.capacity(),
            );
            q.previous_usage = usage;
            let again = Box::pin(prepare_validation_threshold_detection(
                &store,
                q,
                None,
                &|| Ok(()),
            ))
            .await
            .unwrap();
            assert_eq!(again.content(), content);
            assert_eq!(again.content_hash(), hash);
            assert!(again.usage().source_bytes > usage.source_bytes);
            again
        } else {
            first
        };
        usage = result.usage();
        if matches!(
            unit.work,
            ValidationStatisticsWork::ThresholdDetectionComplete { .. }
        ) {
            assert_eq!(
                serde_json::to_vec(result.population().unwrap()).unwrap(),
                expected,
                "all original numerical results and declared contrasts agree with the uninterrupted first pass"
            );
            assert_eq!(result.input().unwrap().pages().len(), units.len() - 1);
            complete = Some(result);
        } else {
            assert!(result.population().is_none());
            let state = result.into_continuation().unwrap();
            assert_eq!(state.accepted_pages(), index + 1);
            assert_eq!(state.usage(), usage);
            previous = Some(state);
        }
    }
    assert!(previous.is_none());
    let complete = complete.unwrap();
    Box::pin(delay::verify(
        &store, &one, pool, case, plan, &complete, extra,
    ))
    .await;
    // Retain the original assertion after the second pass has borrowed the complete proof.
    assert!(complete.into_continuation().is_none());
    // Real interruption/budget boundaries use only the smallest fixture, without repeating
    // the matrix over the nonempty source or reconstructing any upstream models.
    if units.len() == 1 {
        let mut exhausted = request(case, plan, units[0].ordinal, extra);
        exhausted.previous_usage.source_bytes =
            ValidationRules::baseline().maximum_source_bytes - 1;
        let error = Box::pin(prepare_validation_threshold_detection(
            &store,
            exhausted,
            None,
            &|| Ok(()),
        ))
        .await
        .err()
        .unwrap();
        assert_eq!(error.code(), "capacity_exceeded");
        let later = plan
            .units()
            .iter()
            .find(|u| {
                matches!(
                    u.work,
                    ValidationStatisticsWork::ThresholdDelayComplete { .. }
                )
            })
            .unwrap();
        // The actual delay unit also has a different product set. Selection rejects that
        // frozen-prefix mismatch before checking the work kind; retain the exact reason.
        assert_ne!(later.products, units[0].products);
        let error = Box::pin(prepare_validation_threshold_detection(
            &store,
            request(case, plan, later.ordinal, extra),
            None,
            &|| Ok(()),
        ))
        .await
        .err()
        .unwrap();
        assert!(
            matches!(error, AppError::Domain(ref d) if d.field == "validation_threshold_preparation_prefix"),
            "unexpected rejection: {error:?}"
        );
        for timeout in [false, true] {
            let mut lock = pool.begin().await.unwrap();
            sqlx::query("LOCK TABLE validation_statistics_plan IN ACCESS EXCLUSIVE MODE")
                .execute(&mut *lock)
                .await
                .unwrap();
            let cancelled = Arc::new(AtomicBool::new(false));
            let flag = cancelled.clone();
            let observe = pool.clone();
            let watcher = tokio::spawn(async move {
                tokio::time::timeout(std::time::Duration::from_secs(10), async {
                    loop {
                        let waiting: bool = sqlx::query_scalar("SELECT EXISTS(SELECT 1 FROM pg_stat_activity WHERE datname=current_database() AND application_name='dx-threshold-preparation' AND wait_event_type='Lock')").fetch_one(&observe).await.unwrap();
                        if waiting { if !timeout { flag.store(true, Ordering::SeqCst); } break; }
                        tokio::time::sleep(std::time::Duration::from_millis(10)).await;
                    }
                }).await.unwrap();
            });
            let mut q = request(case, plan, units[0].ordinal, extra);
            q.timeout_seconds = if timeout { 1 } else { 30 };
            let error = Box::pin(prepare_validation_threshold_detection(
                &store,
                q,
                None,
                &|| {
                    if cancelled.load(Ordering::SeqCst) {
                        Err(AppError::WorkTimeout)
                    } else {
                        Ok(())
                    }
                },
            ))
            .await
            .err()
            .unwrap();
            watcher.await.unwrap();
            assert!(matches!(error, AppError::WorkTimeout));
            lock.rollback().await.unwrap();
            let connected: i32 = sqlx::query_scalar("SELECT 1")
                .fetch_one(&one)
                .await
                .unwrap();
            assert_eq!(connected, 1);
        }
    }
    one.close().await;
    eprintln!(
        "threshold actual first-pass preparation: {} original pages plus complete, all original detection/contrasts equal, independent sessions and higher-budget repeat bytes stable; zero-only physical faults={}; elapsed={:.3}s",
        units.len() - 1,
        units.len() == 1,
        started.elapsed().as_secs_f64()
    );
}
