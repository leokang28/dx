//! Real immutable publications; all fault injection is in SQLx-owned databases.
use super::comparison_model_persistence::{empty_source, prepare, ready};
use super::*;
use dx::{
    application::{
        comparison_model::freeze_comparison_model,
        comparison_model_persistence::ComparisonModelRepository,
        comparison_model_publication::ComparisonModelReadRepository,
        comparison_runs::ComparisonRepository, comparison_training::prepare_comparison_training,
    },
    domain::research_capabilities::ResearchBaseline,
};
use serde_json::Value;

fn value(v: &impl serde::Serialize) -> Value {
    serde_json::to_value(v).unwrap()
}
async fn facts(pool: &PgPool, id: Uuid) -> Vec<String> {
    sqlx::query_scalar("SELECT v FROM (SELECT 'job|'||to_jsonb(j)::text AS v FROM m1_job j WHERE id=$1 UNION ALL SELECT 'attempt|'||to_jsonb(a)::text FROM m1_attempt a WHERE job_id=$1 UNION ALL SELECT 'intent|'||to_jsonb(i)::text FROM comparison_intent i WHERE job_id=$1 UNION ALL SELECT 'input|'||to_jsonb(i)::text FROM comparison_input i WHERE job_id=$1 UNION ALL SELECT 'train|'||to_jsonb(t)::text FROM comparison_training t WHERE job_id=$1 UNION ALL SELECT 'batch|'||to_jsonb(b)::text FROM comparison_statistics_batch b WHERE job_id=$1 UNION ALL SELECT 'model|'||to_jsonb(m)::text FROM comparison_model m WHERE job_id=$1 UNION ALL SELECT 'receipt|'||to_jsonb(u)::text FROM m1_committed_unit u WHERE job_id=$1) x ORDER BY v")
        .bind(id).fetch_all(pool).await.unwrap()
}
async fn readonly(pool: &PgPool) -> PgPool {
    sqlx::postgres::PgPoolOptions::new()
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

#[sqlx::test(migrations = "./migrations")]
async fn comparison_model_publication_seven_readonly_original_generations_after_cancel(
    pool: PgPool,
) {
    let (store, reg, train) = ready(&pool).await;
    let old = super::research_registration::old_products(&pool).await;
    let mut lease = store
        .claim_comparison_model(reg.job_id())
        .await
        .unwrap()
        .unwrap();
    let connection = readonly(&pool).await;
    let reader = PgStore::new(connection.clone());
    let mut originals = Vec::new();
    for b in ResearchBaseline::ALL {
        if b == ResearchBaseline::B1 {
            store.end_m1(&lease, None).await.unwrap();
            lease = store
                .claim_comparison_model(reg.job_id())
                .await
                .unwrap()
                .unwrap();
        }
        let prepared = prepare(&store, &reg, b).await;
        let model = freeze_comparison_model(&reg, &train, prepared.input(), 0, &|| Ok(())).unwrap();
        lease.job = store
            .commit_comparison_model(&lease, &reg, &train, &model, 0)
            .await
            .unwrap();
        let before = facts(&pool, reg.job_id()).await;
        let actual = reader
            .comparison_model_publication(&reg, &train, &model, 4096)
            .await
            .unwrap();
        let physical: Value = sqlx::query_scalar("SELECT jsonb_build_object('job_id',m.job_id,'ordinal',m.ordinal,'header_hash',m.header_hash,'content_hash',m.content_hash,'build_fingerprint',j.build_fingerprint,'generation',m.generation,'owner_token',m.owner_token,'committed_at',m.committed_at,'receipt_committed_at',u.committed_at) FROM comparison_model m JOIN m1_job j ON j.id=m.job_id JOIN m1_committed_unit u ON u.job_id=m.job_id AND u.ordinal=m.ordinal WHERE m.job_id=$1 AND m.ordinal=$2")
            .bind(reg.job_id()).bind(model.unit().ordinal as i32).fetch_one(&pool).await.unwrap();
        let mut expected = value(&actual);
        // PostgreSQL formats UTC as +00:00; compare instants independently.
        for field in ["committed_at", "receipt_committed_at"] {
            assert_eq!(
                chrono::DateTime::parse_from_rfc3339(expected[field].as_str().unwrap()).unwrap(),
                chrono::DateTime::parse_from_rfc3339(physical[field].as_str().unwrap()).unwrap()
            );
            expected[field] = physical[field].clone();
        }
        assert_eq!(expected, physical);
        assert_eq!(
            actual.generation(),
            if b == ResearchBaseline::B0 { 2 } else { 3 }
        );
        actual
            .validate_binding(&reg, model.unit().ordinal, model.content_hash())
            .unwrap();
        assert_eq!(
            actual,
            reader
                .comparison_model_publication(&reg, &train, &model, 0)
                .await
                .unwrap()
        );
        assert_eq!(facts(&pool, reg.job_id()).await, before);
        originals.push(actual);
    }
    store.end_m1(&lease, None).await.unwrap();
    store.cancel_m1(reg.job_id()).await.unwrap();
    let cancelled = facts(&pool, reg.job_id()).await;
    for (b, original) in ResearchBaseline::ALL.into_iter().zip(originals) {
        let prepared = prepare(&reader, &reg, b).await;
        let model = freeze_comparison_model(&reg, &train, prepared.input(), 0, &|| Ok(())).unwrap();
        assert_eq!(
            reader
                .comparison_model_publication(&reg, &train, &model, 0)
                .await
                .unwrap(),
            original
        );
    }
    assert_eq!(facts(&pool, reg.job_id()).await, cancelled);
    assert_eq!(super::research_registration::old_products(&pool).await, old);
    connection.close().await;
}

#[sqlx::test(migrations = "./migrations")]
async fn comparison_model_publication_rejects_same_root_body_and_byte_count(pool: PgPool) {
    let (store, reg, train) = ready(&pool).await;
    let lease = store
        .claim_comparison_model(reg.job_id())
        .await
        .unwrap()
        .unwrap();
    let prepared = prepare(&store, &reg, ResearchBaseline::B0).await;
    let model = freeze_comparison_model(&reg, &train, prepared.input(), 0, &|| Ok(())).unwrap();
    store
        .commit_comparison_model(&lease, &reg, &train, &model, 0)
        .await
        .unwrap();
    sqlx::query("ALTER TABLE comparison_model DISABLE TRIGGER USER")
        .execute(&pool)
        .await
        .unwrap();
    let original = value(&model);
    let mut bad = original.clone();
    let seed = bad["model"]["prepared"]["model"]["random_seed"]
        .as_str()
        .unwrap();
    assert_eq!(seed.len(), 16);
    let replacement = if seed.starts_with('0') { "1" } else { "0" };
    let changed_seed = format!("{replacement}{}", &seed[1..]);
    bad["model"]["prepared"]["model"]["random_seed"] = changed_seed.into();
    assert_ne!(bad, original);
    assert_eq!(
        serde_json::to_vec(&bad).unwrap().len(),
        serde_json::to_vec(&original).unwrap().len()
    );
    sqlx::query("UPDATE comparison_model SET content=$2 WHERE job_id=$1")
        .bind(reg.job_id())
        .bind(&bad)
        .execute(&pool)
        .await
        .unwrap();
    let damaged = facts(&pool, reg.job_id()).await;
    assert_eq!(
        store
            .comparison_model_publication(&reg, &train, &model, 0)
            .await
            .unwrap_err()
            .code(),
        "context_conflict"
    );
    assert_eq!(facts(&pool, reg.job_id()).await, damaged);
    sqlx::query(
        "UPDATE comparison_model SET content=$2,canonical_bytes=canonical_bytes+1 WHERE job_id=$1",
    )
    .bind(reg.job_id())
    .bind(&original)
    .execute(&pool)
    .await
    .unwrap();
    assert_eq!(
        store
            .comparison_model_publication(&reg, &train, &model, 0)
            .await
            .unwrap_err()
            .code(),
        "context_conflict"
    );
}

#[sqlx::test(migrations = "./migrations")]
async fn comparison_model_publication_rejects_registration_train_and_frozen_roots(pool: PgPool) {
    let (store, reg, train) = ready(&pool).await;
    let lease = store
        .claim_comparison_model(reg.job_id())
        .await
        .unwrap()
        .unwrap();
    let prepared = prepare(&store, &reg, ResearchBaseline::B0).await;
    let model = freeze_comparison_model(&reg, &train, prepared.input(), 0, &|| Ok(())).unwrap();
    store
        .commit_comparison_model(&lease, &reg, &train, &model, 0)
        .await
        .unwrap();
    for (table, column, original, bad) in [
        (
            "comparison_intent",
            "header",
            value(reg.header()),
            "jsonb_set(header,'{plan,model_schema_hash}',to_jsonb(repeat('f',64)))",
        ),
        (
            "comparison_training",
            "content",
            value(&train),
            "jsonb_set(content,'{scales,B1,scaler,parameter_hash}',to_jsonb(repeat('f',64)))",
        ),
    ] {
        sqlx::query(sqlx::AssertSqlSafe(format!(
            "ALTER TABLE {table} DISABLE TRIGGER USER"
        )))
        .execute(&pool)
        .await
        .unwrap();
        sqlx::query(sqlx::AssertSqlSafe(format!(
            "UPDATE {table} SET {column}={bad} WHERE job_id=$1"
        )))
        .bind(reg.job_id())
        .execute(&pool)
        .await
        .unwrap();
        let changed = facts(&pool, reg.job_id()).await;
        assert_eq!(
            store
                .comparison_model_publication(&reg, &train, &model, 0)
                .await
                .unwrap_err()
                .code(),
            "context_conflict"
        );
        assert_eq!(facts(&pool, reg.job_id()).await, changed);
        sqlx::query(sqlx::AssertSqlSafe(format!(
            "UPDATE {table} SET {column}=$2 WHERE job_id=$1"
        )))
        .bind(reg.job_id())
        .bind(original)
        .execute(&pool)
        .await
        .unwrap();
    }
    sqlx::query("ALTER TABLE comparison_input DISABLE TRIGGER USER")
        .execute(&pool)
        .await
        .unwrap();
    sqlx::query("UPDATE comparison_input SET content_hash=repeat('f',64),content=jsonb_set(content,'{content_hash}',to_jsonb(repeat('f',64))) WHERE job_id=$1")
        .bind(reg.job_id())
        .execute(&pool)
        .await
        .unwrap();
    assert_eq!(
        store
            .comparison_model_publication(&reg, &train, &model, 0)
            .await
            .unwrap_err()
            .code(),
        "context_conflict"
    );
}

#[sqlx::test(migrations = "./migrations")]
async fn comparison_model_publication_rejects_invalid_attempt_and_receipt_clocks(pool: PgPool) {
    let (store, reg, train) = ready(&pool).await;
    let lease = store
        .claim_comparison_model(reg.job_id())
        .await
        .unwrap()
        .unwrap();
    let prepared = prepare(&store, &reg, ResearchBaseline::B0).await;
    let model = freeze_comparison_model(&reg, &train, prepared.input(), 0, &|| Ok(())).unwrap();
    store
        .commit_comparison_model(&lease, &reg, &train, &model, 0)
        .await
        .unwrap();
    store.end_m1(&lease, None).await.unwrap();
    for (table, column, expression, condition) in [
        (
            "m1_attempt",
            "owner_token",
            "gen_random_uuid()",
            "generation=2",
        ),
        (
            "m1_attempt",
            "started_at",
            "clock_timestamp()+interval '1 day'",
            "generation=2",
        ),
        ("m1_attempt", "ended_at", "started_at", "generation=2"),
        (
            "comparison_model",
            "committed_at",
            "clock_timestamp()+interval '1 day'",
            "baseline='B0'",
        ),
        (
            "m1_committed_unit",
            "committed_at",
            "clock_timestamp()+interval '1 day'",
            "ordinal=1",
        ),
    ] {
        let mut tx = pool.begin().await.unwrap();
        // Publish a fault only in this test database, then restore its exact value.
        sqlx::query("SET LOCAL session_replication_role=replica")
            .execute(&mut *tx)
            .await
            .unwrap();
        sqlx::query(sqlx::AssertSqlSafe(format!(
            "UPDATE {table} SET {column}={expression} WHERE job_id=$1 AND {condition}"
        )))
        .bind(reg.job_id())
        .execute(&mut *tx)
        .await
        .unwrap();
        // Commit fault so the real port's separate read-only snapshot can see it.
        let saved: Value = sqlx::query_scalar(sqlx::AssertSqlSafe(format!(
            "SELECT to_jsonb(t) FROM {table} t WHERE job_id=$1 AND {condition}"
        )))
        .bind(reg.job_id())
        .fetch_one(&pool)
        .await
        .unwrap();
        tx.commit().await.unwrap();
        let damaged = facts(&pool, reg.job_id()).await;
        assert_eq!(
            store
                .comparison_model_publication(&reg, &train, &model, 0)
                .await
                .unwrap_err()
                .code(),
            "context_conflict"
        );
        assert_eq!(facts(&pool, reg.job_id()).await, damaged);
        let mut tx = pool.begin().await.unwrap();
        sqlx::query("SET LOCAL session_replication_role=replica")
            .execute(&mut *tx)
            .await
            .unwrap();
        sqlx::query(sqlx::AssertSqlSafe(format!("UPDATE {table} SET {column}=(jsonb_populate_record(NULL::{table},$2)).{column} WHERE job_id=$1 AND {condition}"))).bind(reg.job_id()).bind(saved).execute(&mut *tx).await.unwrap();
        tx.commit().await.unwrap();
        store
            .comparison_model_publication(&reg, &train, &model, 0)
            .await
            .unwrap();
    }
}

#[sqlx::test(migrations = "./migrations")]
async fn comparison_model_publication_rejects_future_publication_with_valid_order(pool: PgPool) {
    let (store, reg, train) = ready(&pool).await;
    let lease = store
        .claim_comparison_model(reg.job_id())
        .await
        .unwrap()
        .unwrap();
    let prepared = prepare(&store, &reg, ResearchBaseline::B0).await;
    let model = freeze_comparison_model(&reg, &train, prepared.input(), 0, &|| Ok(())).unwrap();
    store
        .commit_comparison_model(&lease, &reg, &train, &model, 0)
        .await
        .unwrap();
    // Keep start <= commit <= receipt and an open attempt, isolating read-clock safety.
    let mut tx = pool.begin().await.unwrap();
    sqlx::query("SET LOCAL session_replication_role=replica")
        .execute(&mut *tx)
        .await
        .unwrap();
    sqlx::query("UPDATE comparison_model SET committed_at=now()+interval '1 day' WHERE job_id=$1")
        .bind(reg.job_id())
        .execute(&mut *tx)
        .await
        .unwrap();
    sqlx::query("UPDATE m1_committed_unit SET committed_at=now()+interval '1 day 1 second' WHERE job_id=$1 AND ordinal=1").bind(reg.job_id()).execute(&mut *tx).await.unwrap();
    tx.commit().await.unwrap();
    let damaged = facts(&pool, reg.job_id()).await;
    assert_eq!(
        store
            .comparison_model_publication(&reg, &train, &model, 0)
            .await
            .unwrap_err()
            .code(),
        "context_conflict"
    );
    assert_eq!(facts(&pool, reg.job_id()).await, damaged);
}

#[sqlx::test(migrations = "./migrations")]
async fn comparison_model_publication_rejects_missing_model_receipt_attempt(pool: PgPool) {
    let (store, reg, train) = ready(&pool).await;
    let lease = store
        .claim_comparison_model(reg.job_id())
        .await
        .unwrap()
        .unwrap();
    let prepared = prepare(&store, &reg, ResearchBaseline::B0).await;
    let model = freeze_comparison_model(&reg, &train, prepared.input(), 0, &|| Ok(())).unwrap();
    store
        .commit_comparison_model(&lease, &reg, &train, &model, 0)
        .await
        .unwrap();
    for (table, condition) in [
        ("comparison_model", "ordinal=1"),
        ("comparison_training", "ordinal=0"),
        ("m1_committed_unit", "ordinal=1"),
        ("m1_attempt", "generation=2"),
    ] {
        let mut tx = pool.begin().await.unwrap();
        sqlx::query("SET LOCAL session_replication_role=replica")
            .execute(&mut *tx)
            .await
            .unwrap();
        let removed: Value = sqlx::query_scalar(sqlx::AssertSqlSafe(format!(
            "DELETE FROM {table} t WHERE job_id=$1 AND {condition} RETURNING to_jsonb(t)"
        )))
        .bind(reg.job_id())
        .fetch_one(&mut *tx)
        .await
        .unwrap();
        tx.commit().await.unwrap();
        let damaged = facts(&pool, reg.job_id()).await;
        assert_eq!(
            store
                .comparison_model_publication(&reg, &train, &model, 0)
                .await
                .unwrap_err()
                .code(),
            "context_conflict"
        );
        assert_eq!(facts(&pool, reg.job_id()).await, damaged);
        let mut tx = pool.begin().await.unwrap();
        sqlx::query("SET LOCAL session_replication_role=replica")
            .execute(&mut *tx)
            .await
            .unwrap();
        sqlx::query(sqlx::AssertSqlSafe(format!(
            "INSERT INTO {table} SELECT * FROM jsonb_populate_record(NULL::{table},$1)"
        )))
        .bind(removed)
        .execute(&mut *tx)
        .await
        .unwrap();
        tx.commit().await.unwrap();
        store
            .comparison_model_publication(&reg, &train, &model, 0)
            .await
            .unwrap();
    }
}

#[sqlx::test(migrations = "./migrations")]
async fn comparison_model_publication_rejects_changed_linear_source_publication(pool: PgPool) {
    let (store, reg, train) = ready(&pool).await;
    let mut lease = store
        .claim_comparison_model(reg.job_id())
        .await
        .unwrap()
        .unwrap();
    for b in [ResearchBaseline::B0, ResearchBaseline::B1] {
        let prepared = prepare(&store, &reg, b).await;
        let model = freeze_comparison_model(&reg, &train, prepared.input(), 0, &|| Ok(())).unwrap();
        lease.job = store
            .commit_comparison_model(&lease, &reg, &train, &model, 0)
            .await
            .unwrap();
        if b == ResearchBaseline::B1 {
            for table in ["comparison_training", "comparison_statistics_batch"] {
                sqlx::query(sqlx::AssertSqlSafe(format!(
                    "ALTER TABLE {table} DISABLE TRIGGER USER"
                )))
                .execute(&pool)
                .await
                .unwrap();
                sqlx::query(sqlx::AssertSqlSafe(format!("UPDATE {table} SET committed_at=committed_at+interval '1 microsecond' WHERE job_id=$1"))).bind(reg.job_id()).execute(&pool).await.unwrap();
                let damaged = facts(&pool, reg.job_id()).await;
                assert_eq!(
                    store
                        .comparison_model_publication(&reg, &train, &model, 0)
                        .await
                        .unwrap_err()
                        .code(),
                    "context_conflict"
                );
                assert_eq!(facts(&pool, reg.job_id()).await, damaged);
                sqlx::query(sqlx::AssertSqlSafe(format!("UPDATE {table} SET committed_at=committed_at-interval '1 microsecond' WHERE job_id=$1"))).bind(reg.job_id()).execute(&pool).await.unwrap();
                store
                    .comparison_model_publication(&reg, &train, &model, 0)
                    .await
                    .unwrap();
            }
        }
    }
}

#[sqlx::test(migrations = "./migrations")]
async fn comparison_model_publication_unpublished_cross_context_and_shared_budget(pool: PgPool) {
    let (store, reg, train) = ready(&pool).await;
    let prepared = prepare(&store, &reg, ResearchBaseline::B0).await;
    let model = freeze_comparison_model(&reg, &train, prepared.input(), 0, &|| Ok(())).unwrap();
    assert_eq!(
        store
            .comparison_model_publication(&reg, &train, &model, 0)
            .await
            .unwrap_err()
            .code(),
        "not_found"
    );
    let mut req = reg.request().clone();
    req.intent_key = "synthetic-model-read-other".into();
    let id = store.create_comparison_job(&req).await.unwrap().id;
    let other = store.comparison_registration(id).await.unwrap();
    let other_train = prepare_comparison_training(&store, &other, &|| Ok(()))
        .await
        .unwrap();
    assert_eq!(
        store
            .comparison_model_publication(&other, &train, &model, 0)
            .await
            .unwrap_err()
            .code(),
        "context_conflict"
    );
    assert_eq!(
        store
            .comparison_model_publication(&reg, &other_train, &model, 0)
            .await
            .unwrap_err()
            .code(),
        "context_conflict"
    );
    let lease = store
        .claim_comparison_model(reg.job_id())
        .await
        .unwrap()
        .unwrap();
    store
        .commit_comparison_model(&lease, &reg, &train, &model, 0)
        .await
        .unwrap();
    let before = facts(&pool, reg.job_id()).await;
    for reserve in [usize::MAX, reg.request().rules.maximum_frozen_bytes - 1024] {
        assert_eq!(
            store
                .comparison_model_publication(&reg, &train, &model, reserve)
                .await
                .unwrap_err()
                .code(),
            "capacity_exceeded"
        );
    }
    store
        .comparison_model_publication(&reg, &train, &model, 4096)
        .await
        .unwrap();
    assert_eq!(facts(&pool, reg.job_id()).await, before);
}

#[sqlx::test(migrations = "./migrations")]
async fn comparison_model_publication_empty_requires_actual_first_b0_train_and_receipt(
    pool: PgPool,
) {
    let (store, view) = empty_source(&pool).await;
    let mut req = super::comparison_samples::request(&view);
    req.intent_key = "synthetic-empty-model-publication".into();
    req.retry.lease_seconds = 300;
    let id = store.create_comparison_job(&req).await.unwrap().id;
    let reg = store.comparison_registration(id).await.unwrap();
    let train = prepare_comparison_training(&store, &reg, &|| Ok(()))
        .await
        .unwrap();
    assert_eq!(reg.header().plan().registered_samples(), 0);
    let mut lease = store.claim_comparison_model(id).await.unwrap().unwrap();
    for b in ResearchBaseline::ALL {
        let prepared = prepare(&store, &reg, b).await;
        let model = freeze_comparison_model(&reg, &train, prepared.input(), 0, &|| Ok(())).unwrap();
        assert_eq!(
            store
                .comparison_model_publication(&reg, &train, &model, 0)
                .await
                .unwrap_err()
                .code(),
            "not_found"
        );
        lease.job = store
            .commit_comparison_model(&lease, &reg, &train, &model, 0)
            .await
            .unwrap();
        let before = facts(&pool, id).await;
        let publication = store
            .comparison_model_publication(&reg, &train, &model, 0)
            .await
            .unwrap();
        assert_eq!(publication.generation(), 1);
        assert_eq!(facts(&pool, id).await, before);
    }
    assert_eq!(
        sqlx::query_scalar::<_, i64>(
            "SELECT count(*) FROM comparison_statistics_batch WHERE job_id=$1"
        )
        .bind(id)
        .fetch_one(&pool)
        .await
        .unwrap(),
        0
    );
    assert_eq!(
        sqlx::query_scalar::<_, i64>("SELECT count(*) FROM m1_committed_unit WHERE job_id=$1")
            .bind(id)
            .fetch_one(&pool)
            .await
            .unwrap(),
        7
    );
}
