//! Full original non-model publication checks on the existing database fixtures.
use super::*;
use chrono::{DateTime, Utc};
use dx::application::{
    comparison_runs::ComparisonRepository,
    comparison_statistics_persistence::ComparisonStatisticsRepository,
    comparison_statistics_preparation::prepare_comparison_statistics,
    comparison_training::prepare_comparison_training,
    error::AppError,
    validation_comparison_model_history::{
        ValidationComparisonModelHistory, ValidationComparisonModelHistoryQuery as Query,
        ValidationComparisonModelHistoryRepository, ValidationPriorModel,
    },
    validation_registration_scope::ValidationRegistrationScopes,
};
use std::time::{Duration, Instant};

fn query(scopes: &ValidationRegistrationScopes) -> Query<'_> {
    Query {
        scopes,
        reserved_bytes: 0,
        previous_source_bytes: scopes.source_bytes_used(),
        previous_visits: scopes.reference_visits(),
        timeout_seconds: 300,
    }
}
async fn receipts(pool: &PgPool, table: &'static str, id: Uuid) -> Vec<Value> {
    sqlx::query_scalar(AssertSqlSafe(format!("SELECT jsonb_build_object('ordinal',p.ordinal,'generation',p.generation,'committed_at',p.committed_at,'receipt_at',u.committed_at,'content_hash',p.content_hash,'content',p.content) FROM {table} p JOIN m1_committed_unit u ON u.job_id=p.job_id AND u.ordinal=p.ordinal WHERE p.job_id=$1 ORDER BY p.ordinal")))
        .bind(id).fetch_all(pool).await.unwrap()
}
fn same_receipt(actual: &Value, expected: &Value) {
    for field in ["ordinal", "generation", "content_hash"] {
        assert_eq!(actual[field], expected[field], "{field}");
    }
    for (a, b) in [
        ("committed_at", "committed_at"),
        ("receipt_committed_at", "receipt_at"),
    ] {
        assert_eq!(
            serde_json::from_value::<DateTime<Utc>>(actual[a].clone()).unwrap(),
            serde_json::from_value::<DateTime<Utc>>(expected[b].clone()).unwrap()
        );
    }
}
pub(super) async fn assert_projection(pool: &PgPool, history: &ValidationComparisonModelHistory) {
    let mut counts = [0; 4];
    for source in history.sources() {
        let id = source.context().job_id;
        let publications = serde_json::to_value(source.publications()).unwrap();
        let training = receipts(pool, "comparison_training", id).await;
        assert_eq!(
            training.len(),
            usize::from(!publications["training"].is_null())
        );
        if let Some(actual) = training.first() {
            assert_eq!(publications["training"]["training"], actual["content"]);
            same_receipt(&publications["training"]["publication"], actual);
            counts[0] += 1;
        }
        let statistics = receipts(pool, "comparison_statistics_batch", id).await;
        assert_eq!(
            publications["statistics"].as_array().unwrap().len(),
            statistics.len()
        );
        for (actual, original) in publications["statistics"]
            .as_array()
            .unwrap()
            .iter()
            .zip(&statistics)
        {
            same_receipt(&actual["receipt"], original);
            for field in ["unit", "first_sample", "samples", "input_page_hashes"] {
                assert_eq!(actual[field], original["content"][field]);
            }
            let models = original["content"]["models"].as_object().unwrap();
            assert_eq!(models.len(), actual["models"].as_object().unwrap().len());
            for (baseline, body) in models {
                let evidence = &actual["models"][baseline];
                assert_eq!(evidence["status"], body["status"]);
                if body["status"] == "calculated" {
                    assert_eq!(evidence["scale_status"], body["scale_status"]);
                    assert_eq!(evidence["content_hash"], body["statistics"]["content_hash"]);
                    for purpose in ["training", "tuning"] {
                        for key in ["sample_count", "eligible_samples", "positive_samples"] {
                            assert_eq!(evidence[purpose][key], body["statistics"][purpose][key]);
                        }
                        assert_eq!(
                            evidence[purpose]["groups"],
                            json!(
                                body["statistics"][purpose]["combined_groups"]
                                    .as_array()
                                    .unwrap()
                                    .len()
                            )
                        );
                    }
                } else {
                    assert_eq!(evidence, body);
                }
            }
            counts[1] += 1;
        }
        let predictions = receipts(pool, "comparison_prediction_batch", id).await;
        assert_eq!(
            publications["predictions"].as_array().unwrap().len(),
            predictions.len()
        );
        for (actual, original) in publications["predictions"]
            .as_array()
            .unwrap()
            .iter()
            .zip(&predictions)
        {
            same_receipt(&actual["receipt"], original);
            for field in [
                "unit",
                "first_sample",
                "registered_samples",
                "input_page_hash",
                "original_page_hash",
                "model_set_hash",
                "policy",
                "model_publications",
            ] {
                assert_eq!(actual[field], original["content"][field]);
            }
            let rows = original["content"]["samples"].as_array().unwrap();
            assert_eq!(actual["samples"], json!(rows.len()));
            let first = actual["first_sample"].as_u64().unwrap() as usize;
            for (offset, row) in rows.iter().enumerate() {
                assert_eq!(
                    row["ordinal"],
                    json!(source.original().rows()[first + offset].ordinal())
                );
            }
            counts[2] += 1;
        }
        let results = receipts(pool, "comparison_result", id).await;
        assert_eq!(
            results.len(),
            usize::from(!publications["summary"].is_null())
        );
        if let Some(original) = results.first() {
            let actual = &publications["summary"];
            same_receipt(&actual["receipt"], original);
            for field in [
                "unit",
                "original_counts",
                "training_publication",
                "model_publications",
                "prediction_publications",
                "detection",
                "delay",
            ] {
                assert_eq!(actual[field], original["content"][field]);
            }
            counts[3] += 1;
        }
    }
    println!(
        "complete comparison publications: {counts:?} training/statistics/prediction/summary; physical receipts, original states/counts and full summary match stored bodies"
    );
    Box::pin(super::comparison_uses::assert_projection(pool, history)).await;
}

pub(super) async fn terminal_cases(pool: &PgPool, scopes: &ValidationRegistrationScopes) {
    let store = PgStore::for_fixtures(pool.clone());
    let original: Uuid = sqlx::query_scalar(
        "SELECT job_id FROM comparison_intent WHERE expected_samples>0 ORDER BY job_id LIMIT 1",
    )
    .fetch_one(pool)
    .await
    .unwrap();
    let mut request = store
        .comparison_registration(original)
        .await
        .unwrap()
        .request()
        .clone();
    request.intent_key = "synthetic-history-statistics-only".into();
    let id = Box::pin(store.create_comparison_job(&request))
        .await
        .unwrap()
        .id;
    let reg = store.comparison_registration(id).await.unwrap();
    let training = Box::pin(prepare_comparison_training(&store, &reg, &|| Ok(())))
        .await
        .unwrap();
    let statistics = Box::pin(prepare_comparison_statistics(
        &store,
        &reg,
        &training,
        0,
        &|| Ok(()),
    ))
    .await
    .unwrap();
    let lease = store
        .claim_comparison_statistics(id)
        .await
        .unwrap()
        .unwrap();
    store
        .commit_comparison_statistics(&lease, &reg, &training, &statistics)
        .await
        .unwrap();
    store.cancel_m1(id).await.unwrap();
    let one = super::super::comparison_body_queries::readonly(pool).await;
    let reader = PgStore::for_fixtures(one.clone());
    let history = reader
        .validation_comparison_model_history(query(scopes), &|| Ok(()))
        .await
        .unwrap();
    let source = history
        .sources()
        .iter()
        .find(|s| s.context().job_id == id)
        .unwrap();
    assert_eq!(source.state_at_snapshot(), "cancelled");
    assert!(source.publications().training().is_some());
    assert_eq!(source.publications().statistics().len(), 1);
    assert!(
        source
            .models()
            .values()
            .all(|m| matches!(m, ValidationPriorModel::Unpublished { .. }))
    );
    assert!(
        source.publications().predictions().is_empty() && source.publications().summary().is_none()
    );
    assert_projection(pool, &history).await;
    drop(history);
    for (table, job) in [
        ("comparison_training", id),
        ("comparison_statistics_batch", id),
        ("comparison_prediction_batch", original),
        ("comparison_result", original),
    ] {
        let (ordinal, saved): (i32, Value) = sqlx::query_as(AssertSqlSafe(format!(
            "SELECT ordinal,content FROM {table} WHERE job_id=$1 ORDER BY ordinal LIMIT 1"
        )))
        .bind(job)
        .fetch_one(pool)
        .await
        .unwrap();
        let mut corrupt = saved.clone();
        corrupt["unexpected_same_root_field"] = json!(true);
        replace(pool, table, job, ordinal, corrupt).await;
        let rejected = reader
            .validation_comparison_model_history(query(scopes), &|| Ok(()))
            .await;
        replace(pool, table, job, ordinal, saved).await;
        assert_eq!(rejected.unwrap_err().code(), "context_conflict", "{table}");
    }
    future_publication(pool, &one, &reader, scopes, id).await;
    reader
        .validation_comparison_model_history(query(scopes), &|| Ok(()))
        .await
        .unwrap();
    one.close().await;
    println!(
        "comparison history: real nonempty statistics-only cancellation, all non-model same-root body faults and anchor-to-read future publication rejection verified"
    );
}
async fn replace(pool: &PgPool, table: &'static str, id: Uuid, ordinal: i32, value: Value) {
    let mut tx = pool.begin().await.unwrap();
    sqlx::query("SET LOCAL session_replication_role=replica")
        .execute(&mut *tx)
        .await
        .unwrap();
    sqlx::query(AssertSqlSafe(format!(
        "UPDATE {table} SET content=$3 WHERE job_id=$1 AND ordinal=$2"
    )))
    .bind(id)
    .bind(ordinal)
    .bind(value)
    .execute(&mut *tx)
    .await
    .unwrap();
    tx.commit().await.unwrap();
}
async fn clocks(pool: &PgPool, id: Uuid, values: [DateTime<Utc>; 3]) {
    let mut tx = pool.begin().await.unwrap();
    sqlx::query("SET LOCAL session_replication_role=replica")
        .execute(&mut *tx)
        .await
        .unwrap();
    for (statement, at) in [
        (
            "UPDATE comparison_statistics_batch SET committed_at=$2 WHERE job_id=$1 AND ordinal=0",
            values[0],
        ),
        (
            "UPDATE m1_committed_unit SET committed_at=$2 WHERE job_id=$1 AND ordinal=0",
            values[1],
        ),
        (
            "UPDATE m1_attempt SET ended_at=$2 WHERE job_id=$1",
            values[2],
        ),
    ] {
        sqlx::query(statement)
            .bind(id)
            .bind(at)
            .execute(&mut *tx)
            .await
            .unwrap();
    }
    tx.commit().await.unwrap();
}
async fn future_publication(
    pool: &PgPool,
    one: &PgPool,
    reader: &PgStore,
    scopes: &ValidationRegistrationScopes,
    id: Uuid,
) {
    let (a,b,c):(DateTime<Utc>,DateTime<Utc>,DateTime<Utc>)=sqlx::query_as("SELECT s.committed_at,u.committed_at,a.ended_at FROM comparison_statistics_batch s JOIN m1_committed_unit u ON u.job_id=s.job_id AND u.ordinal=s.ordinal JOIN m1_attempt a ON a.job_id=s.job_id AND a.generation=s.generation WHERE s.job_id=$1 AND s.ordinal=0").bind(id).fetch_one(pool).await.unwrap();
    let future: DateTime<Utc> = sqlx::query_scalar("SELECT clock_timestamp()+interval '1 second'")
        .fetch_one(pool)
        .await
        .unwrap();
    clocks(pool, id, [future; 3]).await;
    let pid: i32 = sqlx::query_scalar("SELECT pg_backend_pid()")
        .fetch_one(one)
        .await
        .unwrap();
    let mut lock = pool.begin().await.unwrap();
    sqlx::query("LOCK TABLE validation_preparation IN ACCESS EXCLUSIVE MODE")
        .execute(&mut *lock)
        .await
        .unwrap();
    let wait = async {
        let deadline = Instant::now() + Duration::from_secs(2);
        loop {
            let blocked:bool=sqlx::query_scalar("SELECT EXISTS(SELECT 1 FROM pg_stat_activity WHERE pid=$1 AND wait_event_type='Lock')").bind(pid).fetch_one(pool).await.unwrap();
            if blocked {
                break;
            }
            assert!(Instant::now() < deadline);
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
        let before: DateTime<Utc> = sqlx::query_scalar("SELECT clock_timestamp()")
            .fetch_one(pool)
            .await
            .unwrap();
        assert!(before < future);
        loop {
            let now: DateTime<Utc> = sqlx::query_scalar("SELECT clock_timestamp()")
                .fetch_one(pool)
                .await
                .unwrap();
            if now > future {
                break;
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
        lock.rollback().await.unwrap();
    };
    let (rejected, ()) = tokio::join!(
        reader.validation_comparison_model_history(query(scopes), &|| Ok(())),
        wait
    );
    clocks(pool, id, [a, b, c]).await;
    let AppError::Domain(error) = rejected.unwrap_err() else {
        panic!("expected original scan clock conflict");
    };
    assert_eq!(error.field, "validation_model_history_publication_clock");
}
