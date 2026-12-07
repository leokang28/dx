//! Shared full typed recovery assertions; actual saved data and plans are reused.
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
        validation_statistics_encoding::ValidationStatisticsEncoding,
        validation_statistics_registration::ValidationStatisticsQuery,
    },
    infrastructure::facts::PgStore,
};
use sqlx::PgPool;
use std::{
    sync::atomic::{AtomicBool, Ordering},
    time::Duration,
};
use uuid::Uuid;

#[path = "validation_input_continuation.rs"]
mod continuation;
pub(super) use continuation::verify as continue_sessions;

pub(super) fn query<'a>(
    id: Uuid,
    source: usize,
    encoding: &'a ValidationStatisticsEncoding,
) -> ValidationPublishedInputQuery<'a> {
    ValidationPublishedInputQuery {
        statistics: ValidationStatisticsQuery {
            protocol_id: id,
            expected: encoding,
            reserved_bytes: 0,
            previous_source_bytes: 17,
            previous_visits: encoding.reference_visits(),
            timeout_seconds: 300,
        },
        source_index: source,
    }
}
pub(super) async fn consume(
    reader: &(impl ValidationPublishedInputReader + Sync),
    encoding: &ValidationStatisticsEncoding,
    pages: usize,
    complete: bool,
) -> dx::application::error::Result<()> {
    let check = || reader.check();
    assert_eq!(reader.statistics().read_at(), reader.saved().read_at());
    assert_eq!(reader.publication().published_pages(), pages);
    assert_eq!(reader.publication().scan_recorded_at().is_some(), complete);
    let inputs = reader.inputs();
    let source = inputs.source(encoding.retained_bytes(), &check)?;
    let deps = ValidationDependencySource::bind(&source, inputs.original().research(), 0, &check)?;
    let mut restore = ValidationInputPublicationRestoration::new(
        inputs,
        reader.saved(),
        reader.publication(),
        &source,
        &deps,
        0,
        &check,
    )?;
    let workspace = source.retained_bytes() + deps.retained_bytes() + restore.retained_bytes();
    for ordinal in 0..reader.saved().saved_pages() {
        let raw = reader.page(ordinal, workspace).await?;
        let restored = restore.accept(&raw, 0, &check)?;
        assert_eq!(restored.published(), ordinal < pages);
        assert_eq!(
            restored.prepared().protocol_id(),
            reader.statistics().protocol_id()
        );
        assert_eq!(restored.prepared().source_index(), inputs.source_index());
        assert_eq!(restored.prepared().evaluation().ordinal(), ordinal);
        if let Some(unit) = restored.unit_ordinal() {
            let receipt = &reader.statistics().receipts()[unit];
            assert_eq!(restored.prepared().content_hash(), receipt.result_hash());
            assert_eq!(restored.generation(), Some(receipt.generation()));
            assert!(restored.recorded_at().unwrap() <= reader.saved().read_at());
        }
    }
    let raw = reader.scan(workspace).await?;
    let prefix = restore.finish(raw.as_ref(), 0, &check)?;
    match prefix {
        RestoredValidationPublicationPrefix::Complete(scan) => {
            assert!(complete);
            assert_eq!(
                scan.recorded_at(),
                reader.publication().scan_recorded_at().unwrap()
            );
            assert_eq!(
                scan.prepared().scan().pages(),
                reader.saved().expected_pages()
            );
            assert_eq!(
                scan.prepared().scan().original_counts(),
                &inputs.original().origin().view().original.counts
            );
        }
        RestoredValidationPublicationPrefix::Partial {
            published_pages,
            expected_pages,
            prepared_scan,
        } => {
            assert!(!complete);
            assert_eq!(published_pages, pages);
            assert_eq!(expected_pages, reader.saved().expected_pages());
            assert_eq!(
                prepared_scan.is_some(),
                reader.saved().has_saved_scan(),
                "raw completion must remain separate from publication"
            );
        }
    }
    Ok(())
}
pub(super) fn reject_other_session(
    reader: &(impl ValidationPublishedInputReader + Sync),
    other: &(impl ValidationPublishedInputReader + Sync),
    encoding: &ValidationStatisticsEncoding,
) {
    let check = || reader.check();
    let inputs = reader.inputs();
    let source = inputs.source(encoding.retained_bytes(), &check).unwrap();
    let deps =
        ValidationDependencySource::bind(&source, inputs.original().research(), 0, &check).unwrap();
    assert_eq!(
        ValidationInputPublicationRestoration::new(
            inputs,
            reader.saved(),
            other.publication(),
            &source,
            &deps,
            0,
            &check
        )
        .err()
        .unwrap()
        .code(),
        "context_conflict"
    );
}

pub(super) async fn zero_faults(pool: &PgPool, id: Uuid, encoding: &ValidationStatisticsEncoding) {
    let one = sqlx::postgres::PgPoolOptions::new()
        .max_connections(1)
        .connect_with(
            pool.connect_options()
                .as_ref()
                .clone()
                .application_name("dx-typed-input-read")
                .options([("default_transaction_read_only", "on")]),
        )
        .await
        .unwrap();
    let store = PgStore::for_fixtures(one.clone());
    let check = || Ok(());
    let original: serde_json::Value = sqlx::query_scalar(
        "SELECT content FROM validation_evaluation_scan WHERE job_id=$1 AND source_ordinal=0",
    )
    .bind(id)
    .fetch_one(pool)
    .await
    .unwrap();
    // A late same-root body mutation is invisible to the original RR and rejected by the next.
    let old = store
        .published_validation_inputs(query(id, 0, encoding), &check)
        .await
        .unwrap();
    async fn replace(pool: &PgPool, id: Uuid, value: &serde_json::Value) {
        let mut tx = pool.begin().await.unwrap();
        sqlx::raw_sql("ALTER TABLE validation_evaluation_scan DISABLE TRIGGER USER")
            .execute(&mut *tx)
            .await
            .unwrap();
        sqlx::query(
            "UPDATE validation_evaluation_scan SET content=$2 WHERE job_id=$1 AND source_ordinal=0",
        )
        .bind(id)
        .bind(value)
        .execute(&mut *tx)
        .await
        .unwrap();
        sqlx::raw_sql("ALTER TABLE validation_evaluation_scan ENABLE TRIGGER USER")
            .execute(&mut *tx)
            .await
            .unwrap();
        tx.commit().await.unwrap();
    }
    // Keep constraints/identity valid; only the full saved content changes beneath its old root.
    let mut damaged = original.clone();
    let version = damaged["version"].as_str().unwrap().to_owned();
    damaged["version"] = serde_json::Value::String("x".repeat(version.len()));
    // The open RR already holds ACCESS SHARE: row UPDATE does not wait for that lock.
    // Trigger toggling needs EXCLUSIVE, so use session_replication_role on this synthetic writer.
    let mut tx = pool.begin().await.unwrap();
    sqlx::query("SET LOCAL session_replication_role=replica")
        .execute(&mut *tx)
        .await
        .unwrap();
    sqlx::query(
        "UPDATE validation_evaluation_scan SET content=$2 WHERE job_id=$1 AND source_ordinal=0",
    )
    .bind(id)
    .bind(&damaged)
    .execute(&mut *tx)
    .await
    .unwrap();
    tx.commit().await.unwrap();
    consume(&old, encoding, 0, true).await.unwrap();
    old.close().await.unwrap();
    let current = store
        .published_validation_inputs(query(id, 0, encoding), &check)
        .await
        .unwrap();
    assert_eq!(
        consume(&current, encoding, 0, true)
            .await
            .unwrap_err()
            .code(),
        "context_conflict"
    );
    current.close().await.unwrap();
    replace(pool, id, &original).await;
    let restored: serde_json::Value = sqlx::query_scalar(
        "SELECT content FROM validation_evaluation_scan WHERE job_id=$1 AND source_ordinal=0",
    )
    .bind(id)
    .fetch_one(pool)
    .await
    .unwrap();
    assert_eq!(restored, original);
    // Read counters span original statistics and saved-input reads without resetting.
    let reader = store
        .published_validation_inputs(query(id, 0, encoding), &check)
        .await
        .unwrap();
    let bytes = reader.usage().unwrap().source_bytes - 17;
    reader.close().await.unwrap();
    let mut exact = query(id, 0, encoding);
    exact.statistics.previous_source_bytes =
        dx::domain::validation_rules::ValidationRules::baseline().maximum_source_bytes - bytes;
    let reader = store
        .published_validation_inputs(exact, &check)
        .await
        .unwrap();
    assert_eq!(
        reader.usage().unwrap().source_bytes,
        dx::domain::validation_rules::ValidationRules::baseline().maximum_source_bytes
    );
    reader.close().await.unwrap();
    let mut over = query(id, 0, encoding);
    over.statistics.previous_source_bytes =
        dx::domain::validation_rules::ValidationRules::baseline().maximum_source_bytes - bytes + 1;
    assert_eq!(
        store
            .published_validation_inputs(over, &check)
            .await
            .err()
            .unwrap()
            .code(),
        "capacity_exceeded"
    );
    let stopped = AtomicBool::new(false);
    let check = || {
        if stopped.load(Ordering::SeqCst) {
            Err(AppError::WorkTimeout)
        } else {
            Ok(())
        }
    };
    let mut blocker = pool.begin().await.unwrap();
    sqlx::raw_sql("LOCK TABLE validation_evaluation_scan_publication IN ACCESS EXCLUSIVE MODE")
        .execute(&mut *blocker)
        .await
        .unwrap();
    let pending = store.published_validation_inputs(query(id, 0, encoding), &check);
    tokio::pin!(pending);
    let wait = async {
        tokio::time::timeout(Duration::from_secs(30),async{loop{let waiting:bool=sqlx::query_scalar("SELECT EXISTS(SELECT 1 FROM pg_stat_activity WHERE datname=current_database() AND application_name='dx-typed-input-read' AND wait_event_type='Lock')").fetch_one(pool).await.unwrap();if waiting{break;}tokio::time::sleep(Duration::from_millis(10)).await;}}).await.unwrap();
    };
    tokio::select! {v=&mut pending=>panic!("new reader returned before SQL lock: {:?}",v.err().map(|e|e.code().to_string())),_=wait=>{}}
    stopped.store(true, Ordering::SeqCst);
    assert_eq!(pending.await.err().unwrap().code(), "work_timeout");
    blocker.rollback().await.unwrap();
    let final_reader = store
        .published_validation_inputs(query(id, 0, encoding), &|| Ok(()))
        .await
        .unwrap();
    consume(&final_reader, encoding, 0, true).await.unwrap();
    final_reader.close().await.unwrap();
    one.close().await;
    eprintln!(
        "typed publication recovery: full zero scan, raw vs published state, same-RR body mutation, same-root corruption, exact cumulative limit and SQL interruption verified"
    );
}
