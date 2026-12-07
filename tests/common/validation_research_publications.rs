//! Original physical research publication evidence, reusing existing full upstream fixtures.
use super::*;
use chrono::{DateTime, Utc};
use dx::application::{
    research_persistence::ResearchPersistenceRepository,
    research_runs::ResearchRepository,
    validation_registration_scope::{
        ValidationRegistrationScopeQuery, ValidationRegistrationScopes,
    },
    validation_research_input_history::{
        ValidationResearchInputHistory, ValidationResearchInputHistoryQuery,
        ValidationResearchInputHistoryRepository,
    },
};
use sqlx::Row;
use std::time::{Duration, Instant};

fn query(scopes: &ValidationRegistrationScopes) -> ValidationResearchInputHistoryQuery<'_> {
    ValidationResearchInputHistoryQuery {
        scopes,
        reserved_bytes: 0,
        previous_source_bytes: scopes.source_bytes_used(),
        previous_visits: scopes.reference_visits(),
        timeout_seconds: 300,
    }
}
pub(super) async fn assert_projection(pool: &PgPool, history: &ValidationResearchInputHistory) {
    assert_eq!(history.sources().len(), history.publications().len());
    let mut rows = 0;
    for (source, publications) in history.sources().iter().zip(history.publications()) {
        let view = publications.view();
        assert_eq!(view.context.job_id, source.job_id());
        assert_eq!(view.context.read_as_of, history.snapshot_read_at());
        assert_eq!(view.counts.registered, source.rows().len());
        let expected: Vec<(i32,i64,DateTime<Utc>)> = sqlx::query_as("SELECT ordinal,generation,committed_at FROM m1_committed_unit WHERE job_id=$1 ORDER BY ordinal")
            .bind(source.job_id()).fetch_all(pool).await.unwrap();
        let receipts = serde_json::to_value(publications.receipts()).unwrap();
        assert_eq!(receipts.as_array().unwrap().len(), expected.len());
        for (actual, (ordinal, generation, at)) in receipts.as_array().unwrap().iter().zip(expected)
        {
            assert_eq!(actual["ordinal"], ordinal);
            assert_eq!(actual["generation"], generation);
            assert_eq!(
                serde_json::from_value::<DateTime<Utc>>(actual["committed_at"].clone()).unwrap(),
                at
            );
        }
        let headers = sqlx::query("SELECT ordinal,first_sample,sample_count,content_hash FROM research_batch WHERE job_id=$1 ORDER BY ordinal")
            .bind(source.job_id()).fetch_all(pool).await.unwrap();
        assert_eq!(headers.len(), view.batches.len());
        for (header, index) in headers.iter().zip(&view.batches) {
            assert_eq!(header.get::<i32, _>("ordinal") as usize, index.plan.ordinal);
            assert_eq!(
                header.get::<i32, _>("first_sample") as usize,
                index.plan.first_sample
            );
            assert_eq!(
                header.get::<i32, _>("sample_count") as usize,
                index.plan.samples
            );
            assert_eq!(
                header.get::<String, _>("content_hash"),
                index.plan.content_hash
            );
            assert_eq!(
                receipts[index.plan.ordinal]["body_hash"],
                index.plan.content_hash
            );
            assert!(receipts[index.plan.ordinal]["sealed_at"].is_null());
            let samples:Vec<(i32,String,Value)>=sqlx::query_as("SELECT ordinal,sample_id,content FROM research_sample WHERE job_id=$1 AND batch_ordinal=$2 ORDER BY ordinal")
                .bind(source.job_id()).bind(index.plan.ordinal as i32).fetch_all(pool).await.unwrap();
            assert_eq!(samples.len(), index.plan.samples);
            for (ordinal, id, content) in samples {
                let row = &source.rows()[ordinal as usize];
                assert_eq!(row.ordinal(), ordinal as usize);
                assert_eq!(row.sample_id(), id);
                assert_eq!(
                    serde_json::to_value(row.label()).unwrap(),
                    content["outcome"]["label"]
                );
                rows += 1;
            }
        }
        let actual: Option<(Value, DateTime<Utc>)> =
            sqlx::query_as("SELECT content,sealed_at FROM research_result WHERE job_id=$1")
                .bind(source.job_id())
                .fetch_optional(pool)
                .await
                .unwrap();
        match (actual, &view.result) {
            (Some((body, sealed)), Some(result)) => {
                assert_eq!(serde_json::to_value(&result.content).unwrap(), body);
                assert_eq!(
                    serde_json::from_value::<DateTime<Utc>>(
                        receipts[view.expected_batches]["sealed_at"].clone()
                    )
                    .unwrap(),
                    sealed
                );
                assert_eq!(
                    receipts[view.expected_batches]["body_hash"],
                    result.content.content_hash
                );
                assert!(!result.content.model_fitted && !result.content.research_eligible);
            }
            (None, None) => assert!(view.partial),
            _ => panic!("physical research result was omitted or fabricated"),
        }
    }
    println!(
        "research publication evidence: {} complete source directories, {rows} actual published rows, exact generation/commit/seal clocks and full original result bodies",
        history.sources().len()
    );
    Box::pin(super::research_uses::assert_projection(pool, history)).await;
}

async fn replace(pool: &PgPool, statement: &'static str, id: Uuid, value: Value) {
    let mut tx = pool.begin().await.unwrap();
    sqlx::query("SET LOCAL session_replication_role=replica")
        .execute(&mut *tx)
        .await
        .unwrap();
    sqlx::query(statement)
        .bind(id)
        .bind(value)
        .execute(&mut *tx)
        .await
        .unwrap();
    tx.commit().await.unwrap();
}
pub(super) async fn terminal_cases(pool: PgPool) {
    tokio::spawn(async move { Box::pin(terminal_inner(&pool)).await })
        .await
        .unwrap();
}
async fn terminal_inner(pool: &PgPool) {
    let store = PgStore::for_fixtures(pool.clone());
    let parent: Uuid =
        sqlx::query_scalar("SELECT job_id FROM validation_preparation ORDER BY job_id LIMIT 1")
            .fetch_one(pool)
            .await
            .unwrap();
    let registration = super::reads::read(&store, parent).await.unwrap();
    let scopes = store
        .validation_registration_scopes(
            ValidationRegistrationScopeQuery {
                registration: &registration,
                reserved_bytes: 0,
                previous_source_bytes: registration.source_bytes_used(),
                previous_visits: registration.reference_visits(),
                timeout_seconds: 300,
            },
            &|| Ok(()),
        )
        .await
        .unwrap();
    let original: Uuid = sqlx::query_scalar(
        "SELECT job_id FROM research_intent WHERE expected_samples>0 ORDER BY job_id LIMIT 1",
    )
    .fetch_one(pool)
    .await
    .unwrap();
    let partial = Uuid::new_v4();
    let mut tx = pool.begin().await.unwrap();
    super::history_barrier::copy_research(&mut tx, original, partial, true)
        .await
        .unwrap();
    tx.commit().await.unwrap();
    let original = store.research_registration(partial).await.unwrap();
    let lease = store.claim_m1(Some(partial)).await.unwrap().unwrap();
    let batch = original.prepared.batch(0, &original.request.rules).unwrap();
    store.commit_research_batch(&lease, &batch).await.unwrap();
    store.cancel_m1(partial).await.unwrap();
    let one = super::super::comparison_body_queries::readonly(pool).await;
    let reader = PgStore::for_fixtures(one.clone());
    let scan = reader
        .validation_research_input_history(query(&scopes), &|| Ok(()))
        .await
        .unwrap();
    let selected = scan
        .publications()
        .iter()
        .find(|s| s.view().context.job_id == partial)
        .unwrap();
    assert_eq!(selected.receipts().len(), 1);
    assert!(selected.view().partial && selected.view().result.is_none());
    assert_eq!(selected.view().committed_samples, batch.samples.len());
    assert_eq!(store.m1_job(partial).await.unwrap().state, "cancelled");
    assert_projection(pool, &scan).await;

    let body: Value =
        sqlx::query_scalar("SELECT content FROM research_sample WHERE job_id=$1 AND ordinal=0")
            .bind(partial)
            .fetch_one(pool)
            .await
            .unwrap();
    let mut damaged = body.clone();
    damaged["unexpected_same_hash_field"] = json!(true);
    let statement = "UPDATE research_sample SET content=$2 WHERE job_id=$1 AND ordinal=0";
    replace(pool, statement, partial, damaged).await;
    let rejected = reader
        .validation_research_input_history(query(&scopes), &|| Ok(()))
        .await;
    replace(pool, statement, partial, body).await;
    assert_eq!(rejected.unwrap_err().code(), "context_conflict");

    let result_id: Uuid =
        sqlx::query_scalar("SELECT job_id FROM research_result ORDER BY job_id LIMIT 1")
            .fetch_one(pool)
            .await
            .unwrap();
    let result_body: Value =
        sqlx::query_scalar("SELECT content FROM research_result WHERE job_id=$1")
            .bind(result_id)
            .fetch_one(pool)
            .await
            .unwrap();
    let mut damaged = result_body.clone();
    damaged["model_fitted"] = json!(true);
    let statement = "UPDATE research_result SET content=$2 WHERE job_id=$1";
    replace(pool, statement, result_id, damaged).await;
    let rejected = reader
        .validation_research_input_history(query(&scopes), &|| Ok(()))
        .await;
    replace(pool, statement, result_id, result_body).await;
    assert_eq!(rejected.unwrap_err().code(), "context_conflict");
    future_seal(pool, &one, &reader, &scopes, result_id).await;
    reader
        .validation_research_input_history(query(&scopes), &|| Ok(()))
        .await
        .unwrap();
    Box::pin(super::comparison_publications::terminal_cases(
        pool, &scopes,
    ))
    .await;
    one.close().await;
}

async fn future_seal(
    pool: &PgPool,
    one: &PgPool,
    reader: &PgStore,
    scopes: &ValidationRegistrationScopes,
    id: Uuid,
) {
    let saved: DateTime<Utc> =
        sqlx::query_scalar("SELECT sealed_at FROM research_result WHERE job_id=$1")
            .bind(id)
            .fetch_one(pool)
            .await
            .unwrap();
    let future: DateTime<Utc> = sqlx::query_scalar("SELECT clock_timestamp()+interval '1 second'")
        .fetch_one(pool)
        .await
        .unwrap();
    let statement = "UPDATE research_result SET sealed_at=($2#>>'{}')::timestamptz WHERE job_id=$1";
    replace(pool, statement, id, json!(future)).await;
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
        assert!(
            before < future,
            "fixture must establish its snapshot before the physical seal clock"
        );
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
        reader.validation_research_input_history(query(scopes), &|| Ok(())),
        wait
    );
    replace(pool, statement, id, json!(saved)).await;
    assert_eq!(
        rejected.unwrap_err().code(),
        "context_conflict",
        "a seal between the scan anchor and later reads must not disappear from the physical catalogue"
    );
    println!(
        "research publication history: real nonempty cancelled prefix, same-root sample/result corruption and physical seal later than scan anchor but earlier than actual fetch all verified"
    );
}
