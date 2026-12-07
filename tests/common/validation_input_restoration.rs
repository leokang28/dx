//! Reuse already stored synthetic inputs; no research, model or prediction regeneration.
use dx::{
    application::{
        validation_dependencies::ValidationDependencySource,
        validation_input_restoration::{
            RestoredValidationInputPrefix, ValidationInputRestoration, ValidationSavedInputQuery,
            ValidationSavedInputReader, ValidationSavedInputRepository,
        },
    },
    infrastructure::facts::PgStore,
};
use serde_json::Value;
use sqlx::{PgPool, postgres::PgPoolOptions};
use std::{
    sync::atomic::{AtomicUsize, Ordering},
    time::Duration,
};
use uuid::Uuid;

pub(super) fn query(id: Uuid) -> ValidationSavedInputQuery {
    ValidationSavedInputQuery {
        protocol_id: id,
        source_index: 0,
        reserved_bytes: 0,
        previous_source_bytes: 17,
        previous_visits: 19,
        timeout_seconds: 300,
    }
}

pub(super) async fn assert_zero_partial(
    reader: &(impl ValidationSavedInputReader + Sync),
    reserved: usize,
) {
    assert_eq!(reader.saved().saved_pages(), 0);
    assert_eq!(reader.saved().expected_pages(), 0);
    assert!(!reader.saved().has_saved_scan());
    assert!(reader.scan(0).await.unwrap().is_none());
    let check = || reader.check();
    let actual = reader.inputs();
    let source = actual
        .source(reserved + reader.saved().retained_bytes(), &check)
        .unwrap();
    let deps =
        ValidationDependencySource::bind(&source, actual.original().research(), 0, &check).unwrap();
    let progress =
        ValidationInputRestoration::new(actual, reader.saved(), &source, &deps, 0, &check).unwrap();
    assert_eq!(
        ValidationInputRestoration::new(actual, reader.saved(), &source, &deps, 0, &check)
            .unwrap()
            .finish(
                None,
                dx::domain::validation_rules::ValidationRules::baseline().maximum_frozen_bytes,
                &check
            )
            .err()
            .unwrap()
            .code(),
        "capacity_exceeded"
    );
    assert!(matches!(
        progress.finish(None, 0, &check).unwrap(),
        RestoredValidationInputPrefix::Partial {
            saved_pages: 0,
            expected_pages: 0
        }
    ));
}

pub(super) async fn assert_complete(
    pool: &PgPool,
    id: Uuid,
    expected: &[Value],
    scan: &Value,
    reserved: usize,
) {
    let one = PgPoolOptions::new()
        .max_connections(1)
        .acquire_timeout(Duration::from_secs(3))
        .connect_with(
            (*pool.connect_options())
                .clone()
                .options([("default_transaction_read_only", "on")]),
        )
        .await
        .unwrap();
    let store = PgStore::for_fixtures(one.clone());
    let mut request = query(id);
    request.reserved_bytes = reserved;
    let reader = store
        .saved_validation_inputs(request, &|| Ok(()))
        .await
        .unwrap();
    assert_eq!(reader.saved().saved_pages(), expected.len());
    assert_eq!(reader.saved().expected_pages(), expected.len());
    assert!(reader.saved().has_saved_scan());
    assert!(reader.saved().recorded_at() <= reader.saved().read_at());
    {
        let check = || reader.check();
        let actual = reader.inputs();
        let source = actual
            .source(reserved + reader.saved().retained_bytes(), &check)
            .unwrap();
        let deps =
            ValidationDependencySource::bind(&source, actual.original().research(), 0, &check)
                .unwrap();
        let mut progress =
            ValidationInputRestoration::new(actual, reader.saved(), &source, &deps, 0, &check)
                .unwrap();
        let workspace = source.retained_bytes() + deps.retained_bytes() + progress.retained_bytes();
        for (ordinal, wanted) in expected.iter().enumerate() {
            let raw = reader.page(ordinal, workspace).await.unwrap();
            if ordinal == 0 {
                let calls = AtomicUsize::new(0);
                let mut probe = ValidationInputRestoration::new(
                    actual,
                    reader.saved(),
                    &source,
                    &deps,
                    0,
                    &check,
                )
                .unwrap();
                // `source` already holds the full external reservation. Only the second
                // progress is additional; counting `reserved` again rejects the same live set.
                let held = progress.retained_bytes();
                let prepared = probe
                    .accept(&raw, held, &|| {
                        calls.fetch_add(1, Ordering::SeqCst);
                        check()
                    })
                    .unwrap();
                assert_eq!(serde_json::to_value(&prepared).unwrap(), *wanted);
                drop(prepared);
                drop(probe);
                let last = calls.load(Ordering::SeqCst) - 1;
                let calls = AtomicUsize::new(0);
                let mut cancelled = ValidationInputRestoration::new(
                    actual,
                    reader.saved(),
                    &source,
                    &deps,
                    0,
                    &check,
                )
                .unwrap();
                assert_eq!(
                    cancelled
                        .accept(&raw, held, &|| {
                            if calls.fetch_add(1, Ordering::SeqCst) == last {
                                Err(dx::application::error::AppError::WorkTimeout)
                            } else {
                                check()
                            }
                        })
                        .unwrap_err()
                        .code(),
                    "work_timeout"
                );
                assert_eq!(cancelled.accepted_pages(), 0);
                // Retry uses the same physical value and leaves no skipped/duplicated prefix.
                let retried = cancelled.accept(&raw, held, &check).unwrap();
                assert_eq!(serde_json::to_value(retried).unwrap(), *wanted);
            }
            let restored = progress.accept(&raw, 0, &check).unwrap();
            assert_eq!(serde_json::to_value(restored).unwrap(), *wanted);
            assert_eq!(progress.accepted_pages(), ordinal + 1);
        }
        let complete = reader.scan(workspace).await.unwrap().unwrap();
        let result = progress.finish(Some(&complete), 0, &check).unwrap();
        let RestoredValidationInputPrefix::Complete {
            scan: restored,
            recorded_at,
        } = result
        else {
            panic!("complete scan lost")
        };
        assert_eq!(serde_json::to_value(restored).unwrap(), *scan);
        assert!(recorded_at <= reader.saved().read_at());
    }
    let usage = reader.close().await.unwrap();
    assert!(usage.source_bytes > 17 && usage.reference_visits > 19);
    if expected.is_empty() {
        let rules = dx::domain::validation_rules::ValidationRules::baseline();
        let mut exact = query(id);
        exact.reserved_bytes = reserved;
        exact.previous_source_bytes = rules.maximum_source_bytes - (usage.source_bytes - 17);
        exact.previous_visits = rules.maximum_visits - (usage.reference_visits - 19);
        let reader = store
            .saved_validation_inputs(exact, &|| Ok(()))
            .await
            .unwrap();
        drop(reader.scan(0).await.unwrap().unwrap());
        let used = reader.usage().unwrap();
        assert_eq!(used.source_bytes, rules.maximum_source_bytes);
        assert_eq!(used.reference_visits, rules.maximum_visits);
        assert_eq!(
            reader.scan(0).await.unwrap_err().code(),
            "capacity_exceeded"
        );
        assert_eq!(reader.usage().unwrap(), used);
        reader.close().await.unwrap();
    }
    assert_eq!(
        sqlx::query_scalar::<_, i32>("SELECT 1")
            .fetch_one(&one)
            .await
            .unwrap(),
        1
    );
    assert_eq!(one.size(), 1);
    one.close().await;
    eprintln!(
        "saved input recovery: {} physical pages and complete original scan, cancellation/retry, readonly one connection; bytes={} visits={}",
        expected.len(),
        usage.source_bytes,
        usage.reference_visits
    );
}
