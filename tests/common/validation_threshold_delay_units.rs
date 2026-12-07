//! Full original delay versus independent fixed-unit preparations, using one existing source.
use super::*;
use dx::application::{
    validation_threshold_preparation::{
        PreparedValidationThresholdDetection, prepare_validation_threshold_delay,
    },
    validation_threshold_statistics::ValidationThresholdDelayCollector,
};

async fn original(
    store: &PgStore,
    q: &ValidationThresholdPreparation<'_>,
    first: &PreparedValidationThresholdDetection,
) -> Vec<u8> {
    let reserved = q.reserved_bytes + first.retained_bytes();
    let frozen = ValidationFrozenThresholdCatalog::from_encoding(
        q.encoding,
        q.plan,
        q.scenario_id,
        q.previous_usage.reference_visits,
        reserved,
        &|| Ok(()),
    )
    .unwrap();
    let reader = store
        .published_validation_inputs(
            ValidationPublishedInputQuery {
                statistics: ValidationStatisticsQuery {
                    protocol_id: q.protocol_id,
                    expected: q.encoding,
                    reserved_bytes: reserved + q.plan.retained_bytes() + frozen.retained_bytes(),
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
                reserved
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
        let mut collector = ValidationThresholdDelayCollector::new(
            first.population().unwrap().detection(),
            &deps,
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
            drop(raw);
            assert!(page.published());
            let visits = reader
                .usage()
                .unwrap()
                .reference_visits
                .max(collector.reference_visits());
            let held = dirs + page.retained_bytes() + restore.retained_bytes();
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

pub(super) async fn reject_incomplete(
    store: &PgStore,
    case: &Case<'_>,
    plan: &ValidationStatisticsPlan,
    first: &PreparedValidationThresholdDetection,
    extra: usize,
) {
    let unit = plan
        .units()
        .iter()
        .find(|u| matches!(u.work, ValidationStatisticsWork::ThresholdDelayPage { .. }))
        .unwrap();
    let mut q = request(case, plan, unit.ordinal, extra);
    q.previous_usage = first.usage();
    let error = Box::pin(prepare_validation_threshold_delay(
        store,
        q,
        first,
        None,
        &|| Ok(()),
    ))
    .await
    .err()
    .unwrap();
    assert!(
        matches!(error, AppError::Domain(ref d) if d.field == "validation_threshold_delay_detection_complete"),
        "{error:?}"
    );
}

pub(super) async fn verify(
    store: &PgStore,
    one: &PgPool,
    pool: &PgPool,
    case: &Case<'_>,
    plan: &ValidationStatisticsPlan,
    first: &PreparedValidationThresholdDetection,
    reserved: usize,
) {
    let started = std::time::Instant::now();
    let units: Vec<_> = plan
        .units()
        .iter()
        .filter(|u| {
            matches!(
                u.work,
                ValidationStatisticsWork::ThresholdDelayPage { .. }
                    | ValidationStatisticsWork::ThresholdDelayComplete { .. }
            )
        })
        .collect();
    assert_eq!(units.len(), first.input().unwrap().pages().len() + 1);
    let mut q = request(case, plan, units[0].ordinal, reserved);
    q.previous_usage = first.usage();
    let expected = Box::pin(original(store, &q, first)).await;
    let extra = reserved + expected.capacity();
    let mut usage = first.usage();
    let mut previous = None;
    for (index, unit) in units.iter().enumerate() {
        let mut q = request(case, plan, unit.ordinal, extra);
        q.previous_usage = usage;
        let prepared = Box::pin(prepare_validation_threshold_delay(
            store,
            q,
            first,
            previous.take(),
            &|| Ok(()),
        ))
        .await
        .unwrap();
        assert_eq!(prepared.unit_ordinal(), unit.ordinal);
        assert_eq!(prepared.unit_hash(), unit.content_hash);
        assert_eq!(prepared.scenario_id(), first.scenario_id());
        assert_eq!(prepared.detection_unit_ordinal(), first.unit_ordinal());
        assert_eq!(prepared.detection_preparation_hash(), first.content_hash());
        assert!(prepared.usage().source_bytes > usage.source_bytes);
        assert!(prepared.usage().reference_visits > usage.reference_visits);
        assert_eq!(
            prepared.usage().workspace_peak_bytes,
            ValidationRules::baseline().maximum_frozen_bytes
        );
        let result = if index == 0 {
            let content = prepared.content().to_owned();
            let hash = prepared.content_hash().to_owned();
            usage = prepared.usage();
            drop(prepared);
            let mut q = request(
                case,
                plan,
                unit.ordinal,
                extra + content.capacity() + hash.capacity(),
            );
            q.previous_usage = usage;
            let repeated = Box::pin(prepare_validation_threshold_delay(
                store,
                q,
                first,
                None,
                &|| Ok(()),
            ))
            .await
            .unwrap();
            assert_eq!(repeated.content(), content);
            assert_eq!(repeated.content_hash(), hash);
            assert!(repeated.usage().source_bytes > usage.source_bytes);
            repeated
        } else {
            prepared
        };
        usage = result.usage();
        if matches!(
            unit.work,
            ValidationStatisticsWork::ThresholdDelayComplete { .. }
        ) {
            assert_eq!(
                serde_json::to_vec(result.population().unwrap()).unwrap(),
                expected,
                "all original eight components, episodes/stages and exact delay agree with uninterrupted second pass"
            );
            assert_eq!(
                serde_json::to_vec(result.input().unwrap()).unwrap(),
                serde_json::to_vec(first.input().unwrap()).unwrap()
            );
            assert!(result.into_continuation().is_none());
        } else {
            assert!(result.population().is_none());
            let state = result.into_continuation().unwrap();
            assert_eq!(state.accepted_pages(), index + 1);
            assert_eq!(state.usage(), usage);
            previous = Some(state);
        }
    }
    assert!(previous.is_none());
    if units.len() == 1 {
        let mut q = request(case, plan, units[0].ordinal, extra);
        q.previous_usage = first.usage();
        q.scenario_id = "main";
        let error = Box::pin(prepare_validation_threshold_delay(
            store,
            q,
            first,
            None,
            &|| Ok(()),
        ))
        .await
        .err()
        .unwrap();
        assert!(
            matches!(error, AppError::Domain(ref d) if d.field == "validation_threshold_delay_detection_complete"),
            "{error:?}"
        );
        let mut q = request(case, plan, units[0].ordinal, extra);
        q.previous_usage = first.usage();
        q.previous_usage.source_bytes = ValidationRules::baseline().maximum_source_bytes - 1;
        let error = Box::pin(prepare_validation_threshold_delay(
            store,
            q,
            first,
            None,
            &|| Ok(()),
        ))
        .await
        .err()
        .unwrap();
        assert_eq!(error.code(), "capacity_exceeded");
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
            q.previous_usage = first.usage();
            q.timeout_seconds = if timeout { 1 } else { 30 };
            let error = Box::pin(prepare_validation_threshold_delay(
                store,
                q,
                first,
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
            assert!(matches!(error, AppError::WorkTimeout), "{error:?}");
            watcher.await.unwrap();
            lock.rollback().await.unwrap();
            assert_eq!(
                sqlx::query_scalar::<_, i32>("SELECT 1")
                    .fetch_one(one)
                    .await
                    .unwrap(),
                1
            );
        }
    }
    eprintln!(
        "threshold actual second-pass preparation: {} original pages plus complete, full first-pass reference and exact delay unchanged, higher-budget repeat bytes stable; zero-only physical faults={}; elapsed={:.3}s",
        units.len() - 1,
        units.len() == 1,
        started.elapsed().as_secs_f64()
    );
}
