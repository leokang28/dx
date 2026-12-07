//! Actual final publication, fenced ownership and lost-response recovery in SQLx-owned databases.
use super::*;
use dx::{
    application::{
        comparison_prediction_persistence::ComparisonPredictionRepository,
        comparison_runs::{ComparisonRegistration, ComparisonRepository},
        comparison_summary_persistence::ComparisonSummaryRepository,
        comparison_summary_preparation::{PreparedComparisonSummary, prepare_comparison_summary},
    },
    domain::m1_job::M1Lease,
};
use serde_json::Value;

fn value(v: &impl serde::Serialize) -> Value {
    serde_json::to_value(v).unwrap()
}
async fn ready(pool: &PgPool) -> (PgStore, ComparisonRegistration, PreparedComparisonSummary) {
    // Keep the nested publication fixture off the caller's executor frame.
    // GDB reproduced a default-stack overflow while creating its comparison.
    let pool = pool.clone();
    tokio::spawn(async move {
        let (store, reg, models, page) =
            super::comparison_prediction_persistence::ready(&pool).await;
        assert!(
            store
                .claim_comparison_summary(reg.job_id())
                .await
                .unwrap()
                .is_none()
        );
        let lease = store
            .claim_comparison_prediction(reg.job_id())
            .await
            .unwrap()
            .unwrap();
        store
            .commit_comparison_prediction(&lease, &reg, &models, &page, 0)
            .await
            .unwrap();
        store.end_m1(&lease, None).await.unwrap();
        let summary = prepare_comparison_summary(&store, &reg, 0, &|| Ok(()))
            .await
            .unwrap();
        (store, reg, summary)
    })
    .await
    .unwrap()
}
async fn claim(store: &PgStore, reg: &ComparisonRegistration) -> M1Lease {
    assert!(
        store
            .claim_comparison_prediction(reg.job_id())
            .await
            .unwrap()
            .is_none()
    );
    store
        .claim_comparison_summary(reg.job_id())
        .await
        .unwrap()
        .unwrap()
}
async fn facts(pool: &PgPool, id: Uuid) -> Vec<String> {
    let mut rows = super::comparison_prediction_persistence::facts(pool, id).await;
    rows.extend(sqlx::query_scalar::<_,String>("SELECT 'result|'||to_jsonb(r)::text FROM comparison_result r WHERE job_id=$1 UNION ALL SELECT 'result_model|'||to_jsonb(r)::text FROM comparison_result_model r WHERE job_id=$1 UNION ALL SELECT 'result_prediction|'||to_jsonb(r)::text FROM comparison_result_prediction r WHERE job_id=$1 ORDER BY 1").bind(id).fetch_all(pool).await.unwrap());
    rows
}

#[sqlx::test(migrations = "./migrations")]
async fn comparison_summary_persistence_complete_concurrent_and_lost_response_retry(pool: PgPool) {
    let (store, reg, summary) = ready(&pool).await;
    let old = super::research_registration::old_products(&pool).await;
    let wire = serde_json::to_string(&summary).unwrap();
    assert!(!value(&summary).as_object().unwrap().contains_key("models"));
    assert!(
        summary
            .retained_bytes(reg.request().rules.maximum_frozen_bytes)
            .unwrap()
            > wire.len()
    );
    assert!(summary.retained_bytes(wire.len()).is_err());
    let lease = claim(&store, &reg).await;
    let (a, b) = tokio::join!(
        store.commit_comparison_summary(&lease, &reg, &summary, 0),
        store.commit_comparison_summary(&lease, &reg, &summary, 0)
    );
    let job = a.unwrap();
    assert_eq!(value(&job), value(&b.unwrap()));
    assert_eq!(job.state, "succeeded");
    assert_eq!(job.checkpoint, job.total_units);
    let saved: Value = sqlx::query_scalar("SELECT content FROM comparison_result WHERE job_id=$1")
        .bind(job.id)
        .fetch_one(&pool)
        .await
        .unwrap();
    assert_eq!(saved, value(&summary));
    let counts:(i64,i64,i64,i64)=sqlx::query_as("SELECT (SELECT count(*) FROM comparison_result_model WHERE job_id=$1),(SELECT count(*) FROM comparison_result_prediction WHERE job_id=$1),(SELECT count(*) FROM m1_committed_unit WHERE job_id=$1),(SELECT count(*) FROM m1_attempt WHERE job_id=$1 AND outcome='succeeded' AND ended_at IS NOT NULL)").bind(job.id).fetch_one(&pool).await.unwrap();
    assert_eq!(counts, (7, 1, job.total_units as i64, 1));
    let before = facts(&pool, job.id).await;
    assert_eq!(
        value(
            &store
                .commit_comparison_summary(&lease, &reg, &summary, 0)
                .await
                .unwrap()
        ),
        value(&job)
    );
    assert!(
        store
            .claim_comparison_summary(job.id)
            .await
            .unwrap()
            .is_none()
    );
    assert_eq!(facts(&pool, job.id).await, before);
    assert_eq!(super::research_registration::old_products(&pool).await, old);
}

#[sqlx::test(migrations = "./migrations")]
async fn comparison_summary_persistence_each_failed_effect_rolls_back_everything(pool: PgPool) {
    let (store, reg, summary) = ready(&pool).await;
    let lease = claim(&store, &reg).await;
    let before = facts(&pool, reg.job_id()).await;
    sqlx::raw_sql("CREATE FUNCTION reject_final_effect() RETURNS trigger LANGUAGE plpgsql AS $$ BEGIN RAISE EXCEPTION 'synthetic final effect failure' USING ERRCODE='23514'; END; $$").execute(&pool).await.unwrap();
    for (table, event) in [
        ("comparison_result", "INSERT"),
        ("comparison_result_model", "INSERT"),
        ("comparison_result_prediction", "INSERT"),
        ("m1_committed_unit", "INSERT"),
        ("m1_attempt", "UPDATE"),
    ] {
        sqlx::query(sqlx::AssertSqlSafe(format!("CREATE TRIGGER reject_final_effect BEFORE {event} ON {table} FOR EACH ROW EXECUTE FUNCTION reject_final_effect()"))).execute(&pool).await.unwrap();
        assert!(
            store
                .commit_comparison_summary(&lease, &reg, &summary, 0)
                .await
                .is_err(),
            "{table}"
        );
        assert_eq!(facts(&pool, reg.job_id()).await, before, "{table}");
        sqlx::query(sqlx::AssertSqlSafe(format!(
            "DROP TRIGGER reject_final_effect ON {table}"
        )))
        .execute(&pool)
        .await
        .unwrap();
    }
    assert_eq!(
        store
            .commit_comparison_summary(&lease, &reg, &summary, 0)
            .await
            .unwrap()
            .state,
        "succeeded"
    );
}

#[sqlx::test(migrations = "./migrations")]
async fn comparison_summary_persistence_takeover_fences_old_owner_before_and_after_success(
    pool: PgPool,
) {
    let (store, reg, summary) = ready(&pool).await;
    let old = claim(&store, &reg).await;
    sqlx::query("UPDATE m1_job SET lease_until=clock_timestamp()-interval '1 second' WHERE id=$1")
        .bind(reg.job_id())
        .execute(&pool)
        .await
        .unwrap();
    assert_eq!(
        store
            .commit_comparison_summary(&old, &reg, &summary, 0)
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
                .commit_comparison_summary(&lease, &reg, &summary, 0)
                .await
                .unwrap();
        }
        let before = facts(&pool, reg.job_id()).await;
        assert_eq!(
            store
                .commit_comparison_summary(&old, &reg, &summary, 0)
                .await
                .unwrap_err()
                .code(),
            "ownership_lost"
        );
        assert_eq!(facts(&pool, reg.job_id()).await, before);
    }
    let actual: i64 =
        sqlx::query_scalar("SELECT generation FROM comparison_result WHERE job_id=$1")
            .bind(reg.job_id())
            .fetch_one(&pool)
            .await
            .unwrap();
    assert_eq!(actual, lease.job.generation);
}

#[sqlx::test(migrations = "./migrations")]
async fn comparison_summary_persistence_cancelled_or_released_attempt_cannot_publish(pool: PgPool) {
    let (store, reg, summary) = ready(&pool).await;
    let ended = claim(&store, &reg).await;
    store.end_m1(&ended, None).await.unwrap();
    let before = facts(&pool, reg.job_id()).await;
    assert_eq!(
        store
            .commit_comparison_summary(&ended, &reg, &summary, 0)
            .await
            .unwrap_err()
            .code(),
        "ownership_lost"
    );
    assert_eq!(facts(&pool, reg.job_id()).await, before);
    let lease = claim(&store, &reg).await;
    store.cancel_m1(reg.job_id()).await.unwrap();
    let before = facts(&pool, reg.job_id()).await;
    assert_eq!(
        store
            .commit_comparison_summary(&lease, &reg, &summary, 0)
            .await
            .unwrap_err()
            .code(),
        "ownership_lost"
    );
    assert!(
        store
            .claim_comparison_summary(reg.job_id())
            .await
            .unwrap()
            .is_none()
    );
    assert_eq!(facts(&pool, reg.job_id()).await, before);
}

#[sqlx::test(migrations = "./migrations")]
async fn comparison_summary_persistence_claim_race_budget_and_foreign_context(pool: PgPool) {
    let (store, reg, summary) = ready(&pool).await;
    let (a, b) = tokio::join!(
        store.claim_comparison_summary(reg.job_id()),
        store.claim_comparison_summary(reg.job_id())
    );
    let (a, b) = (a.unwrap(), b.unwrap());
    assert_eq!(usize::from(a.is_some()) + usize::from(b.is_some()), 1);
    let lease = a.or(b).unwrap();
    let before = facts(&pool, reg.job_id()).await;
    for reserve in [usize::MAX, reg.request().rules.maximum_frozen_bytes - 1] {
        assert_eq!(
            store
                .commit_comparison_summary(&lease, &reg, &summary, reserve)
                .await
                .unwrap_err()
                .code(),
            "capacity_exceeded"
        );
    }
    let mut request = reg.request().clone();
    request.intent_key = "synthetic-foreign-summary".into();
    let foreign = store.create_comparison_job(&request).await.unwrap();
    let foreign = store.comparison_registration(foreign.id).await.unwrap();
    assert_eq!(
        store
            .commit_comparison_summary(&lease, &foreign, &summary, 0)
            .await
            .unwrap_err()
            .code(),
        "context_conflict"
    );
    let mut wrong = lease.clone();
    wrong.job.checkpoint += 1;
    assert_eq!(
        store
            .commit_comparison_summary(&wrong, &reg, &summary, 0)
            .await
            .unwrap_err()
            .code(),
        "context_conflict"
    );
    assert_eq!(facts(&pool, reg.job_id()).await, before);
}

#[sqlx::test(migrations = "./migrations")]
async fn comparison_summary_persistence_empty_keeps_seven_models_and_zero_predictions(
    pool: PgPool,
) {
    use dx::application::comparison_training::prepare_comparison_training;
    let (store, view) = super::comparison_model_persistence::empty_source(&pool).await;
    let request = super::comparison_samples::request(&view);
    let id = store.create_comparison_job(&request).await.unwrap().id;
    let reg = store.comparison_registration(id).await.unwrap();
    assert!(store.claim_comparison_summary(id).await.unwrap().is_none());
    let train = prepare_comparison_training(&store, &reg, &|| Ok(()))
        .await
        .unwrap();
    super::comparison_model_restoration::publish(&store, &reg, &train, true).await;
    let summary = prepare_comparison_summary(&store, &reg, 0, &|| Ok(()))
        .await
        .unwrap();
    let lease = claim(&store, &reg).await;
    let job = store
        .commit_comparison_summary(&lease, &reg, &summary, 0)
        .await
        .unwrap();
    assert_eq!(job.checkpoint, 8);
    assert_eq!(job.state, "succeeded");
    let counts:(i64,i64)=sqlx::query_as("SELECT (SELECT count(*) FROM comparison_result_model WHERE job_id=$1),(SELECT count(*) FROM comparison_result_prediction WHERE job_id=$1)").bind(id).fetch_one(&pool).await.unwrap();
    assert_eq!(counts, (7, 0));
    assert_eq!(summary.detection().declared_sample_count(), 0);
    assert!(summary.delay().episodes().is_empty());
    let before = facts(&pool, id).await;
    store
        .commit_comparison_summary(&lease, &reg, &summary, 0)
        .await
        .unwrap();
    assert_eq!(facts(&pool, id).await, before);
}

// Fixed test identifiers, dedicated SQLx database, and exact original-row restoration.
async fn fault(
    pool: &PgPool,
    store: &PgStore,
    reg: &ComparisonRegistration,
    summary: &PreparedComparisonSummary,
    lease: &M1Lease,
    mutation: (&str, &str, Option<&str>),
) {
    let (table, condition, change) = mutation;
    let original: Value = sqlx::query_scalar(sqlx::AssertSqlSafe(format!(
        "SELECT to_jsonb(t) FROM {table} t WHERE {condition}"
    )))
    .bind(reg.job_id())
    .fetch_one(pool)
    .await
    .unwrap();
    let before = facts(pool, reg.job_id()).await;
    let mut tx = pool.begin().await.unwrap();
    sqlx::query("SET LOCAL session_replication_role=replica")
        .execute(&mut *tx)
        .await
        .unwrap();
    let sql = match change {
        Some(set) => format!("UPDATE {table} SET {set} WHERE {condition}"),
        None => format!("DELETE FROM {table} WHERE {condition}"),
    };
    assert_eq!(
        sqlx::query(sqlx::AssertSqlSafe(sql))
            .bind(reg.job_id())
            .execute(&mut *tx)
            .await
            .unwrap()
            .rows_affected(),
        1
    );
    tx.commit().await.unwrap();
    let damaged = facts(pool, reg.job_id()).await;
    assert!(
        store
            .commit_comparison_summary(lease, reg, summary, 0)
            .await
            .is_err(),
        "{table}/{change:?}"
    );
    assert_eq!(
        facts(pool, reg.job_id()).await,
        damaged,
        "{table}/{change:?}"
    );
    let mut tx = pool.begin().await.unwrap();
    sqlx::query("SET LOCAL session_replication_role=replica")
        .execute(&mut *tx)
        .await
        .unwrap();
    sqlx::query(sqlx::AssertSqlSafe(format!(
        "DELETE FROM {table} WHERE {condition}"
    )))
    .bind(reg.job_id())
    .execute(&mut *tx)
    .await
    .unwrap();
    let columns:String=sqlx::query_scalar("SELECT string_agg(quote_ident(attname),',' ORDER BY attnum) FROM pg_attribute WHERE attrelid=$1::text::regclass AND attnum>0 AND NOT attisdropped AND attgenerated=''").bind(table).fetch_one(&mut *tx).await.unwrap();
    sqlx::query(sqlx::AssertSqlSafe(format!("INSERT INTO {table}({columns}) SELECT {columns} FROM jsonb_populate_record(NULL::{table},$1)"))).bind(original).execute(&mut *tx).await.unwrap();
    tx.commit().await.unwrap();
    assert_eq!(facts(pool, reg.job_id()).await, before);
}

#[sqlx::test(migrations = "./migrations")]
async fn comparison_summary_persistence_rechecks_full_sources_on_first_commit_and_retry(
    pool: PgPool,
) {
    let (store, reg, summary) = ready(&pool).await;
    let lease = claim(&store, &reg).await;
    for published in [false, true] {
        if published {
            store
                .commit_comparison_summary(&lease, &reg, &summary, 0)
                .await
                .unwrap();
        }
        for (table, condition, change) in [
            (
                "comparison_input",
                "job_id=$1 AND ordinal=0",
                "content=content||'{\"synthetic_changed_body\":true}'::jsonb",
            ),
            (
                "comparison_training",
                "job_id=$1",
                "content=content||'{\"synthetic_changed_body\":true}'::jsonb",
            ),
            (
                "comparison_model",
                "job_id=$1 AND baseline='B1'",
                "content=content||'{\"synthetic_changed_body\":true}'::jsonb",
            ),
            (
                "comparison_prediction_batch",
                "job_id=$1",
                "content=content||'{\"synthetic_changed_body\":true}'::jsonb",
            ),
            (
                "comparison_intent",
                "job_id=$1",
                "header=header||'{\"synthetic_changed_body\":true}'::jsonb",
            ),
            (
                "comparison_intent",
                "job_id=$1",
                "payload=payload||'{\"synthetic_changed_body\":true}'::jsonb",
            ),
            (
                "comparison_prediction_batch",
                "job_id=$1",
                "canonical_bytes=canonical_bytes+1",
            ),
        ] {
            fault(
                &pool,
                &store,
                &reg,
                &summary,
                &lease,
                (table, condition, Some(change)),
            )
            .await;
        }
    }
    store
        .commit_comparison_summary(&lease, &reg, &summary, 0)
        .await
        .unwrap();
}

#[sqlx::test(migrations = "./migrations")]
async fn comparison_summary_persistence_retry_requires_original_result_links_and_clocks(
    pool: PgPool,
) {
    let (store, reg, summary) = ready(&pool).await;
    let lease = claim(&store, &reg).await;
    store
        .commit_comparison_summary(&lease, &reg, &summary, 0)
        .await
        .unwrap();
    for (table, condition, change) in [
        (
            "comparison_result",
            "job_id=$1",
            Some("content=content||'{\"synthetic_changed_body\":true}'::jsonb"),
        ),
        (
            "comparison_result",
            "job_id=$1",
            Some("canonical_bytes=canonical_bytes+1"),
        ),
        (
            "comparison_result_model",
            "job_id=$1 AND baseline='B6'",
            None,
        ),
        (
            "comparison_result_prediction",
            "job_id=$1 AND input_page=0",
            None,
        ),
        (
            "m1_committed_unit",
            "job_id=$1 AND ordinal=(SELECT total_units-1 FROM m1_job WHERE id=$1)",
            None,
        ),
        (
            "m1_attempt",
            "job_id=$1 AND generation=(SELECT generation FROM m1_job WHERE id=$1)",
            Some("ended_at=clock_timestamp()+interval '1 hour'"),
        ),
        (
            "comparison_prediction_batch",
            "job_id=$1",
            Some("committed_at=clock_timestamp()+interval '1 hour'"),
        ),
    ] {
        fault(
            &pool,
            &store,
            &reg,
            &summary,
            &lease,
            (table, condition, change),
        )
        .await;
    }
    store
        .commit_comparison_summary(&lease, &reg, &summary, 0)
        .await
        .unwrap();
}

#[sqlx::test(migrations = "./migrations")]
async fn comparison_summary_persistence_final_fence_rechecks_lease_after_result_insert(
    pool: PgPool,
) {
    let (store, reg, summary) = ready(&pool).await;
    let lease = claim(&store, &reg).await;
    let before = facts(&pool, reg.job_id()).await;
    sqlx::raw_sql("CREATE FUNCTION expire_final_owner() RETURNS trigger LANGUAGE plpgsql AS $$ BEGIN UPDATE m1_job SET lease_until=clock_timestamp()-interval '1 second' WHERE id=NEW.job_id; RETURN NEW; END; $$; CREATE TRIGGER expire_final_owner AFTER INSERT ON comparison_result_prediction FOR EACH ROW EXECUTE FUNCTION expire_final_owner();").execute(&pool).await.unwrap();
    assert_eq!(
        store
            .commit_comparison_summary(&lease, &reg, &summary, 0)
            .await
            .unwrap_err()
            .code(),
        "ownership_lost"
    );
    assert_eq!(facts(&pool, reg.job_id()).await, before);
    sqlx::query("DROP TRIGGER expire_final_owner ON comparison_result_prediction")
        .execute(&pool)
        .await
        .unwrap();
    store
        .commit_comparison_summary(&lease, &reg, &summary, 0)
        .await
        .unwrap();
}

#[sqlx::test(migrations = "./migrations")]
async fn comparison_summary_persistence_statistics_body_cannot_hide_behind_unchanged_root(
    pool: PgPool,
) {
    let (store, reg, summary) = ready(&pool).await;
    let lease = claim(&store, &reg).await;
    for published in [false, true] {
        if published {
            store
                .commit_comparison_summary(&lease, &reg, &summary, 0)
                .await
                .unwrap();
        }
        fault(
            &pool,
            &store,
            &reg,
            &summary,
            &lease,
            (
                "comparison_statistics_batch",
                "job_id=$1 AND ordinal=0",
                Some("content=content||'{\"synthetic_changed_body\":true}'::jsonb"),
            ),
        )
        .await;
    }
}

#[sqlx::test(migrations = "./migrations")]
async fn comparison_summary_persistence_original_attempt_budget_and_build_are_enforced(
    pool: PgPool,
) {
    let (store, reg, summary) = ready(&pool).await;
    let lease = claim(&store, &reg).await;
    fault(
        &pool,
        &store,
        &reg,
        &summary,
        &lease,
        ("m1_job", "id=$1", Some("build_fingerprint=repeat('e',64)")),
    )
    .await;
    fault(
        &pool,
        &store,
        &reg,
        &summary,
        &lease,
        (
            "m1_job",
            "id=$1",
            Some("deadline_at=clock_timestamp()-interval '1 second'"),
        ),
    )
    .await;
    store.end_m1(&lease, None).await.unwrap();
    let last = claim(&store, &reg).await;
    assert_eq!(
        i64::from(last.job.attempt_count),
        i64::from(reg.request().retry.max_attempts)
    );
    store.end_m1(&last, None).await.unwrap();
    assert!(
        store
            .claim_comparison_summary(reg.job_id())
            .await
            .unwrap()
            .is_none()
    );
    let exhausted = store.m1_job(reg.job_id()).await.unwrap();
    assert_eq!(exhausted.state, "failed");
    assert_eq!(exhausted.last_error.as_deref(), Some("attempts_exhausted"));
    assert_eq!(exhausted.checkpoint, summary.unit().ordinal);
    let count: i64 = sqlx::query_scalar("SELECT count(*) FROM comparison_result WHERE job_id=$1")
        .bind(reg.job_id())
        .fetch_one(&pool)
        .await
        .unwrap();
    assert_eq!(count, 0);
}

#[sqlx::test(migrations = "./migrations")]
async fn comparison_summary_persistence_owner_lock_wait_is_bounded_without_effects(pool: PgPool) {
    use dx::application::error::AppError;
    let (store, reg, summary) = ready(&pool).await;
    let lease = claim(&store, &reg).await;
    let before = facts(&pool, reg.job_id()).await;
    let mut blocker = pool.begin().await.unwrap();
    sqlx::query("SELECT id FROM m1_job WHERE id=$1 FOR UPDATE")
        .bind(reg.job_id())
        .execute(&mut *blocker)
        .await
        .unwrap();
    let error = tokio::time::timeout(
        std::time::Duration::from_secs(10),
        store.commit_comparison_summary(&lease, &reg, &summary, 0),
    )
    .await
    .expect("original three-second SQL lock budget must bound this call")
    .unwrap_err();
    assert!(
        matches!(error,AppError::Storage{ref code,..} if code=="55P03"),
        "{error:?}"
    );
    blocker.rollback().await.unwrap();
    assert_eq!(facts(&pool, reg.job_id()).await, before);
    store
        .commit_comparison_summary(&lease, &reg, &summary, 0)
        .await
        .unwrap();
}
