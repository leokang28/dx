//! Database contract only. Runtime Summary claim and submission are separate.
use super::*;
use dx::application::{
    comparison_prediction_persistence::ComparisonPredictionRepository,
    comparison_runs::{ComparisonRegistration, ComparisonRepository},
    comparison_summary_preparation::prepare_comparison_summary,
};
use dx::domain::m1_job::M1Lease;
use serde_json::{Value, json};

fn value(v: &impl serde::Serialize) -> Value {
    serde_json::to_value(v).unwrap()
}
async fn ready(pool: &PgPool) -> (PgStore, ComparisonRegistration, M1Lease, Value) {
    let (store, reg, models, prediction) =
        super::comparison_prediction_persistence::ready(pool).await;
    let mut lease = store
        .claim_comparison_prediction(reg.job_id())
        .await
        .unwrap()
        .unwrap();
    lease.job = store
        .commit_comparison_prediction(&lease, &reg, &models, &prediction, 0)
        .await
        .unwrap();
    let summary = prepare_comparison_summary(&store, &reg, 0, &|| Ok(()))
        .await
        .unwrap();
    assert_eq!(summary.unit().ordinal, lease.job.checkpoint);
    (store, reg, lease, value(&summary))
}
async fn insert(
    tx: &mut sqlx::Transaction<'_, sqlx::Postgres>,
    lease: &M1Lease,
    body: &Value,
) -> Result<(), sqlx::Error> {
    let text = serde_json::to_string(body).unwrap();
    sqlx::query("INSERT INTO comparison_result(job_id,ordinal,generation,owner_token,registered_samples,header_hash,training_hash,model_set_hash,content_hash,canonical_bytes,content) VALUES($1,$2,$3,$4,$5,$6,$7,$8,$9,$10,$11::text::jsonb)")
        .bind(lease.job.id).bind(lease.job.checkpoint as i32).bind(lease.job.generation).bind(lease.owner_token)
        .bind(body["original_counts"]["registered"].as_i64().unwrap() as i32)
        .bind(body["header_hash"].as_str().unwrap()).bind(body["training_publication"]["content_hash"].as_str().unwrap())
        .bind(body["model_set_hash"].as_str().unwrap()).bind(body["content_hash"].as_str().unwrap())
        .bind(text.len() as i32).bind(text).execute(&mut **tx).await?;
    Ok(())
}
async fn references(
    tx: &mut sqlx::Transaction<'_, sqlx::Postgres>,
    id: Uuid,
    omit: &str,
) -> Result<(), sqlx::Error> {
    sqlx::query("INSERT INTO comparison_result_model(job_id,baseline,model_ordinal,model_hash) SELECT job_id,baseline,ordinal,content_hash FROM comparison_model WHERE job_id=$1 AND baseline<>$2")
        .bind(id).bind(if omit=="model" { "B6" } else { "" }).execute(&mut **tx).await?;
    if omit != "prediction" {
        sqlx::query("INSERT INTO comparison_result_prediction(job_id,input_page,prediction_ordinal,prediction_hash) SELECT job_id,input_page,ordinal,content_hash FROM comparison_prediction_batch WHERE job_id=$1")
            .bind(id).execute(&mut **tx).await?;
    }
    Ok(())
}
async fn finish(
    tx: &mut sqlx::Transaction<'_, sqlx::Postgres>,
    lease: &M1Lease,
    mode: &str,
) -> Result<(), sqlx::Error> {
    if mode != "receipt" {
        sqlx::query("INSERT INTO m1_committed_unit(job_id,ordinal,generation) VALUES($1,$2,$3)")
            .bind(lease.job.id)
            .bind(lease.job.checkpoint as i32)
            .bind(lease.job.generation)
            .execute(&mut **tx)
            .await?;
    }
    if mode != "terminal" {
        sqlx::query("UPDATE m1_job SET checkpoint=checkpoint+1,state='succeeded',owner_token=NULL,lease_until=NULL,last_progress_at=clock_timestamp(),updated_at=clock_timestamp() WHERE id=$1")
            .bind(lease.job.id).execute(&mut **tx).await?;
    }
    if mode != "attempt" {
        sqlx::query("UPDATE m1_attempt SET outcome='succeeded',ended_at=clock_timestamp() WHERE job_id=$1 AND generation=$2")
            .bind(lease.job.id)
            .bind(lease.job.generation)
            .execute(&mut **tx)
            .await?;
    }
    Ok(())
}
async fn commit(pool: &PgPool, lease: &M1Lease, body: &Value) -> Result<(), sqlx::Error> {
    let mut tx = pool.begin().await?;
    sqlx::query("SET LOCAL statement_timeout='5s'")
        .execute(&mut *tx)
        .await?;
    insert(&mut tx, lease, body).await?;
    references(&mut tx, lease.job.id, "").await?;
    finish(&mut tx, lease, "").await?;
    tx.commit().await
}
async fn facts(pool: &PgPool, id: Uuid) -> Vec<String> {
    let mut result = super::comparison_prediction_persistence::facts(pool, id).await;
    for query in [
        "SELECT 'result|'||to_jsonb(r)::text FROM comparison_result r WHERE job_id=$1",
        "SELECT 'result_model|'||to_jsonb(r)::text FROM comparison_result_model r WHERE job_id=$1 ORDER BY baseline",
        "SELECT 'result_prediction|'||to_jsonb(r)::text FROM comparison_result_prediction r WHERE job_id=$1 ORDER BY input_page",
    ] {
        result.extend(
            sqlx::query_scalar::<_, String>(query)
                .bind(id)
                .fetch_all(pool)
                .await
                .unwrap(),
        );
    }
    result
}
fn rejected(error: sqlx::Error) {
    let code = error.as_database_error().and_then(|e| e.code());
    assert!(
        matches!(code.as_deref(), Some("23514" | "23503")),
        "{error}"
    );
}

#[sqlx::test(migrations = "./migrations")]
async fn comparison_summary_storage_complete_result_and_terminal_are_immutable(pool: PgPool) {
    let (store, reg, lease, body) = ready(&pool).await;
    let old = super::research_registration::old_products(&pool).await;
    commit(&pool, &lease, &body).await.unwrap();
    let saved: Value = sqlx::query_scalar("SELECT content FROM comparison_result WHERE job_id=$1")
        .bind(reg.job_id())
        .fetch_one(&pool)
        .await
        .unwrap();
    assert_eq!(saved, body);
    let job = store.m1_job(reg.job_id()).await.unwrap();
    assert_eq!(job.state, "succeeded");
    assert_eq!(job.checkpoint, job.total_units);
    let counts: (i64,i64,i64) = sqlx::query_as("SELECT (SELECT count(*) FROM comparison_result_model WHERE job_id=$1),(SELECT count(*) FROM comparison_result_prediction WHERE job_id=$1),(SELECT count(*) FROM m1_committed_unit WHERE job_id=$1)")
        .bind(job.id).fetch_one(&pool).await.unwrap();
    assert_eq!(counts, (7, 1, job.total_units as i64));
    let before = facts(&pool, job.id).await;
    for statement in [
        "UPDATE comparison_result SET job_id=job_id WHERE job_id=$1",
        "DELETE FROM comparison_result WHERE job_id=$1",
        "UPDATE comparison_result_model SET job_id=job_id WHERE job_id=$1",
        "DELETE FROM comparison_result_model WHERE job_id=$1",
        "UPDATE comparison_result_prediction SET job_id=job_id WHERE job_id=$1",
        "DELETE FROM comparison_result_prediction WHERE job_id=$1",
    ] {
        let error = sqlx::query(statement)
            .bind(job.id)
            .execute(&pool)
            .await
            .unwrap_err();
        assert_eq!(
            error.as_database_error().unwrap().code().as_deref(),
            Some("55000")
        );
    }
    assert!(commit(&pool, &lease, &body).await.is_err());
    assert_eq!(facts(&pool, job.id).await, before);
    assert_eq!(super::research_registration::old_products(&pool).await, old);
}

#[sqlx::test(migrations = "./migrations")]
async fn comparison_summary_storage_requires_result_references_receipt_terminal_and_attempt(
    pool: PgPool,
) {
    let (_, reg, lease, body) = ready(&pool).await;
    let before = facts(&pool, reg.job_id()).await;
    for mode in [
        "only_result",
        "no_result",
        "model",
        "prediction",
        "receipt",
        "terminal",
        "attempt",
    ] {
        let mut tx = pool.begin().await.unwrap();
        if mode != "no_result" {
            insert(&mut tx, &lease, &body).await.unwrap();
        }
        if mode != "only_result" {
            if mode != "no_result" {
                references(&mut tx, reg.job_id(), mode).await.unwrap();
            }
            finish(&mut tx, &lease, mode).await.unwrap();
        }
        rejected(tx.commit().await.unwrap_err());
        assert_eq!(facts(&pool, reg.job_id()).await, before, "{mode}");
    }
    commit(&pool, &lease, &body).await.unwrap();
}

#[sqlx::test(migrations = "./migrations")]
async fn comparison_summary_storage_rejects_missing_or_changed_publications(pool: PgPool) {
    let (_, reg, lease, body) = ready(&pool).await;
    let before = facts(&pool, reg.job_id()).await;
    for variant in 0..8 {
        let mut bad = body.clone();
        match variant {
            0 => {
                bad["model_publications"]
                    .as_object_mut()
                    .unwrap()
                    .remove("B6");
            }
            1 => bad["model_publications"]["B6"]["generation"] = 99.into(),
            2 => bad["training_publication"]["owner_token"] = Uuid::new_v4().to_string().into(),
            3 => bad["prediction_publications"] = json!([]),
            4 => bad["prediction_publications"][0]["content_hash"] = "f".repeat(64).into(),
            5 => {
                bad["prediction_publications"][0]["receipt_committed_at"] =
                    "2099-01-01T00:00:00Z".into()
            }
            6 => bad["header_hash"] = "f".repeat(64).into(),
            _ => bad["model_set_hash"] = "f".repeat(64).into(),
        }
        rejected(commit(&pool, &lease, &bad).await.unwrap_err());
        assert_eq!(facts(&pool, reg.job_id()).await, before, "{variant}");
    }
    commit(&pool, &lease, &body).await.unwrap();
}

#[sqlx::test(migrations = "./migrations")]
async fn comparison_summary_storage_rejects_truncated_dates_scopes_components_and_episodes(
    pool: PgPool,
) {
    let (_, reg, lease, body) = ready(&pool).await;
    let before = facts(&pool, reg.job_id()).await;
    for variant in 0..10 {
        let mut bad = body.clone();
        match variant {
            0 => bad["detection"]["source_dates"] = json!([]),
            1 => bad["detection"]["detectors"][0]["total"]["all"]["registered"] = 0.into(),
            2 => {
                bad["detection"]["detectors"][0]["total"]["stages"]
                    .as_object_mut()
                    .unwrap()
                    .remove("train");
            }
            3 => bad["detection"]["detectors"][0]["days"] = json!({}),
            4 => {
                bad["detection"]["detectors"].as_array_mut().unwrap().pop();
            }
            5 => {
                bad["detection"]["detectors"][0]["identity"]["component"] =
                    json!({"kind":"selected_linear"});
                bad["delay"]["detectors"][0] = bad["detection"]["detectors"][0]["identity"].clone();
            }
            6 => bad["delay"]["episodes"] = json!([]),
            7 => {
                bad["delay"]["episodes"][0]["scopes"][0]["detectors"]
                    .as_array_mut()
                    .unwrap()
                    .pop();
            }
            8 => bad["delay"]["event_lead_lag"] = "1".into(),
            _ => {
                bad["delay"]["episodes"][0]["scopes"][0]
                    .as_object_mut()
                    .unwrap()
                    .remove("stage");
            }
        }
        bad["content_hash"] = "".into();
        bad["content_hash"] = dx::domain::policy::content_hash(&bad).unwrap().into();
        rejected(commit(&pool, &lease, &bad).await.unwrap_err());
        assert_eq!(facts(&pool, reg.job_id()).await, before, "{variant}");
    }
    commit(&pool, &lease, &body).await.unwrap();
}

#[sqlx::test(migrations = "./migrations")]
async fn comparison_summary_storage_requires_complete_physical_prefix_and_clocks(pool: PgPool) {
    let (_, reg, lease, body) = ready(&pool).await;
    let before = facts(&pool, reg.job_id()).await;
    for statement in [
        "DELETE FROM comparison_statistics_batch WHERE job_id=$1",
        "DELETE FROM comparison_model WHERE job_id=$1 AND baseline='B6'",
        "DELETE FROM comparison_prediction_model WHERE job_id=$1 AND baseline='B6'",
        "DELETE FROM comparison_prediction_batch WHERE job_id=$1",
        "DELETE FROM m1_committed_unit WHERE job_id=$1 AND ordinal=0",
        "UPDATE comparison_prediction_batch SET committed_at=clock_timestamp()+interval '1 day' WHERE job_id=$1",
    ] {
        let mut tx = pool.begin().await.unwrap();
        sqlx::query("SET LOCAL session_replication_role=replica")
            .execute(&mut *tx)
            .await
            .unwrap();
        sqlx::query(statement)
            .bind(reg.job_id())
            .execute(&mut *tx)
            .await
            .unwrap();
        sqlx::query("SET LOCAL session_replication_role=origin")
            .execute(&mut *tx)
            .await
            .unwrap();
        rejected(insert(&mut tx, &lease, &body).await.unwrap_err());
        tx.rollback().await.unwrap();
        assert_eq!(facts(&pool, reg.job_id()).await, before);
    }
    commit(&pool, &lease, &body).await.unwrap();
}

#[sqlx::test(migrations = "./migrations")]
async fn comparison_summary_storage_rejects_wrong_expired_and_cancelled_owner(pool: PgPool) {
    let (store, reg, lease, body) = ready(&pool).await;
    let before = facts(&pool, reg.job_id()).await;
    let wrong = M1Lease {
        job: lease.job.clone(),
        owner_token: Uuid::new_v4(),
    };
    rejected(commit(&pool, &wrong, &body).await.unwrap_err());
    assert_eq!(facts(&pool, reg.job_id()).await, before);
    sqlx::query("UPDATE m1_job SET lease_until=clock_timestamp()-interval '1 second' WHERE id=$1")
        .bind(reg.job_id())
        .execute(&pool)
        .await
        .unwrap();
    let expired = facts(&pool, reg.job_id()).await;
    rejected(commit(&pool, &lease, &body).await.unwrap_err());
    assert_eq!(facts(&pool, reg.job_id()).await, expired);
    store.cancel_m1(reg.job_id()).await.unwrap();
    let cancelled = facts(&pool, reg.job_id()).await;
    rejected(commit(&pool, &lease, &body).await.unwrap_err());
    assert_eq!(facts(&pool, reg.job_id()).await, cancelled);
}

// Explicit storage-contract owner in SQLx's dedicated database; no production Summary claim yet.
async fn storage_owner(pool: &PgPool, store: &PgStore, id: Uuid) -> M1Lease {
    assert_eq!(store.m1_job(id).await.unwrap().state, "queued");
    let owner = Uuid::new_v4();
    let mut tx = pool.begin().await.unwrap();
    let generation:i64=sqlx::query_scalar("UPDATE m1_job SET state='running',generation=generation+1,attempt_count=attempt_count+1,owner_token=$2,lease_until=clock_timestamp()+interval '300 seconds',heartbeat_at=clock_timestamp() WHERE id=$1 AND state='queued' RETURNING generation")
        .bind(id).bind(owner).fetch_one(&mut *tx).await.unwrap();
    sqlx::query("INSERT INTO m1_attempt(job_id,generation,owner_token) VALUES($1,$2,$3)")
        .bind(id)
        .bind(generation)
        .bind(owner)
        .execute(&mut *tx)
        .await
        .unwrap();
    tx.commit().await.unwrap();
    M1Lease {
        job: store.m1_job(id).await.unwrap(),
        owner_token: owner,
    }
}
#[sqlx::test(migrations = "./migrations")]
async fn comparison_summary_storage_empty_keeps_real_models_and_no_prediction_references(
    pool: PgPool,
) {
    use dx::application::comparison_training::prepare_comparison_training;
    let (store, view) = super::comparison_model_persistence::empty_source(&pool).await;
    let request = super::comparison_samples::request(&view);
    let id = store.create_comparison_job(&request).await.unwrap().id;
    let reg = store.comparison_registration(id).await.unwrap();
    let train = prepare_comparison_training(&store, &reg, &|| Ok(()))
        .await
        .unwrap();
    super::comparison_model_restoration::publish(&store, &reg, &train, true).await;
    let summary = prepare_comparison_summary(&store, &reg, 0, &|| Ok(()))
        .await
        .unwrap();
    let lease = storage_owner(&pool, &store, id).await;
    commit(&pool, &lease, &value(&summary)).await.unwrap();
    let job = store.m1_job(id).await.unwrap();
    assert_eq!(job.checkpoint, 8);
    assert_eq!(job.state, "succeeded");
    let counts:(i64,i64)=sqlx::query_as("SELECT (SELECT count(*) FROM comparison_result_model WHERE job_id=$1),(SELECT count(*) FROM comparison_result_prediction WHERE job_id=$1)")
        .bind(id).fetch_one(&pool).await.unwrap();
    assert_eq!(counts, (7, 0));
    assert_eq!(summary.detection().declared_sample_count(), 0);
    assert!(summary.delay().episodes().is_empty());
}

#[sqlx::test(migrations = "./migrations")]
async fn comparison_summary_storage_rejects_wrong_physical_references(pool: PgPool) {
    let (_, reg, lease, body) = ready(&pool).await;
    let before = facts(&pool, reg.job_id()).await;
    for statement in [
        "INSERT INTO comparison_result_model(job_id,baseline,model_ordinal,model_hash) SELECT job_id,'B6',ordinal,content_hash FROM comparison_model WHERE job_id=$1 AND baseline='B0'",
        "INSERT INTO comparison_result_model(job_id,baseline,model_ordinal,model_hash) SELECT job_id,baseline,ordinal,repeat('f',64) FROM comparison_model WHERE job_id=$1 AND baseline='B0'",
        "INSERT INTO comparison_result_prediction(job_id,input_page,prediction_ordinal,prediction_hash) SELECT job_id,input_page+1,ordinal,content_hash FROM comparison_prediction_batch WHERE job_id=$1",
        "INSERT INTO comparison_result_prediction(job_id,input_page,prediction_ordinal,prediction_hash) SELECT job_id,input_page,ordinal,repeat('f',64) FROM comparison_prediction_batch WHERE job_id=$1",
    ] {
        let mut tx = pool.begin().await.unwrap();
        insert(&mut tx, &lease, &body).await.unwrap();
        rejected(
            sqlx::query(statement)
                .bind(reg.job_id())
                .execute(&mut *tx)
                .await
                .unwrap_err(),
        );
        tx.rollback().await.unwrap();
        assert_eq!(facts(&pool, reg.job_id()).await, before);
    }
    commit(&pool, &lease, &body).await.unwrap();
}

#[sqlx::test(migrations = false)]
async fn comparison_summary_storage_upgrade_preserves_complete_prediction_prefix(pool: PgPool) {
    let dir = std::env::temp_dir().join(format!("dx-summary-schema35-{}", Uuid::new_v4()));
    std::fs::create_dir(&dir).unwrap();
    for entry in std::fs::read_dir("migrations").unwrap() {
        let entry = entry.unwrap();
        let name = entry.file_name();
        if name.to_str().unwrap()[..4].parse::<usize>().unwrap() <= 35 {
            std::fs::copy(entry.path(), dir.join(name)).unwrap();
        }
    }
    sqlx::migrate::Migrator::new(dir.as_path())
        .await
        .unwrap()
        .run(&pool)
        .await
        .unwrap();
    std::fs::remove_dir_all(dir).unwrap();
    let (store, reg, lease, body) = ready(&pool).await;
    let before = super::comparison_prediction_persistence::facts(&pool, reg.job_id()).await;
    let old = super::research_registration::old_products(&pool).await;
    let migrations: Vec<String> = sqlx::query_scalar(
        "SELECT to_jsonb(m)::text FROM _sqlx_migrations m WHERE version<=35 ORDER BY version",
    )
    .fetch_all(&pool)
    .await
    .unwrap();
    assert!(store.ready().await.is_err());
    for _ in 0..2 {
        dx::infrastructure::database::MIGRATOR
            .run(&pool)
            .await
            .unwrap();
    }
    store.ready().await.unwrap();
    assert_eq!(
        super::comparison_prediction_persistence::facts(&pool, reg.job_id()).await,
        before
    );
    assert_eq!(super::research_registration::old_products(&pool).await, old);
    assert_eq!(
        sqlx::query_scalar::<_, String>(
            "SELECT to_jsonb(m)::text FROM _sqlx_migrations m WHERE version<=35 ORDER BY version"
        )
        .fetch_all(&pool)
        .await
        .unwrap(),
        migrations
    );
    assert_eq!(
        value(
            &prepare_comparison_summary(&store, &reg, 0, &|| Ok(()))
                .await
                .unwrap()
        ),
        body
    );
    commit(&pool, &lease, &body).await.unwrap();
}
