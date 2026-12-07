//! Reuse actual complete plans; each read uses a physically read-only single-connection pool.
use dx::{
    application::{
        validation_statistics_encoding::ValidationStatisticsEncoding,
        validation_statistics_registration::{
            ValidationStatisticsQuery, ValidationStatisticsRepository,
        },
    },
    infrastructure::facts::PgStore,
};
use serde_json::Value;
use sqlx::{PgPool, postgres::PgPoolOptions};
use uuid::Uuid;

use super::validation_dependency_inputs as dependencies;

pub(super) async fn verify(
    pool: &PgPool,
    id: Uuid,
    expected: &std::sync::Arc<ValidationStatisticsEncoding>,
    reserved: usize,
    visits: usize,
) {
    let pool = pool.clone();
    let expected = expected.clone();
    // Leave the old storage/competition fixture frames before decoding full original headers.
    // Arc shares the exact original encoding; no input copy, changed stack size or assertion loss.
    tokio::spawn(async move { verify_inner(&pool, id, &expected, reserved, visits).await })
        .await
        .unwrap();
}

async fn verify_inner(
    pool: &PgPool,
    id: Uuid,
    expected: &ValidationStatisticsEncoding,
    reserved: usize,
    visits: usize,
) {
    let readonly = PgPoolOptions::new()
        .max_connections(1)
        .after_connect(|connection, _| {
            Box::pin(async move {
                sqlx::query("SET default_transaction_read_only=on")
                    .execute(&mut *connection)
                    .await?;
                sqlx::query("SET application_name='dx-statistics-restore-fixture'")
                    .execute(connection)
                    .await?;
                Ok(())
            })
        })
        .connect_with((*pool.connect_options()).clone())
        .await
        .unwrap();
    let store = PgStore::for_fixtures(readonly.clone());
    let query = || ValidationStatisticsQuery {
        protocol_id: id,
        expected,
        reserved_bytes: reserved,
        previous_source_bytes: 17,
        previous_visits: visits,
        timeout_seconds: 300,
    };
    let before: Value = sqlx::query_scalar("SELECT to_jsonb(j) FROM m1_job j WHERE id=$1")
        .bind(id)
        .fetch_one(pool)
        .await
        .unwrap();
    let output = Box::pin(store.validation_statistics_registration(query(), &|| Ok(())))
        .await
        .unwrap();
    assert_eq!(output.protocol_id(), id);
    assert_eq!(
        serde_json::from_str::<Value>(output.content()).unwrap(),
        serde_json::from_str::<Value>(expected.content()).unwrap()
    );
    assert_eq!(output.content_hash(), expected.content_hash());
    assert_eq!(output.plan_hash(), expected.plan_hash());
    assert!(output.source_bytes_used() > 17 && output.reference_visits() > visits);
    let metadata:(chrono::DateTime<chrono::Utc>,i64,i64)=sqlx::query_as("SELECT recorded_at,(SELECT count(*) FROM validation_statistics_source WHERE job_id=$1),(SELECT count(*) FROM validation_statistics_unit WHERE job_id=$1) FROM validation_statistics_plan WHERE job_id=$1")
        .bind(id).fetch_one(pool).await.unwrap();
    assert_eq!(output.recorded_at(), metadata.0);
    assert_eq!(output.source_count(), metadata.1 as usize);
    assert_eq!(output.unit_count(), metadata.2 as usize);
    assert_eq!(
        output.registered_at(),
        before["created_at"]
            .as_str()
            .unwrap()
            .parse::<chrono::DateTime<chrono::Utc>>()
            .unwrap()
    );
    let initial:(i64,i64,i32)=sqlx::query_as("SELECT source_bytes,reference_visits,workspace_peak_bytes FROM validation_statistics_plan WHERE job_id=$1")
        .bind(id).fetch_one(pool).await.unwrap();
    assert_eq!(output.initial_usage().source_bytes, initial.0 as usize);
    assert_eq!(output.initial_usage().reference_visits, initial.1 as usize);
    assert_eq!(
        output.initial_usage().workspace_peak_bytes,
        initial.2 as usize
    );
    let receipts:Value=sqlx::query_scalar("SELECT coalesce(jsonb_agg(to_jsonb(r) ORDER BY ordinal),'[]'::jsonb) FROM validation_statistics_receipt r WHERE job_id=$1")
        .bind(id).fetch_one(pool).await.unwrap();
    for (r, row) in output.receipts().iter().zip(receipts.as_array().unwrap()) {
        assert_eq!(r.ordinal(), row["ordinal"].as_u64().unwrap() as usize);
        assert_eq!(r.unit_hash(), row["unit_hash"]);
        assert_eq!(r.result_hash(), row["result_hash"]);
        assert_eq!(r.generation(), row["generation"].as_i64().unwrap());
        assert_eq!(
            r.committed_at(),
            row["committed_at"]
                .as_str()
                .unwrap()
                .parse::<chrono::DateTime<chrono::Utc>>()
                .unwrap()
        );
        assert_eq!(
            r.usage().source_bytes,
            row["source_bytes"].as_u64().unwrap() as usize
        );
    }
    assert_eq!(output.receipts().len(), receipts.as_array().unwrap().len());
    assert_eq!(
        output.durable_usage(),
        output
            .receipts()
            .last()
            .map_or(output.initial_usage(), |r| r.usage())
    );
    let used = (output.source_bytes_used(), output.reference_visits());
    drop(output);
    Box::pin(dependencies::verify(&store, query())).await;
    // One existing zero-range source pays for the shared storage-boundary matrix.
    let zero:bool=sqlx::query_scalar("SELECT coalesce(content#>>'{inventory,sources,0,source,original_counts,registered}'='0',false) FROM validation_statistics_plan WHERE job_id=$1")
        .bind(id).fetch_one(pool).await.unwrap();
    if zero && !receipts.as_array().unwrap().is_empty() {
        let rules = dx::domain::validation_rules::ValidationRules::baseline();
        let mut exact = query();
        exact.previous_source_bytes = rules.maximum_source_bytes - (used.0 - 17);
        exact.previous_visits = rules.maximum_visits - (used.1 - visits);
        let result = Box::pin(store.validation_statistics_registration(exact, &|| Ok(())))
            .await
            .unwrap();
        assert_eq!(result.source_bytes_used(), rules.maximum_source_bytes);
        assert_eq!(result.reference_visits(), rules.maximum_visits);
        drop(result);
        let mut over = query();
        over.previous_source_bytes = rules.maximum_source_bytes - (used.0 - 17) + 1;
        assert_eq!(
            Box::pin(store.validation_statistics_registration(over, &|| Ok(())))
                .await
                .unwrap_err()
                .code(),
            "capacity_exceeded"
        );
        for (table, field, value) in [
            (
                "validation_statistics_plan",
                "content",
                "jsonb_set(content,'{catalog,request,random_seed}','\"cccccccccccccccc\"')",
            ),
            (
                "validation_statistics_unit",
                "content",
                "jsonb_set(content,'{ordinal}','999')",
            ),
            (
                "validation_statistics_receipt",
                "owner_token",
                "'00000000-0000-0000-0000-000000000001'::uuid",
            ),
        ] {
            let original: Value = sqlx::query_scalar(sqlx::AssertSqlSafe(format!(
                "SELECT to_jsonb({field}) FROM {table} WHERE job_id=$1{}",
                if table == "validation_statistics_plan" {
                    ""
                } else {
                    " AND ordinal=0"
                }
            )))
            .bind(id)
            .fetch_one(pool)
            .await
            .unwrap();
            let mut tx = pool.begin().await.unwrap();
            // Controlled damage only in this owned synthetic database. Constraints remain intact:
            // mutate a unit's extra field rather than its CHECK-constrained ordinal.
            let value = if table == "validation_statistics_unit" {
                "jsonb_set(content,'{unexpected}','true')"
            } else {
                value
            };
            sqlx::query(sqlx::AssertSqlSafe(format!(
                "ALTER TABLE {table} DISABLE TRIGGER USER"
            )))
            .execute(&mut *tx)
            .await
            .unwrap();
            sqlx::query(sqlx::AssertSqlSafe(format!(
                "UPDATE {table} SET {field}={value} WHERE job_id=$1{}",
                if table == "validation_statistics_plan" {
                    ""
                } else {
                    " AND ordinal=0"
                }
            )))
            .bind(id)
            .execute(&mut *tx)
            .await
            .unwrap();
            sqlx::query(sqlx::AssertSqlSafe(format!(
                "ALTER TABLE {table} ENABLE TRIGGER USER"
            )))
            .execute(&mut *tx)
            .await
            .unwrap();
            tx.commit().await.unwrap();
            assert_eq!(
                store
                    .validation_statistics_registration(query(), &|| Ok(()))
                    .await
                    .unwrap_err()
                    .code(),
                "context_conflict",
                "{table}"
            );
            let mut tx = pool.begin().await.unwrap();
            sqlx::query(sqlx::AssertSqlSafe(format!(
                "ALTER TABLE {table} DISABLE TRIGGER USER"
            )))
            .execute(&mut *tx)
            .await
            .unwrap();
            let cast = if field == "owner_token" {
                "($2::jsonb#>>'{}')::uuid"
            } else {
                "$2::jsonb"
            };
            sqlx::query(sqlx::AssertSqlSafe(format!(
                "UPDATE {table} SET {field}={cast} WHERE job_id=$1{}",
                if table == "validation_statistics_plan" {
                    ""
                } else {
                    " AND ordinal=0"
                }
            )))
            .bind(id)
            .bind(original)
            .execute(&mut *tx)
            .await
            .unwrap();
            sqlx::query(sqlx::AssertSqlSafe(format!(
                "ALTER TABLE {table} ENABLE TRIGGER USER"
            )))
            .execute(&mut *tx)
            .await
            .unwrap();
            tx.commit().await.unwrap();
        }
        for timeout in [false, true] {
            use std::sync::atomic::{AtomicBool, Ordering};
            let cancelled = AtomicBool::new(false);
            let check = || {
                if cancelled.load(Ordering::Relaxed) {
                    Err(
                        dx::domain::error::DomainError::new("cancelled", "test", "cancelled")
                            .into(),
                    )
                } else {
                    Ok(())
                }
            };
            let mut lock = pool.begin().await.unwrap();
            sqlx::query("LOCK TABLE validation_statistics_plan IN ACCESS EXCLUSIVE MODE")
                .execute(&mut *lock)
                .await
                .unwrap();
            let mut q = query();
            if timeout {
                q.timeout_seconds = 1;
            }
            let work = store.validation_statistics_registration(q, &check);
            let observe = async {
                let end = std::time::Instant::now() + std::time::Duration::from_secs(3);
                loop {
                    let waiting:bool=sqlx::query_scalar("SELECT EXISTS(SELECT 1 FROM pg_stat_activity WHERE datname=current_database() AND application_name='dx-statistics-restore-fixture' AND wait_event_type='Lock')")
                        .fetch_one(pool).await.unwrap();
                    if waiting {
                        break;
                    }
                    assert!(
                        std::time::Instant::now() < end,
                        "new read never entered actual SQL lock wait"
                    );
                    tokio::time::sleep(std::time::Duration::from_millis(10)).await;
                }
                if !timeout {
                    cancelled.store(true, Ordering::Relaxed);
                }
            };
            let (result, ()) = tokio::join!(work, observe);
            assert_eq!(
                result.unwrap_err().code(),
                if timeout { "work_timeout" } else { "cancelled" }
            );
            lock.rollback().await.unwrap();
            sqlx::query("SELECT 1").execute(&readonly).await.unwrap();
        }
    }
    let after: Value = sqlx::query_scalar("SELECT to_jsonb(j) FROM m1_job j WHERE id=$1")
        .bind(id)
        .fetch_one(pool)
        .await
        .unwrap();
    assert_eq!(
        before, after,
        "read cannot refresh original job/first clock or progress"
    );
    let mut bad = query();
    bad.previous_visits = expected.reference_visits() - 1;
    assert_eq!(
        store
            .validation_statistics_registration(bad, &|| Ok(()))
            .await
            .unwrap_err()
            .code(),
        "context_conflict"
    );
    let mut bad = query();
    bad.previous_source_bytes =
        dx::domain::validation_rules::ValidationRules::baseline().maximum_source_bytes;
    assert_eq!(
        store
            .validation_statistics_registration(bad, &|| Ok(()))
            .await
            .unwrap_err()
            .code(),
        "capacity_exceeded"
    );
    assert_eq!(
        store
            .validation_statistics_registration(query(), &|| Err(
                dx::domain::error::DomainError::new("cancelled", "test", "cancelled").into()
            ))
            .await
            .unwrap_err()
            .code(),
        "cancelled"
    );
    sqlx::query("SELECT 1").execute(&readonly).await.unwrap();
    readonly.close().await;
    eprintln!(
        "statistics actual recovery: {}/{} original sources/units, full original body/clocks/receipts; cumulative read {:?}, read-only single connection",
        metadata.1, metadata.2, used
    );
}
