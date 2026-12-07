//! Prediction publication uses only actual frozen inputs and SQLx-owned databases.
use super::*;
use dx::{
    application::{
        comparison_model_restoration::{RestoredComparisonModels, restore_comparison_models},
        comparison_prediction_persistence::ComparisonPredictionRepository,
        comparison_prediction_preparation::{
            PreparedComparisonPrediction, prepare_comparison_prediction,
        },
        comparison_runs::{ComparisonRegistration, ComparisonRepository},
        comparison_statistics_persistence::ComparisonStatisticsRepository,
        comparison_statistics_preparation::prepare_comparison_statistics,
        comparison_training::prepare_comparison_training,
        comparison_work_plan::ComparisonWorkKind,
    },
    domain::m1_job::M1Lease,
};
use serde_json::Value;
fn value(v: &impl serde::Serialize) -> Value {
    serde_json::to_value(v).unwrap()
}
pub(super) async fn ready(
    pool: &PgPool,
) -> (
    PgStore,
    ComparisonRegistration,
    RestoredComparisonModels,
    PreparedComparisonPrediction,
) {
    ready_with_attempts(pool, 6).await
}
async fn ready_with_attempts(
    pool: &PgPool,
    attempts: u32,
) -> (
    PgStore,
    ComparisonRegistration,
    RestoredComparisonModels,
    PreparedComparisonPrediction,
) {
    ready_with_thresholds(pool, attempts, "0.5", None).await
}
async fn ready_with_thresholds(
    pool: &PgPool,
    attempts: u32,
    score: &str,
    event: Option<&str>,
) -> (
    PgStore,
    ComparisonRegistration,
    RestoredComparisonModels,
    PreparedComparisonPrediction,
) {
    let (store, mut request) = super::comparison_registration::ready(pool).await;
    request.score_threshold.threshold = score.into();
    request.outcome_event =
        event.map(
            |threshold| dx::domain::comparison_rules::ComparisonThreshold {
                comparison: dx::domain::research_request::ResearchComparison::Ge,
                threshold: threshold.into(),
            },
        );
    // This fixture deliberately releases at three stage boundaries and exercises
    // takeover. Declare the budget at registration; keep the product default intact.
    request.retry.max_attempts = attempts;
    request.retry.lease_seconds = 300;
    let id = store.create_comparison_job(&request).await.unwrap().id;
    let reg = store.comparison_registration(id).await.unwrap();
    let train = prepare_comparison_training(&store, &reg, &|| Ok(()))
        .await
        .unwrap();
    let batch = prepare_comparison_statistics(&store, &reg, &train, 0, &|| Ok(()))
        .await
        .unwrap();
    let lease = store
        .claim_comparison_statistics(id)
        .await
        .unwrap()
        .unwrap();
    store
        .commit_comparison_statistics(&lease, &reg, &train, &batch)
        .await
        .unwrap();
    store.end_m1(&lease, None).await.unwrap();
    assert!(
        store
            .claim_comparison_prediction(reg.job_id())
            .await
            .unwrap()
            .is_none()
    );
    super::comparison_model_restoration::publish(&store, &reg, &train, true).await;
    let models = restore_comparison_models(&store, &reg, 0, &|| Ok(()))
        .await
        .unwrap();
    let ordinal = reg
        .header()
        .plan()
        .units()
        .iter()
        .find(|u| matches!(u.work, ComparisonWorkKind::Prediction { .. }))
        .unwrap()
        .ordinal;
    let page = prepare_comparison_prediction(&store, &reg, &models, ordinal, 0, &|| Ok(()))
        .await
        .unwrap();
    (store, reg, models, page)
}

#[sqlx::test(migrations = "./migrations")]
async fn comparison_prediction_threshold_upgrade_keeps_raw_request_and_exact_decision(
    pool: PgPool,
) {
    let (store, reg, models, page) =
        ready_with_thresholds(&pool, 6, "0.5000", Some("-0.0000")).await;
    let lease = claim(&store, &reg).await;
    let body = value(&page);
    assert_eq!(body["policy"]["score_threshold"]["threshold"], "0.5");
    assert_eq!(body["policy"]["outcome_event"]["threshold"], "0");
    assert_eq!(reg.request().score_threshold.threshold, "0.5000");
    assert_eq!(
        reg.request().outcome_event.as_ref().unwrap().threshold,
        "-0.0000"
    );
    let old = super::research_registration::old_products(&pool).await;
    let input = serde_json::to_vec(&reg).unwrap();
    let before = facts(&pool, reg.job_id()).await;
    // Reproduce the previously deployed guard inside a transaction. Its failure
    // rolls back the function replacement as well as the attempted publication.
    let mut tx = pool.begin().await.unwrap();
    sqlx::raw_sql(include_str!(
        "../../migrations/0035_comparison_prediction_scan.sql"
    ))
    .execute(&mut *tx)
    .await
    .unwrap();
    let error = insert_raw(&mut tx, &lease, &body).await.unwrap_err();
    assert_eq!(
        error.as_database_error().unwrap().code().as_deref(),
        Some("23514")
    );
    tx.rollback().await.unwrap();
    assert_eq!(facts(&pool, reg.job_id()).await, before);
    // The upgrade accepts canonical equivalent values only, preserving operator,
    // optional-event, shape, numeric-string and exact-boundary distinctions.
    for variant in 0..10 {
        let mut changed = body.clone();
        match variant {
            0 => {
                changed["policy"]["score_threshold"]["threshold"] =
                    serde_json::json!("0.5000000000000000000000000001")
            }
            1 => changed["policy"]["score_threshold"]["comparison"] = serde_json::json!("gt"),
            2 => changed["policy"]["score_threshold"]["extra"] = serde_json::json!(true),
            3 => changed["policy"]["score_threshold"]["threshold"] = serde_json::json!(0.5),
            4 => changed["policy"]["score_threshold"] = Value::Null,
            5 => changed["policy"]["outcome_event"] = Value::Null,
            6 => {
                changed["policy"]["outcome_event"]["threshold"] =
                    serde_json::json!("0.0000000000000000000000000001")
            }
            7 => changed["policy"]["outcome_event"]["comparison"] = serde_json::json!("gt"),
            8 => changed["policy"]["outcome_event"]["extra"] = serde_json::json!(true),
            _ => changed["policy"]["score_threshold"]["threshold"] = serde_json::json!("0.5000"),
        }
        let mut tx = pool.begin().await.unwrap();
        let error = insert_raw(&mut tx, &lease, &changed).await.unwrap_err();
        assert_eq!(
            error.as_database_error().unwrap().code().as_deref(),
            Some("23514"),
            "variant {variant}"
        );
        tx.rollback().await.unwrap();
        assert_eq!(facts(&pool, reg.job_id()).await, before);
    }
    store
        .commit_comparison_prediction(&lease, &reg, &models, &page, 0)
        .await
        .unwrap();
    let published = facts(&pool, reg.job_id()).await;
    assert!(
        before
            .iter()
            .filter(|row| !row.starts_with("job|") && !row.starts_with("attempt|"))
            .all(|row| published.contains(row))
    );
    assert_eq!(
        store.m1_job(reg.job_id()).await.unwrap().checkpoint,
        page.unit().ordinal + 1
    );
    store
        .commit_comparison_prediction(&lease, &reg, &models, &page, 0)
        .await
        .unwrap();
    assert_eq!(facts(&pool, reg.job_id()).await, published);
    assert_eq!(
        serde_json::to_vec(&store.comparison_registration(reg.job_id()).await.unwrap()).unwrap(),
        input
    );
    assert_eq!(super::research_registration::old_products(&pool).await, old);
}

#[sqlx::test(migrations = "./migrations")]
async fn comparison_prediction_persistence_attempt_budget_is_not_reset_between_stages(
    pool: PgPool,
) {
    let (store, reg, _, page) = ready_with_attempts(&pool, 3).await;
    let job = store.m1_job(reg.job_id()).await.unwrap();
    assert_eq!(job.attempt_count, 3);
    assert_eq!(job.checkpoint, page.unit().ordinal);
    assert!(
        store
            .claim_comparison_prediction(reg.job_id())
            .await
            .unwrap()
            .is_none()
    );
    let exhausted = store.m1_job(reg.job_id()).await.unwrap();
    assert_eq!(exhausted.state, "failed");
    assert_eq!(exhausted.last_error.as_deref(), Some("attempts_exhausted"));
    assert_eq!(exhausted.checkpoint, job.checkpoint);
    let count: i64 =
        sqlx::query_scalar("SELECT count(*) FROM comparison_prediction_batch WHERE job_id=$1")
            .bind(reg.job_id())
            .fetch_one(&pool)
            .await
            .unwrap();
    assert_eq!(count, 0);
}
pub(super) async fn facts(pool: &PgPool, id: Uuid) -> Vec<String> {
    let mut rows = super::comparison_model_restoration::facts(pool, id).await;
    rows.extend(sqlx::query_scalar::<_,String>("SELECT 'page|'||to_jsonb(p)::text FROM comparison_prediction_batch p WHERE job_id=$1 UNION ALL SELECT 'model|'||to_jsonb(m)::text FROM comparison_prediction_model m WHERE job_id=$1 ORDER BY 1").bind(id).fetch_all(pool).await.unwrap());
    rows
}
async fn claim(store: &PgStore, reg: &ComparisonRegistration) -> M1Lease {
    store
        .claim_comparison_prediction(reg.job_id())
        .await
        .unwrap()
        .unwrap()
}

#[sqlx::test(migrations = "./migrations")]
async fn comparison_prediction_persistence_atomic_full_body_concurrent_retry_and_cancel(
    pool: PgPool,
) {
    let (store, reg, models, page) = ready(&pool).await;
    let old = super::research_registration::old_products(&pool).await;
    let lease = claim(&store, &reg).await;
    let (a, b) = tokio::join!(
        store.commit_comparison_prediction(&lease, &reg, &models, &page, 0),
        store.commit_comparison_prediction(&lease, &reg, &models, &page, 0)
    );
    let a = a.unwrap();
    assert_eq!(value(&a), value(&b.unwrap()));
    assert_eq!(a.checkpoint, page.unit().ordinal + 1);
    let saved: Value = sqlx::query_scalar(
        "SELECT content FROM comparison_prediction_batch WHERE job_id=$1 AND ordinal=$2",
    )
    .bind(reg.job_id())
    .bind(page.unit().ordinal as i32)
    .fetch_one(&pool)
    .await
    .unwrap();
    assert_eq!(saved, value(&page));
    let counts:(i64,i64)=sqlx::query_as("SELECT (SELECT count(*) FROM comparison_prediction_batch WHERE job_id=$1),(SELECT count(*) FROM comparison_prediction_model WHERE job_id=$1)").bind(reg.job_id()).fetch_one(&pool).await.unwrap();
    assert_eq!(counts, (1, 7));
    let before = facts(&pool, reg.job_id()).await;
    assert_eq!(
        value(
            &store
                .commit_comparison_prediction(&lease, &reg, &models, &page, 0)
                .await
                .unwrap()
        ),
        value(&a)
    );
    assert_eq!(facts(&pool, reg.job_id()).await, before);
    for table in ["comparison_prediction_batch", "comparison_prediction_model"] {
        for action in [
            format!("DELETE FROM {table} WHERE job_id=$1"),
            format!("UPDATE {table} SET job_id=job_id WHERE job_id=$1"),
        ] {
            let e = sqlx::query(sqlx::AssertSqlSafe(action))
                .bind(reg.job_id())
                .execute(&pool)
                .await
                .unwrap_err();
            assert_eq!(
                e.as_database_error().unwrap().code().as_deref(),
                Some("55000")
            );
        }
    }
    store.cancel_m1(reg.job_id()).await.unwrap();
    let before = facts(&pool, reg.job_id()).await;
    assert_eq!(
        store
            .commit_comparison_prediction(&lease, &reg, &models, &page, 0)
            .await
            .unwrap_err()
            .code(),
        "ownership_lost"
    );
    assert_eq!(facts(&pool, reg.job_id()).await, before);
    assert_eq!(super::research_registration::old_products(&pool).await, old);
}

#[sqlx::test(migrations = "./migrations")]
async fn comparison_prediction_persistence_receipt_or_model_link_failure_rolls_back(pool: PgPool) {
    let (store, reg, models, page) = ready(&pool).await;
    let lease = claim(&store, &reg).await;
    let before = facts(&pool, reg.job_id()).await;
    for table in ["comparison_prediction_model", "m1_committed_unit"] {
        sqlx::raw_sql("CREATE OR REPLACE FUNCTION reject_prediction_effect() RETURNS trigger LANGUAGE plpgsql AS $$ BEGIN RAISE EXCEPTION 'synthetic prediction effect failure' USING ERRCODE='23514'; END; $$;").execute(&pool).await.unwrap();
        sqlx::query(sqlx::AssertSqlSafe(format!("CREATE TRIGGER reject_prediction_effect BEFORE INSERT ON {table} FOR EACH ROW EXECUTE FUNCTION reject_prediction_effect()"))).execute(&pool).await.unwrap();
        assert!(
            store
                .commit_comparison_prediction(&lease, &reg, &models, &page, 0)
                .await
                .is_err()
        );
        assert_eq!(facts(&pool, reg.job_id()).await, before);
        sqlx::query(sqlx::AssertSqlSafe(format!(
            "DROP TRIGGER reject_prediction_effect ON {table}"
        )))
        .execute(&pool)
        .await
        .unwrap();
    }
    assert_eq!(
        store
            .commit_comparison_prediction(&lease, &reg, &models, &page, 0)
            .await
            .unwrap()
            .checkpoint,
        page.unit().ordinal + 1
    );
}
#[sqlx::test(migrations = "./migrations")]
async fn comparison_prediction_persistence_takeover_rejects_stale_expired_and_ended_owner(
    pool: PgPool,
) {
    let (store, reg, models, page) = ready(&pool).await;
    let old = claim(&store, &reg).await;
    sqlx::query("UPDATE m1_job SET lease_until=clock_timestamp()-interval '1 second' WHERE id=$1")
        .bind(reg.job_id())
        .execute(&pool)
        .await
        .unwrap();
    assert_eq!(
        store
            .commit_comparison_prediction(&old, &reg, &models, &page, 0)
            .await
            .unwrap_err()
            .code(),
        "ownership_lost"
    );
    let lease = claim(&store, &reg).await;
    assert!(lease.job.generation > old.job.generation);
    for published in [false, true] {
        if published {
            store
                .commit_comparison_prediction(&lease, &reg, &models, &page, 0)
                .await
                .unwrap();
        }
        let before = facts(&pool, reg.job_id()).await;
        assert_eq!(
            store
                .commit_comparison_prediction(&old, &reg, &models, &page, 0)
                .await
                .unwrap_err()
                .code(),
            "ownership_lost"
        );
        assert_eq!(facts(&pool, reg.job_id()).await, before);
    }
    let generation: i64 =
        sqlx::query_scalar("SELECT generation FROM comparison_prediction_batch WHERE job_id=$1")
            .bind(reg.job_id())
            .fetch_one(&pool)
            .await
            .unwrap();
    assert_eq!(generation, lease.job.generation);
    store.end_m1(&lease, None).await.unwrap();
    let before = facts(&pool, reg.job_id()).await;
    assert_eq!(
        store
            .commit_comparison_prediction(&lease, &reg, &models, &page, 0)
            .await
            .unwrap_err()
            .code(),
        "ownership_lost"
    );
    assert_eq!(facts(&pool, reg.job_id()).await, before);
}
#[sqlx::test(migrations = "./migrations")]
async fn comparison_prediction_persistence_claim_race_budget_foreign_and_old_build(pool: PgPool) {
    let (store, reg, models, page) = ready(&pool).await;
    let (a, b) = tokio::join!(
        store.claim_comparison_prediction(reg.job_id()),
        store.claim_comparison_prediction(reg.job_id())
    );
    let (a, b) = (a.unwrap(), b.unwrap());
    assert_eq!(usize::from(a.is_some()) + usize::from(b.is_some()), 1);
    let lease = a.or(b).unwrap();
    let before = facts(&pool, reg.job_id()).await;
    for reserve in [
        usize::MAX,
        reg.request().rules.maximum_frozen_bytes - 1,
        reg.request().rules.maximum_frozen_bytes - 4096,
    ] {
        assert_eq!(
            store
                .commit_comparison_prediction(&lease, &reg, &models, &page, reserve)
                .await
                .unwrap_err()
                .code(),
            "capacity_exceeded"
        );
    }
    let mut request = reg.request().clone();
    request.intent_key = "synthetic-foreign-prediction-write".into();
    let id = store.create_comparison_job(&request).await.unwrap().id;
    let foreign = store.comparison_registration(id).await.unwrap();
    assert_eq!(
        store
            .commit_comparison_prediction(&lease, &foreign, &models, &page, 0)
            .await
            .unwrap_err()
            .code(),
        "context_conflict"
    );
    let mut wrong = lease.clone();
    wrong.job.checkpoint += 1;
    assert_eq!(
        store
            .commit_comparison_prediction(&wrong, &reg, &models, &page, 0)
            .await
            .unwrap_err()
            .code(),
        "context_conflict"
    );
    assert_eq!(facts(&pool, reg.job_id()).await, before);
    store.end_m1(&lease, None).await.unwrap();
    sqlx::query("ALTER TABLE m1_job DISABLE TRIGGER m1_job_guard")
        .execute(&pool)
        .await
        .unwrap();
    sqlx::query("UPDATE m1_job SET build_fingerprint=repeat('e',64) WHERE id=$1")
        .bind(reg.job_id())
        .execute(&pool)
        .await
        .unwrap();
    sqlx::query("ALTER TABLE m1_job ENABLE TRIGGER m1_job_guard")
        .execute(&pool)
        .await
        .unwrap();
    assert!(
        store
            .claim_comparison_prediction(reg.job_id())
            .await
            .unwrap()
            .is_none()
    );
}

async fn insert_raw(
    tx: &mut sqlx::Transaction<'_, sqlx::Postgres>,
    lease: &M1Lease,
    body: &Value,
) -> Result<(), sqlx::Error> {
    let encoded = serde_json::to_string(body).unwrap();
    sqlx::query("INSERT INTO comparison_prediction_batch(job_id,ordinal,input_page,generation,owner_token,first_sample,sample_count,registered_samples,header_hash,input_page_hash,model_set_hash,content_hash,canonical_bytes,content) SELECT $1,(v#>>'{unit,ordinal}')::int,(v#>>'{unit,work,input_page}')::int,$2,$3,(v->>'first_sample')::int,jsonb_array_length(v->'samples'),(v->>'registered_samples')::int,v->>'header_hash',v->>'input_page_hash',v->>'model_set_hash',v->>'content_hash',$5,v FROM (SELECT $4::text::jsonb v) x")
  .bind(lease.job.id).bind(lease.job.generation).bind(lease.owner_token).bind(&encoded).bind(encoded.len() as i32).execute(&mut **tx).await?;
    Ok(())
}
async fn links_raw(
    tx: &mut sqlx::Transaction<'_, sqlx::Postgres>,
    lease: &M1Lease,
    body: &Value,
    exclude: &str,
) -> Result<(), sqlx::Error> {
    sqlx::query("INSERT INTO comparison_prediction_model(job_id,prediction_ordinal,baseline,model_ordinal,model_hash) SELECT $1,$2,key,(value->>'ordinal')::int,value->>'content_hash' FROM jsonb_each($3->'model_publications') WHERE key<>$4")
  .bind(lease.job.id).bind(lease.job.checkpoint as i32).bind(body).bind(exclude).execute(&mut **tx).await?;
    Ok(())
}
async fn receipt_raw(
    tx: &mut sqlx::Transaction<'_, sqlx::Postgres>,
    lease: &M1Lease,
) -> Result<(), sqlx::Error> {
    sqlx::query("INSERT INTO m1_committed_unit(job_id,ordinal,generation) VALUES($1,$2,$3)")
        .bind(lease.job.id)
        .bind(lease.job.checkpoint as i32)
        .bind(lease.job.generation)
        .execute(&mut **tx)
        .await?;
    Ok(())
}
async fn advance_raw(
    tx: &mut sqlx::Transaction<'_, sqlx::Postgres>,
    lease: &M1Lease,
) -> Result<(), sqlx::Error> {
    sqlx::query("UPDATE m1_job SET checkpoint=checkpoint+1 WHERE id=$1")
        .bind(lease.job.id)
        .execute(&mut **tx)
        .await?;
    Ok(())
}
#[sqlx::test(migrations = "./migrations")]
async fn comparison_prediction_persistence_requires_complete_references_receipt_and_checkpoint(
    pool: PgPool,
) {
    let (store, reg, models, page) = ready(&pool).await;
    let lease = claim(&store, &reg).await;
    let body = value(&page);
    let before = facts(&pool, reg.job_id()).await;
    for missing in ["page", "links", "B6", "receipt", "checkpoint"] {
        let mut tx = pool.begin().await.unwrap();
        if missing != "page" {
            insert_raw(&mut tx, &lease, &body).await.unwrap();
        }
        if !["page", "links"].contains(&missing) {
            links_raw(
                &mut tx,
                &lease,
                &body,
                if missing == "B6" { "B6" } else { "" },
            )
            .await
            .unwrap();
        }
        if missing != "receipt" {
            receipt_raw(&mut tx, &lease).await.unwrap();
        }
        if missing != "checkpoint" {
            advance_raw(&mut tx, &lease).await.unwrap();
        }
        assert!(tx.commit().await.is_err(), "missing {missing}");
        assert_eq!(facts(&pool, reg.job_id()).await, before);
    }
    store
        .commit_comparison_prediction(&lease, &reg, &models, &page, 0)
        .await
        .unwrap();
    let before = facts(&pool, reg.job_id()).await;
    assert!(
        sqlx::query("UPDATE m1_job SET checkpoint=checkpoint+1 WHERE id=$1")
            .bind(reg.job_id())
            .execute(&pool)
            .await
            .is_err()
    );
    assert!(sqlx::query("UPDATE m1_job SET checkpoint=total_units,state='succeeded',owner_token=NULL,lease_until=NULL WHERE id=$1").bind(reg.job_id()).execute(&pool).await.is_err());
    assert_eq!(facts(&pool, reg.job_id()).await, before);
}
#[sqlx::test(migrations = "./migrations")]
async fn comparison_prediction_persistence_sql_guards_full_original_rows_and_model_components(
    pool: PgPool,
) {
    let (store, reg, _models, page) = ready(&pool).await;
    let lease = claim(&store, &reg).await;
    let original = value(&page);
    let before = facts(&pool, reg.job_id()).await;
    for variant in 0..12 {
        let mut body = original.clone();
        match variant {
            0 => body["samples"]
                .as_array_mut()
                .unwrap()
                .pop()
                .map(|_| ())
                .unwrap(),
            1 => body["samples"][0]["triggers"]
                .as_array_mut()
                .unwrap()
                .pop()
                .map(|_| ())
                .unwrap(),
            2 => body["samples"][0]["original_sample_hash"] = Value::String("f".repeat(64)),
            3 => body["samples"][0]["triggers"][1]["cohort"]["in_sample"] = Value::Bool(true),
            4 => body["samples"][0]["triggers"][1]["original_isolation"]["partition_eligible"] =
                Value::Bool(
                    !body["samples"][0]["triggers"][1]["original_isolation"]["partition_eligible"]
                        .as_bool()
                        .unwrap(),
                ),
            5 => body["policy"]["score_threshold"]["threshold"] = Value::String("0.9".into()),
            6 => body["samples"][0]["triggers"][0]["components"]
                .as_array_mut()
                .unwrap()
                .pop()
                .map(|_| ())
                .unwrap(),
            7 => {
                body["samples"][0]["triggers"][1]["prediction"]["tuning_hash"] =
                    Value::String("f".repeat(64))
            }
            8 => {
                body["samples"][0]["triggers"][1]["components"][0]["state"] =
                    Value::String("triggered".into())
            }
            9 => body["model_publications"]["B6"]["generation"] = Value::from(99),
            10 => body["model_publications"]
                .as_object_mut()
                .unwrap()
                .remove("B3")
                .map(|_| ())
                .unwrap(),
            _ => body["samples"][0]["triggers"][1]["prediction"]["prediction"]["scores"]
                .as_array_mut()
                .unwrap()
                .pop()
                .map(|_| ())
                .unwrap(),
        }
        let mut tx = pool.begin().await.unwrap();
        let e = insert_raw(&mut tx, &lease, &body).await.unwrap_err();
        assert_eq!(
            e.as_database_error().unwrap().code().as_deref(),
            Some("23514"),
            "variant {variant}"
        );
        tx.rollback().await.unwrap();
        assert_eq!(facts(&pool, reg.job_id()).await, before);
    }
}

#[sqlx::test(migrations = "./migrations")]
async fn comparison_prediction_persistence_rechecks_original_bodies_and_clocks_even_on_retry(
    pool: PgPool,
) {
    let (store, reg, models, page) = ready(&pool).await;
    let lease = claim(&store, &reg).await;
    for published in [false, true] {
        if published {
            store
                .commit_comparison_prediction(&lease, &reg, &models, &page, 0)
                .await
                .unwrap();
        }
        let before = facts(&pool, reg.job_id()).await;
        for (table, trigger, clock) in [
            ("comparison_input", "comparison_input_immutable", false),
            (
                "comparison_training",
                "comparison_training_immutable",
                false,
            ),
            ("comparison_training", "comparison_training_immutable", true),
            ("comparison_model", "comparison_model_immutable", false),
            ("comparison_model", "comparison_model_immutable", true),
        ] {
            let column = if clock { "committed_at" } else { "content" };
            let change = if clock {
                "committed_at+interval '1 millisecond'"
            } else {
                "content||'{\"synthetic_changed_body\":true}'::jsonb"
            };
            // Explicit corruption is confined to this SQLx-owned database. Roots stay
            // identical, so these cases prove full bodies and physical clocks matter.
            let original: Vec<Value> = sqlx::query_scalar(sqlx::AssertSqlSafe(format!(
                "SELECT to_jsonb(t) FROM {table} t WHERE job_id=$1"
            )))
            .bind(reg.job_id())
            .fetch_all(&pool)
            .await
            .unwrap();
            sqlx::query(sqlx::AssertSqlSafe(format!(
                "ALTER TABLE {table} DISABLE TRIGGER {trigger}"
            )))
            .execute(&pool)
            .await
            .unwrap();
            sqlx::query(sqlx::AssertSqlSafe(format!(
                "UPDATE {table} SET {column}={change} WHERE job_id=$1"
            )))
            .bind(reg.job_id())
            .execute(&pool)
            .await
            .unwrap();
            let corrupt = facts(&pool, reg.job_id()).await;
            assert!(
                store
                    .commit_comparison_prediction(&lease, &reg, &models, &page, 0)
                    .await
                    .is_err(),
                "{table}/{column}/retry={published}"
            );
            assert_eq!(facts(&pool, reg.job_id()).await, corrupt);
            let identity = if table == "comparison_training" {
                "t.job_id=r.job_id"
            } else {
                "t.job_id=r.job_id AND t.ordinal=r.ordinal"
            };
            for row in original {
                sqlx::query(sqlx::AssertSqlSafe(format!("UPDATE {table} t SET {column}=r.{column} FROM jsonb_populate_record(NULL::{table},$1) r WHERE {identity}"))).bind(row).execute(&pool).await.unwrap();
            }
            sqlx::query(sqlx::AssertSqlSafe(format!(
                "ALTER TABLE {table} ENABLE TRIGGER {trigger}"
            )))
            .execute(&pool)
            .await
            .unwrap();
            assert_eq!(facts(&pool, reg.job_id()).await, before);
        }
    }
    let before = facts(&pool, reg.job_id()).await;
    sqlx::query(
        "ALTER TABLE comparison_prediction_batch DISABLE TRIGGER comparison_prediction_immutable",
    )
    .execute(&pool)
    .await
    .unwrap();
    sqlx::query("UPDATE comparison_prediction_batch SET content=content||'{\"synthetic_changed_body\":true}'::jsonb WHERE job_id=$1").bind(reg.job_id()).execute(&pool).await.unwrap();
    sqlx::query(
        "ALTER TABLE comparison_prediction_batch ENABLE TRIGGER comparison_prediction_immutable",
    )
    .execute(&pool)
    .await
    .unwrap();
    let corrupt = facts(&pool, reg.job_id()).await;
    assert_ne!(corrupt, before);
    assert_eq!(
        store
            .commit_comparison_prediction(&lease, &reg, &models, &page, 0)
            .await
            .unwrap_err()
            .code(),
        "context_conflict"
    );
    assert_eq!(facts(&pool, reg.job_id()).await, corrupt);
}

#[sqlx::test(migrations = "./migrations")]
async fn comparison_prediction_persistence_deadline_and_cancel_before_commit_preserve_prefix(
    pool: PgPool,
) {
    let (store, reg, models, page) = ready(&pool).await;
    let lease = claim(&store, &reg).await;
    // Advance the immutable deadline only in this owned fixture to avoid wall-clock sleeps.
    sqlx::query("ALTER TABLE m1_job DISABLE TRIGGER m1_job_guard")
        .execute(&pool)
        .await
        .unwrap();
    sqlx::query("UPDATE m1_job SET deadline_at=clock_timestamp()-interval '1 second' WHERE id=$1")
        .bind(reg.job_id())
        .execute(&pool)
        .await
        .unwrap();
    sqlx::query("ALTER TABLE m1_job ENABLE TRIGGER m1_job_guard")
        .execute(&pool)
        .await
        .unwrap();
    let before = facts(&pool, reg.job_id()).await;
    assert_eq!(
        store
            .commit_comparison_prediction(&lease, &reg, &models, &page, 0)
            .await
            .unwrap_err()
            .code(),
        "ownership_lost"
    );
    assert_eq!(facts(&pool, reg.job_id()).await, before);
    store.cancel_m1(reg.job_id()).await.unwrap();
    let before = facts(&pool, reg.job_id()).await;
    assert_eq!(
        store
            .commit_comparison_prediction(&lease, &reg, &models, &page, 0)
            .await
            .unwrap_err()
            .code(),
        "ownership_lost"
    );
    assert!(
        store
            .claim_comparison_prediction(reg.job_id())
            .await
            .unwrap()
            .is_none()
    );
    assert_eq!(facts(&pool, reg.job_id()).await, before);
}

#[sqlx::test(migrations = "./migrations")]
async fn comparison_prediction_persistence_zero_input_preserves_models_without_prediction_units(
    pool: PgPool,
) {
    let (store, view) = super::comparison_model_persistence::empty_source(&pool).await;
    let mut request = super::comparison_samples::request(&view);
    request.retry.lease_seconds = 300;
    let id = store.create_comparison_job(&request).await.unwrap().id;
    let reg = store.comparison_registration(id).await.unwrap();
    let train = prepare_comparison_training(&store, &reg, &|| Ok(()))
        .await
        .unwrap();
    assert_eq!(reg.header().plan().registered_samples(), 0);
    super::comparison_model_restoration::publish(&store, &reg, &train, true).await;
    let before = facts(&pool, id).await;
    assert!(
        store
            .claim_comparison_prediction(id)
            .await
            .unwrap()
            .is_none()
    );
    assert_eq!(store.m1_job(id).await.unwrap().checkpoint, 7);
    assert_eq!(store.m1_job(id).await.unwrap().total_units, 8);
    let counts: (i64,i64,i64) = sqlx::query_as("SELECT (SELECT count(*) FROM comparison_model WHERE job_id=$1),(SELECT count(*) FROM comparison_prediction_batch WHERE job_id=$1),(SELECT count(*) FROM comparison_prediction_model WHERE job_id=$1)").bind(id).fetch_one(&pool).await.unwrap();
    assert_eq!(counts, (7, 0, 0));
    assert_eq!(facts(&pool, id).await, before);
}

#[sqlx::test(migrations = "./migrations")]
async fn comparison_prediction_persistence_sql_threshold_keeps_exact_boundary_and_unknown(
    pool: PgPool,
) {
    let kind = serde_json::json!({"kind":"selected_linear"});
    for (score, threshold, cmp, hit) in [
        ("0.5", "0.5", "ge", true),
        ("0.5", "0.5", "gt", false),
        ("0.5", "0.5", "le", true),
        ("0.5", "0.5", "lt", false),
        ("0.5000000000000000000000000001", "0.5", "gt", true),
        ("-0.5000000000000000000000000001", "-0.5", "lt", true),
        ("0", "0.0000000000000000000000000001", "ge", false),
    ] {
        let component = serde_json::json!({"kind":kind,"score":score,"state":if hit {"triggered"} else {"not_triggered"},"unknown_reason":null,"error":null});
        let policy = serde_json::json!({"comparison":cmp,"threshold":threshold});
        let valid: bool = sqlx::query_scalar(
            "SELECT comparison_prediction_component_valid($1,$2,$3,NULL,'null'::jsonb,$4)",
        )
        .bind(&component)
        .bind(&kind)
        .bind(serde_json::json!(score))
        .bind(&policy)
        .fetch_one(&pool)
        .await
        .unwrap();
        assert!(valid, "{score} {cmp} {threshold}");
        let mut wrong = component.clone();
        wrong["state"] = Value::String(if hit { "not_triggered" } else { "triggered" }.into());
        let valid: bool = sqlx::query_scalar(
            "SELECT comparison_prediction_component_valid($1,$2,$3,NULL,'null'::jsonb,$4)",
        )
        .bind(&wrong)
        .bind(&kind)
        .bind(serde_json::json!(score))
        .bind(&policy)
        .fetch_one(&pool)
        .await
        .unwrap();
        assert!(!valid);
    }
    for reason in [
        "model_not_selected",
        "no_training_data",
        "preparation_numerical_failure",
    ] {
        let component = serde_json::json!({"kind":kind,"score":null,"state":"unknown","unknown_reason":reason,"error":null});
        let valid: bool = sqlx::query_scalar("SELECT comparison_prediction_component_valid($1,$2,'null'::jsonb,$3,'null'::jsonb,'{\"comparison\":\"ge\",\"threshold\":\"0.5\"}'::jsonb)").bind(&component).bind(&kind).bind(reason).fetch_one(&pool).await.unwrap();
        assert!(valid);
        let valid: bool = sqlx::query_scalar("SELECT comparison_prediction_component_valid($1,$2,'\"0\"'::jsonb,$3,'null'::jsonb,'{\"comparison\":\"ge\",\"threshold\":\"0.5\"}'::jsonb)").bind(&component).bind(&kind).bind(reason).fetch_one(&pool).await.unwrap();
        assert!(!valid);
    }
}

pub(super) async fn full_page_source(
    pool: &PgPool,
) -> (PgStore, dx::application::research_queries::ResearchView) {
    use dx::application::{history_runs::HistoryRepository, research_runs::ResearchRepository};
    let (store, sources, base) = m1::fixture(pool).await;
    sqlx::query("INSERT INTO news_article(public_id,source,source_item_id,published_at,title,content,source_url) SELECT 'prediction-pages-'||i,'synthetic','prediction-pages-'||i,'2026-10-09 02:00:00Z'::timestamptz,'000001.SZ 签订'||i||'万元订单。','000001.SZ 签订'||i||'万元订单。',NULL FROM generate_series(1,132) i").execute(pool).await.unwrap();
    let selected = next_day(pool, &store, &sources, &base, 1, false).await;
    let calendar:Value=sqlx::query_scalar("SELECT i.payload->'calendar' FROM candidate_report_intent i JOIN theme_evidence_run e ON e.report_id=i.job_id WHERE e.id=$1").bind(selected.evidence_run_id).fetch_one(pool).await.unwrap();
    let mut history:dx::domain::history_request::HistoryRunRequest=serde_json::from_value(serde_json::json!({"intent_key":"synthetic-prediction-page-history","sources":[{"evidence_run_id":selected.evidence_run_id,"as_of":selected.context.as_of}],"calendar":calendar,"previous_episode_run_id":null})).unwrap();
    history.retry.lease_seconds = 300;
    let parent = store.create_history_job(&history).await.unwrap();
    let (_sender, stop) = watch::channel(false);
    tokio::time::timeout(std::time::Duration::from_secs(360), async {
        for _ in 0..1500 {
            let state = store.m1_job(parent.id).await.unwrap();
            if state.checkpoint == 1 {
                return;
            }
            assert!(
                !["failed", "cancelled"].contains(&state.state.as_str()),
                "{:?}",
                state.last_error
            );
            run_m1_worker(
                &store,
                &FrozenEvidenceOnly,
                stop.clone(),
                true,
                Some(parent.id),
            )
            .await
            .unwrap();
        }
        panic!("synthetic prediction history exceeded invocation budget");
    })
    .await
    .expect("synthetic prediction history exceeded 360 seconds");
    let request = super::research_sources::request(&[super::research_sources::view(
        &store,
        parent.id,
        0,
        selected.context.as_of,
    )
    .await]);
    let id = store.create_research_job(&request).await.unwrap().id;
    let view = super::comparison_samples::finish(&store, id).await;
    assert!(view.counts.registered > 128);
    (store, view)
}

#[sqlx::test(migrations = "./migrations")]
async fn comparison_prediction_persistence_full_128_row_guard_large_header_and_tail(pool: PgPool) {
    use dx::infrastructure::database::MIGRATOR;
    let owned = pool.clone();
    let (store, view) = tokio::spawn(async move { full_page_source(&owned).await })
        .await
        .unwrap();
    let mut request = super::comparison_samples::request(&view);
    request.retry.max_attempts = 6;
    request.retry.lease_seconds = 300;
    let id = store.create_comparison_job(&request).await.unwrap().id;
    let reg = store.comparison_registration(id).await.unwrap();
    let train = prepare_comparison_training(&store, &reg, &|| Ok(()))
        .await
        .unwrap();
    let batch = prepare_comparison_statistics(&store, &reg, &train, 0, &|| Ok(())).await;
    let batch = batch.unwrap();
    let lease = store
        .claim_comparison_statistics(id)
        .await
        .unwrap()
        .unwrap();
    store
        .commit_comparison_statistics(&lease, &reg, &train, &batch)
        .await
        .unwrap();
    store.end_m1(&lease, None).await.unwrap();
    super::comparison_model_restoration::publish(&store, &reg, &train, true).await;
    let models = restore_comparison_models(&store, &reg, 0, &|| Ok(()))
        .await
        .unwrap();
    let mut lease = claim(&store, &reg).await;
    let first =
        prepare_comparison_prediction(&store, &reg, &models, lease.job.checkpoint, 0, &|| Ok(()))
            .await
            .unwrap();
    assert_eq!(first.samples().len(), 128);
    let body = value(&first);
    let before = facts(&pool, id).await;
    // A deliberately oversized unused storage field isolates the SQL trigger's
    // decompression cost. It grants no application input authority and is rolled back.
    for old_guard in [true, false] {
        let mut tx = pool.begin().await.unwrap();
        if old_guard {
            let sql = MIGRATOR
                .iter()
                .find(|m| m.version == 34)
                .unwrap()
                .sql
                .as_ref();
            let begin = sql
                .find("CREATE FUNCTION guard_comparison_prediction()")
                .unwrap();
            let end = sql[begin..]
                .find("CREATE TRIGGER comparison_prediction_guard")
                .unwrap()
                + begin;
            let original =
                sql[begin..end].replacen("CREATE FUNCTION", "CREATE OR REPLACE FUNCTION", 1);
            // Only the frozen, repository-owned migration body is executed here.
            sqlx::raw_sql(sqlx::AssertSqlSafe(original))
                .execute(&mut *tx)
                .await
                .unwrap();
        }
        sqlx::query("ALTER TABLE comparison_intent DISABLE TRIGGER comparison_intent_immutable")
            .execute(&mut *tx)
            .await
            .unwrap();
        sqlx::query("UPDATE comparison_intent SET header=header||jsonb_build_object('synthetic_performance_padding',(SELECT jsonb_agg(jsonb_build_object('candidate_hash',md5(n::text),'snapshot_hash',md5(n::text),'source','synthetic-frozen-metadata','generation',1)) FROM generate_series(1,200000) n)) WHERE job_id=$1").bind(id).execute(&mut *tx).await.unwrap();
        sqlx::query("ALTER TABLE comparison_intent ENABLE TRIGGER comparison_intent_immutable")
            .execute(&mut *tx)
            .await
            .unwrap();
        let (stored_bytes, logical_bytes): (i32, i32) = sqlx::query_as(
            "SELECT pg_column_size(header),octet_length(header::text) FROM comparison_intent WHERE job_id=$1",
        )
        .bind(id)
        .fetch_one(&mut *tx)
        .await
        .unwrap();
        // The confirmed bottleneck is repeated decompression, not just byte count.
        // Structured padding is below the registered 128 MiB header budget.
        assert!(logical_bytes > 16 * 1024 * 1024 && logical_bytes < 128 * 1024 * 1024);
        assert!(stored_bytes < logical_bytes / 2);
        sqlx::query("SET LOCAL statement_timeout='5s'")
            .execute(&mut *tx)
            .await
            .unwrap();
        let result = insert_raw(&mut tx, &lease, &body).await;
        if old_guard {
            assert_eq!(
                result
                    .unwrap_err()
                    .as_database_error()
                    .unwrap()
                    .code()
                    .as_deref(),
                Some("57014")
            );
        } else {
            result.unwrap();
            links_raw(&mut tx, &lease, &body, "").await.unwrap();
            receipt_raw(&mut tx, &lease).await.unwrap();
            advance_raw(&mut tx, &lease).await.unwrap();
            sqlx::query("SET CONSTRAINTS ALL IMMEDIATE")
                .execute(&mut *tx)
                .await
                .unwrap();
        }
        tx.rollback().await.unwrap();
        assert_eq!(facts(&pool, id).await, before);
    }
    lease.job = store
        .commit_comparison_prediction(&lease, &reg, &models, &first, 0)
        .await
        .unwrap();
    let tail =
        prepare_comparison_prediction(&store, &reg, &models, lease.job.checkpoint, 0, &|| Ok(()))
            .await
            .unwrap();
    assert!(tail.samples().len() < 128 && !tail.samples().is_empty());
    let job = store
        .commit_comparison_prediction(&lease, &reg, &models, &tail, 0)
        .await
        .unwrap();
    assert_eq!(job.checkpoint + 1, job.total_units);
    let rows: i64 = sqlx::query_scalar(
        "SELECT sum(sample_count)::bigint FROM comparison_prediction_batch WHERE job_id=$1",
    )
    .bind(id)
    .fetch_one(&pool)
    .await
    .unwrap();
    assert_eq!(rows as usize, view.counts.registered);
}
