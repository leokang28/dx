//! Deliberate damage is restricted to owned synthetic fixtures; restore exact rows before assertions.
use dx::{
    application::{
        validation_dependencies::ValidationDependencySource,
        validation_input_restoration::{
            RestoredValidationInputPrefix, ValidationInputRestoration, ValidationSavedInputPage,
            ValidationSavedInputReader, ValidationSavedInputRepository,
        },
    },
    infrastructure::facts::PgStore,
};
use serde_json::{Value, json};
use sqlx::{PgPool, Postgres, Transaction, postgres::PgPoolOptions};
use uuid::Uuid;

async fn readonly(pool: &PgPool) -> PgPool {
    PgPoolOptions::new()
        .max_connections(1)
        .acquire_timeout(std::time::Duration::from_secs(3))
        .connect_with(
            (*pool.connect_options())
                .clone()
                .options([("default_transaction_read_only", "on")]),
        )
        .await
        .unwrap()
}
async fn replica(pool: &PgPool) -> Transaction<'static, Postgres> {
    let mut tx = pool.begin().await.unwrap();
    sqlx::query("SET LOCAL session_replication_role=replica")
        .execute(&mut *tx)
        .await
        .unwrap();
    tx
}
async fn assert_owned(pool: &PgPool, id: Uuid) {
    let (db, intent): (String, String) =
        sqlx::query_as("SELECT current_database(),intent_key FROM m1_job WHERE id=$1")
            .bind(id)
            .fetch_one(pool)
            .await
            .unwrap();
    assert!(db.starts_with("_sqlx_test_") || db == "evaluation_restoration_boundaries_20261205");
    assert!(intent.starts_with("synthetic-"));
}
async fn metadata(pool: &PgPool, id: Uuid) -> Value {
    sqlx::query_scalar("SELECT jsonb_build_object('source',(SELECT to_jsonb(s) FROM validation_evaluation_source s WHERE job_id=$1 AND source_ordinal=0),'pages',(SELECT coalesce(jsonb_agg(to_jsonb(p)-'content' ORDER BY ordinal),'[]'::jsonb) FROM validation_evaluation_page p WHERE job_id=$1 AND source_ordinal=0),'scan',(SELECT to_jsonb(s)-'content' FROM validation_evaluation_scan s WHERE job_id=$1 AND source_ordinal=0))").bind(id).fetch_one(pool).await.unwrap()
}
async fn restore_tail(
    pool: &PgPool,
    id: Uuid,
    meta: &Value,
    pages: &[Value],
    scan: &Value,
    include_scan: bool,
) {
    let mut tx = replica(pool).await;
    for (index, body) in meta["pages"].as_array().unwrap().iter().zip(pages).skip(1) {
        sqlx::query("INSERT INTO validation_evaluation_page SELECT (jsonb_populate_record(NULL::validation_evaluation_page,$1::jsonb || jsonb_build_object('content',$2::jsonb))).*")
            .bind(index).bind(body).execute(&mut *tx).await.unwrap();
    }
    if include_scan {
        sqlx::query("INSERT INTO validation_evaluation_scan SELECT (jsonb_populate_record(NULL::validation_evaluation_scan,$1::jsonb || jsonb_build_object('content',$2::jsonb))).*")
            .bind(&meta["scan"]).bind(scan).execute(&mut *tx).await.unwrap();
    }
    tx.commit().await.unwrap();
    assert_eq!(metadata(pool, id).await, *meta);
}
async fn replace_body(pool: &PgPool, id: Uuid, body: &Value, page: bool) {
    let mut tx = replica(pool).await;
    let sql = if page {
        "UPDATE validation_evaluation_page SET content=$2 WHERE job_id=$1 AND source_ordinal=0 AND ordinal=0"
    } else {
        "UPDATE validation_evaluation_scan SET content=$2 WHERE job_id=$1 AND source_ordinal=0"
    };
    assert_eq!(
        sqlx::query(sqlx::AssertSqlSafe(sql))
            .bind(id)
            .bind(body)
            .execute(&mut *tx)
            .await
            .unwrap()
            .rows_affected(),
        1
    );
    tx.commit().await.unwrap();
}

// Consumes the actual old prefix after its missing tail and complete scan have been restored.
async fn consume_prefix(
    reader: &(impl ValidationSavedInputReader + Sync),
    expected: &[Value],
    reserved: usize,
) -> ValidationSavedInputPage {
    assert_eq!(
        (
            reader.saved().saved_pages(),
            reader.saved().expected_pages()
        ),
        (1, expected.len())
    );
    assert!(!reader.saved().has_saved_scan());
    assert_eq!(
        reader
            .inputs()
            .original()
            .origin()
            .view()
            .original
            .counts
            .registered,
        expected
            .iter()
            .map(|page| page["evaluation"]["rows"].as_array().unwrap().len())
            .sum::<usize>()
    );
    assert!(reader.scan(0).await.unwrap().is_none());
    assert_eq!(
        reader.page(1, 0).await.unwrap_err().code(),
        "context_conflict"
    );
    let check = || reader.check();
    let actual = reader.inputs();
    let source = actual
        .source(reserved + reader.saved().retained_bytes(), &check)
        .unwrap();
    let deps =
        ValidationDependencySource::bind(&source, actual.original().research(), 0, &check).unwrap();
    let mut progress =
        ValidationInputRestoration::new(actual, reader.saved(), &source, &deps, 0, &check).unwrap();
    let raw = reader
        .page(
            0,
            source.retained_bytes() + deps.retained_bytes() + progress.retained_bytes(),
        )
        .await
        .unwrap();
    let prepared = progress.accept(&raw, 0, &check).unwrap();
    assert_eq!(serde_json::to_value(&prepared).unwrap(), expected[0]);
    drop(prepared);
    let result = progress.finish(None, raw.retained_bytes(), &check).unwrap();
    assert!(matches!(
        result,
        RestoredValidationInputPrefix::Partial {
            saved_pages: 1,
            expected_pages: 2
        }
    ));
    raw
}

pub(super) async fn assert_nonempty(
    pool: &PgPool,
    id: Uuid,
    pages: &[Value],
    scan: &Value,
    reserved: usize,
) {
    assert_eq!(pages.len(), 2);
    assert_owned(pool, id).await;
    let before = metadata(pool, id).await;
    let reserved = reserved + 4 * serde_json::to_vec(&before).unwrap().len() + 16384;
    let one = readonly(pool).await;
    let store = PgStore::for_fixtures(one.clone());
    let mut tx = replica(pool).await;
    sqlx::query(
        "DELETE FROM validation_evaluation_page WHERE job_id=$1 AND source_ordinal=0 AND ordinal=1",
    )
    .bind(id)
    .execute(&mut *tx)
    .await
    .unwrap();
    tx.commit().await.unwrap();
    let mut request = super::validation_input_restoration::query(id);
    request.reserved_bytes = reserved;
    let missing = store.saved_validation_inputs(request, &|| Ok(())).await;
    restore_tail(pool, id, &before, pages, scan, false).await;
    assert_eq!(missing.err().unwrap().code(), "context_conflict");
    // Preserve the original metadata/clocks while simulating an interrupted one-page save.
    let mut tx = replica(pool).await;
    assert_eq!(
        sqlx::query("DELETE FROM validation_evaluation_scan WHERE job_id=$1 AND source_ordinal=0")
            .bind(id)
            .execute(&mut *tx)
            .await
            .unwrap()
            .rows_affected(),
        1
    );
    assert_eq!(sqlx::query("DELETE FROM validation_evaluation_page WHERE job_id=$1 AND source_ordinal=0 AND ordinal=1").bind(id).execute(&mut *tx).await.unwrap().rows_affected(),1);
    tx.commit().await.unwrap();
    let mut request = super::validation_input_restoration::query(id);
    request.reserved_bytes = reserved;
    let opened = store.saved_validation_inputs(request, &|| Ok(())).await;
    // Exact repair commits before the old reader consumes its body, proving physical RR isolation.
    restore_tail(pool, id, &before, pages, scan, true).await;
    let reader = opened.unwrap();
    let foreign = Box::pin(consume_prefix(&reader, pages, reserved)).await;
    let usage = reader.close().await.unwrap();
    assert!(usage.source_bytes > 17);
    {
        let mut damaged = pages[0].clone();
        damaged["evaluation"]["rows"][0]["original"]["ordinal"] = json!(1);
        assert_ne!(damaged, pages[0]);
        assert_eq!(
            serde_json::to_vec(&damaged).unwrap().len(),
            serde_json::to_vec(&pages[0]).unwrap().len()
        );
        replace_body(pool, id, &damaged, true).await;
    }
    let mut request = super::validation_input_restoration::query(id);
    request.reserved_bytes = reserved + foreign.retained_bytes();
    let opened = store.saved_validation_inputs(request, &|| Ok(())).await;
    replace_body(pool, id, &pages[0], true).await;
    let reader = opened.unwrap();
    {
        let check = || reader.check();
        let actual = reader.inputs();
        let source = actual
            .source(
                reserved + foreign.retained_bytes() + reader.saved().retained_bytes(),
                &check,
            )
            .unwrap();
        let deps =
            ValidationDependencySource::bind(&source, actual.original().research(), 0, &check)
                .unwrap();
        let mut progress =
            ValidationInputRestoration::new(actual, reader.saved(), &source, &deps, 0, &check)
                .unwrap();
        assert_eq!(
            progress.accept(&foreign, 0, &check).unwrap_err().code(),
            "context_conflict"
        );
        assert_eq!(progress.accepted_pages(), 0);
    }
    // Session rejection needs the other physical page, body verification does not.
    // Release it and its borrowing progress before preparing the current page. The
    // reader keeps its original conservative reservation and deadline throughout.
    drop(foreign);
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
        let raw = reader.page(0, workspace).await.unwrap();
        let rejected = progress.accept(&raw, 0, &check);
        assert_eq!(rejected.unwrap_err().code(), "context_conflict");
        assert_eq!(progress.accepted_pages(), 0);
        let saved_scan = reader
            .scan(workspace + raw.retained_bytes())
            .await
            .unwrap()
            .unwrap();
        assert_eq!(
            progress
                .finish(Some(&saved_scan), raw.retained_bytes(), &check)
                .err()
                .unwrap()
                .code(),
            "context_conflict"
        );
    }
    reader.close().await.unwrap();
    assert_eq!(metadata(pool, id).await, before);
    let stored:Vec<Value>=sqlx::query_scalar("SELECT content FROM validation_evaluation_page WHERE job_id=$1 AND source_ordinal=0 ORDER BY ordinal").bind(id).fetch_all(pool).await.unwrap();
    assert_eq!(stored, pages);
    assert_eq!(
        sqlx::query_scalar::<_, Value>(
            "SELECT content FROM validation_evaluation_scan WHERE job_id=$1 AND source_ordinal=0"
        )
        .bind(id)
        .fetch_one(pool)
        .await
        .unwrap(),
        *scan
    );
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
        "saved recovery physical nonempty: one-of-two prefix retains original denominator after actual tail/scan repair; same-root page damage and other-session page refused without progress; exact rows/clocks restored"
    );
}

pub(super) async fn assert_zero(pool: &PgPool, id: Uuid, scan: &Value, reserved: usize) {
    assert!(4 * serde_json::to_vec(scan).unwrap().len() + 8192 < 32768);
    assert_owned(pool, id).await;
    let before = metadata(pool, id).await;
    assert_eq!(before["pages"], json!([]));
    let one = readonly(pool).await;
    let store = PgStore::for_fixtures(one.clone());
    let reserved = reserved + 4 * serde_json::to_vec(&before).unwrap().len() + 16384;
    for fault in 0..2 {
        let mut tx = replica(pool).await;
        if fault == 0 {
            sqlx::query("UPDATE validation_evaluation_source SET recorded_at=clock_timestamp()+interval '1 day' WHERE job_id=$1 AND source_ordinal=0").bind(id).execute(&mut *tx).await.unwrap();
        } else {
            sqlx::query("UPDATE validation_evaluation_source SET identity=jsonb_set(identity,'{dependency_hash}',to_jsonb(repeat('0',64))) WHERE job_id=$1 AND source_ordinal=0").bind(id).execute(&mut *tx).await.unwrap();
        }
        tx.commit().await.unwrap();
        let mut request = super::validation_input_restoration::query(id);
        request.reserved_bytes = reserved;
        let result = store.saved_validation_inputs(request, &|| Ok(())).await;
        let mut tx = replica(pool).await;
        sqlx::query("UPDATE validation_evaluation_source SET identity=$2::jsonb->'identity',recorded_at=($2::jsonb->>'recorded_at')::timestamptz WHERE job_id=$1 AND source_ordinal=0")
            .bind(id).bind(&before["source"]).execute(&mut *tx).await.unwrap();
        tx.commit().await.unwrap();
        assert_eq!(result.err().unwrap().code(), "context_conflict");
    }
    let mut request = super::validation_input_restoration::query(id);
    request.reserved_bytes = reserved;
    let reader = store
        .saved_validation_inputs(request, &|| Ok(()))
        .await
        .unwrap();
    let mut damaged = scan.clone();
    damaged["scan"]["page_chain_hash"] = json!("0".repeat(64));
    assert_ne!(damaged, *scan);
    assert_eq!(
        serde_json::to_vec(&damaged).unwrap().len(),
        serde_json::to_vec(scan).unwrap().len()
    );
    replace_body(pool, id, &damaged, false).await;
    drop(damaged);
    let foreign = reader.scan(0).await.unwrap().unwrap();
    {
        let check = || reader.check();
        let actual = reader.inputs();
        let source = actual
            .source(reserved + reader.saved().retained_bytes() + 32768, &check)
            .unwrap();
        let deps =
            ValidationDependencySource::bind(&source, actual.original().research(), 0, &check)
                .unwrap();
        let progress =
            ValidationInputRestoration::new(actual, reader.saved(), &source, &deps, 0, &check)
                .unwrap();
        let outcome = progress.finish(Some(&foreign), 0, &check).unwrap();
        let RestoredValidationInputPrefix::Complete { scan: actual, .. } = outcome else {
            panic!("old valid scan lost")
        };
        assert_eq!(serde_json::to_value(actual).unwrap(), *scan);
    }
    reader.close().await.unwrap();
    let mut request = super::validation_input_restoration::query(id);
    request.reserved_bytes = reserved + 32768;
    let opened = store.saved_validation_inputs(request, &|| Ok(())).await;
    replace_body(pool, id, scan, false).await;
    let reader = opened.unwrap();
    {
        let check = || reader.check();
        let actual = reader.inputs();
        let source = actual
            .source(reserved + reader.saved().retained_bytes() + 32768, &check)
            .unwrap();
        let deps =
            ValidationDependencySource::bind(&source, actual.original().research(), 0, &check)
                .unwrap();
        let progress =
            ValidationInputRestoration::new(actual, reader.saved(), &source, &deps, 0, &check)
                .unwrap();
        assert_eq!(
            progress
                .finish(Some(&foreign), 0, &check)
                .err()
                .unwrap()
                .code(),
            "context_conflict"
        );
        let progress =
            ValidationInputRestoration::new(actual, reader.saved(), &source, &deps, 0, &check)
                .unwrap();
        let own = reader
            .scan(source.retained_bytes() + deps.retained_bytes())
            .await
            .unwrap()
            .unwrap();
        assert_eq!(
            progress.finish(Some(&own), 0, &check).err().unwrap().code(),
            "context_conflict"
        );
    }
    reader.close().await.unwrap();
    assert_eq!(metadata(pool, id).await, before);
    assert_eq!(
        sqlx::query_scalar::<_, Value>(
            "SELECT content FROM validation_evaluation_scan WHERE job_id=$1 AND source_ordinal=0"
        )
        .bind(id)
        .fetch_one(pool)
        .await
        .unwrap(),
        *scan
    );
    Box::pin(
        super::validation_input_recovery_interruptions::assert_interruptions(
            pool, &one, &store, id, reserved,
        ),
    )
    .await;
    one.close().await;
    eprintln!(
        "saved recovery physical zero: future/header identity, same-root scan damage and mixed scan sessions rejected; old RR survives actual damage and exact original rows/clocks restored"
    );
}
