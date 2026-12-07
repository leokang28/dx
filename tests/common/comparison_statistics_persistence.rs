//! Actual frozen-source preparation; all failure injection stays in sqlx-owned PostgreSQL.
use super::*;
use dx::application::{
    comparison_runs::{ComparisonRegistration, ComparisonRepository},
    comparison_statistics_persistence::ComparisonStatisticsRepository,
    comparison_statistics_preparation::{
        PreparedComparisonStatistics, prepare_comparison_statistics,
    },
    comparison_training::{ComparisonTraining, prepare_comparison_training},
};
use dx::domain::m1_job::M1Lease;
use serde_json::Value;

type Prepared = (
    PgStore,
    ComparisonRegistration,
    ComparisonTraining,
    PreparedComparisonStatistics,
);
pub(super) async fn ready(pool: &PgPool) -> Prepared {
    let (store, request) = super::comparison_registration::ready(pool).await;
    let job = store.create_comparison_job(&request).await.unwrap();
    let reg = store.comparison_registration(job.id).await.unwrap();
    let training = prepare_comparison_training(&store, &reg, &|| Ok(()))
        .await
        .unwrap();
    let statistics = prepare_comparison_statistics(&store, &reg, &training, 0, &|| Ok(()))
        .await
        .unwrap();
    (store, reg, training, statistics)
}
async fn counts(pool: &PgPool, id: Uuid) -> (i64, i64, i64, i32) {
    sqlx::query_as("SELECT (SELECT count(*) FROM comparison_training WHERE job_id=$1),(SELECT count(*) FROM comparison_statistics_batch WHERE job_id=$1),(SELECT count(*) FROM m1_committed_unit WHERE job_id=$1),(SELECT checkpoint FROM m1_job WHERE id=$1)")
        .bind(id).fetch_one(pool).await.unwrap()
}
pub(super) async fn contents(pool: &PgPool, id: Uuid) -> Vec<String> {
    sqlx::query_scalar("SELECT v FROM (SELECT 'training|'||to_jsonb(t)::text AS v FROM comparison_training t WHERE job_id=$1 UNION ALL SELECT 'batch|'||to_jsonb(b)::text AS v FROM comparison_statistics_batch b WHERE job_id=$1 UNION ALL SELECT 'receipt|'||to_jsonb(u)::text AS v FROM m1_committed_unit u WHERE job_id=$1) x ORDER BY v")
        .bind(id).fetch_all(pool).await.unwrap()
}
#[sqlx::test(migrations = "./migrations")]
async fn comparison_statistics_persistence_atomic_complete_body_concurrent_retry_and_cancel(
    pool: PgPool,
) {
    let (store, reg, training, statistics) = ready(&pool).await;
    let before = super::research_registration::old_products(&pool).await;
    let input = super::comparison_registration::restored(&store, &reg).await;
    let lease = store
        .claim_comparison_statistics(reg.job_id())
        .await
        .unwrap()
        .unwrap();
    let (a, b) = tokio::join!(
        store.commit_comparison_statistics(&lease, &reg, &training, &statistics),
        store.commit_comparison_statistics(&lease, &reg, &training, &statistics)
    );
    assert_eq!(a.unwrap().checkpoint, 1);
    assert_eq!(b.unwrap().checkpoint, 1);
    assert_eq!(counts(&pool, reg.job_id()).await, (1, 1, 1, 1));
    let saved = contents(&pool, reg.job_id()).await;
    assert_eq!(
        store
            .commit_comparison_statistics(&lease, &reg, &training, &statistics)
            .await
            .unwrap()
            .checkpoint,
        1
    );
    assert_eq!(contents(&pool, reg.job_id()).await, saved);
    for (query, expected) in [
        (
            "SELECT content FROM comparison_training WHERE job_id=$1",
            serde_json::to_value(&training).unwrap(),
        ),
        (
            "SELECT content FROM comparison_statistics_batch WHERE job_id=$1 AND ordinal=0",
            serde_json::to_value(&statistics).unwrap(),
        ),
    ] {
        let actual: Value = sqlx::query_scalar(query)
            .bind(reg.job_id())
            .fetch_one(&pool)
            .await
            .unwrap();
        assert_eq!(actual, expected);
    }
    for query in [
        "UPDATE comparison_training SET content_hash=repeat('f',64) WHERE job_id=$1",
        "DELETE FROM comparison_training WHERE job_id=$1",
        "UPDATE comparison_statistics_batch SET content_hash=repeat('f',64) WHERE job_id=$1",
        "DELETE FROM comparison_statistics_batch WHERE job_id=$1",
    ] {
        let e = sqlx::query(query)
            .bind(reg.job_id())
            .execute(&pool)
            .await
            .unwrap_err();
        assert_eq!(
            e.as_database_error().unwrap().code().as_deref(),
            Some("55000")
        );
    }
    assert_eq!(
        input,
        super::comparison_registration::restored(&store, &reg).await
    );
    assert_eq!(
        super::research_registration::old_products(&pool).await,
        before
    );
    store.cancel_m1(reg.job_id()).await.unwrap();
    assert_eq!(
        store
            .commit_comparison_statistics(&lease, &reg, &training, &statistics)
            .await
            .unwrap_err()
            .code(),
        "ownership_lost"
    );
    assert_eq!(contents(&pool, reg.job_id()).await, saved);
}
#[sqlx::test(migrations = "./migrations")]
async fn comparison_statistics_persistence_rollback_receipt_and_reject_unbacked_progress(
    pool: PgPool,
) {
    let (store, reg, training, statistics) = ready(&pool).await;
    let lease = store
        .claim_comparison_statistics(reg.job_id())
        .await
        .unwrap()
        .unwrap();
    sqlx::raw_sql("CREATE FUNCTION reject_statistics_receipt() RETURNS trigger LANGUAGE plpgsql AS $$ BEGIN IF EXISTS(SELECT 1 FROM m1_job WHERE id=NEW.job_id AND kind='research_comparison') THEN RAISE EXCEPTION 'synthetic receipt failure' USING ERRCODE='23514'; END IF; RETURN NEW; END; $$; CREATE TRIGGER reject_statistics_receipt BEFORE INSERT ON m1_committed_unit FOR EACH ROW EXECUTE FUNCTION reject_statistics_receipt();")
        .execute(&pool).await.unwrap();
    assert!(
        store
            .commit_comparison_statistics(&lease, &reg, &training, &statistics)
            .await
            .is_err()
    );
    assert_eq!(counts(&pool, reg.job_id()).await, (0, 0, 0, 0));
    sqlx::query("DROP TRIGGER reject_statistics_receipt ON m1_committed_unit")
        .execute(&pool)
        .await
        .unwrap();
    for statement in [
        "UPDATE m1_job SET checkpoint=1 WHERE id=$1",
        "UPDATE m1_job SET checkpoint=total_units,state='succeeded',owner_token=NULL,lease_until=NULL WHERE id=$1",
    ] {
        assert!(
            sqlx::query(statement)
                .bind(reg.job_id())
                .execute(&pool)
                .await
                .is_err()
        );
        assert_eq!(counts(&pool, reg.job_id()).await, (0, 0, 0, 0));
    }
    assert!(
        sqlx::query("INSERT INTO m1_committed_unit(job_id,ordinal,generation) VALUES($1,0,$2)")
            .bind(reg.job_id())
            .bind(lease.job.generation)
            .execute(&pool)
            .await
            .is_err()
    );
    assert_eq!(counts(&pool, reg.job_id()).await, (0, 0, 0, 0));
    let mut mixed = pool.begin().await.unwrap();
    insert_training(
        &mut mixed,
        &lease,
        &serde_json::to_value(&training).unwrap(),
    )
    .await
    .unwrap();
    insert_batch(
        &mut mixed,
        &lease,
        &serde_json::to_value(&statistics).unwrap(),
    )
    .await
    .unwrap();
    sqlx::query("UPDATE m1_job SET checkpoint=1 WHERE id=$1")
        .bind(reg.job_id())
        .execute(&mut *mixed)
        .await
        .unwrap();
    sqlx::query("INSERT INTO m1_committed_unit(job_id,ordinal,generation,report_id) SELECT $1,0,$2,id FROM candidate_report LIMIT 1")
        .bind(reg.job_id()).bind(lease.job.generation).execute(&mut *mixed).await.unwrap();
    assert!(mixed.commit().await.is_err());
    assert_eq!(counts(&pool, reg.job_id()).await, (0, 0, 0, 0));
    store
        .commit_comparison_statistics(&lease, &reg, &training, &statistics)
        .await
        .unwrap();
    let saved = contents(&pool, reg.job_id()).await;
    // Even a complete statistics prefix cannot skip the seven unimplemented models.
    let mut tx = pool.begin().await.unwrap();
    sqlx::query("UPDATE m1_job SET checkpoint=checkpoint+1 WHERE id=$1")
        .bind(reg.job_id())
        .execute(&mut *tx)
        .await
        .unwrap();
    sqlx::query("INSERT INTO m1_committed_unit(job_id,ordinal,generation) VALUES($1,1,$2)")
        .bind(reg.job_id())
        .bind(lease.job.generation)
        .execute(&mut *tx)
        .await
        .unwrap();
    assert!(tx.commit().await.is_err());
    assert_eq!(counts(&pool, reg.job_id()).await, (1, 1, 1, 1));
    assert_eq!(contents(&pool, reg.job_id()).await, saved);
    store.end_m1(&lease, None).await.unwrap();
    assert!(
        store
            .claim_comparison_statistics(reg.job_id())
            .await
            .unwrap()
            .is_none()
    );
    assert_eq!(
        store.m1_job(reg.job_id()).await.unwrap().generation,
        lease.job.generation
    );
}
#[sqlx::test(migrations = "./migrations")]
async fn comparison_statistics_persistence_takeover_fences_old_owner_and_deadline(pool: PgPool) {
    let (store, reg, training, statistics) = ready(&pool).await;
    let old = store
        .claim_comparison_statistics(reg.job_id())
        .await
        .unwrap()
        .unwrap();
    sqlx::query("UPDATE m1_job SET lease_until=clock_timestamp()-interval '1 second' WHERE id=$1")
        .bind(reg.job_id())
        .execute(&pool)
        .await
        .unwrap();
    let current = store
        .claim_comparison_statistics(reg.job_id())
        .await
        .unwrap()
        .unwrap();
    assert!(current.job.generation > old.job.generation);
    assert_eq!(
        store
            .commit_comparison_statistics(&old, &reg, &training, &statistics)
            .await
            .unwrap_err()
            .code(),
        "ownership_lost"
    );
    assert_eq!(counts(&pool, reg.job_id()).await, (0, 0, 0, 0));
    store
        .commit_comparison_statistics(&current, &reg, &training, &statistics)
        .await
        .unwrap();
    assert_eq!(
        store
            .commit_comparison_statistics(&old, &reg, &training, &statistics)
            .await
            .unwrap_err()
            .code(),
        "ownership_lost"
    );
    let generation: i64 =
        sqlx::query_scalar("SELECT generation FROM comparison_training WHERE job_id=$1")
            .bind(reg.job_id())
            .fetch_one(&pool)
            .await
            .unwrap();
    assert_eq!(generation, current.job.generation);
    let saved = contents(&pool, reg.job_id()).await;
    // The production deadline is immutable. Fault injection in this disposable
    // database advances its effective clock without waiting the full budget.
    assert!(
        sqlx::query("UPDATE m1_job SET deadline_at=clock_timestamp() WHERE id=$1")
            .bind(reg.job_id())
            .execute(&pool)
            .await
            .is_err()
    );
    let mut clock = pool.begin().await.unwrap();
    sqlx::query("ALTER TABLE m1_job DISABLE TRIGGER m1_job_guard")
        .execute(&mut *clock)
        .await
        .unwrap();
    sqlx::query("UPDATE m1_job SET deadline_at=clock_timestamp() WHERE id=$1")
        .bind(reg.job_id())
        .execute(&mut *clock)
        .await
        .unwrap();
    sqlx::query("ALTER TABLE m1_job ENABLE TRIGGER m1_job_guard")
        .execute(&mut *clock)
        .await
        .unwrap();
    clock.commit().await.unwrap();
    assert_eq!(
        store
            .commit_comparison_statistics(&current, &reg, &training, &statistics)
            .await
            .unwrap_err()
            .code(),
        "ownership_lost"
    );
    assert_eq!(contents(&pool, reg.job_id()).await, saved);
}

pub(super) async fn insert_training(
    tx: &mut sqlx::Transaction<'_, sqlx::Postgres>,
    lease: &M1Lease,
    body: &Value,
) -> Result<sqlx::postgres::PgQueryResult, sqlx::Error> {
    let text = serde_json::to_string(body).unwrap();
    sqlx::query("INSERT INTO comparison_training(job_id,generation,owner_token,header_hash,content_hash,canonical_bytes,content) VALUES($1,$2,$3,$4,$5,$6,$7::text::jsonb)")
        .bind(lease.job.id).bind(lease.job.generation).bind(lease.owner_token).bind(body["header_hash"].as_str().unwrap())
        .bind(body["content_hash"].as_str().unwrap()).bind(text.len() as i32).bind(text).execute(&mut **tx).await
}
pub(super) async fn insert_batch(
    tx: &mut sqlx::Transaction<'_, sqlx::Postgres>,
    lease: &M1Lease,
    body: &Value,
) -> Result<sqlx::postgres::PgQueryResult, sqlx::Error> {
    let text = serde_json::to_string(body).unwrap();
    sqlx::query("INSERT INTO comparison_statistics_batch(job_id,ordinal,generation,owner_token,sample_count,header_hash,training_hash,content_hash,canonical_bytes,content) VALUES($1,$2,$3,$4,$5,$6,$7,$8,$9,$10::text::jsonb)")
        .bind(lease.job.id).bind(body["unit"]["ordinal"].as_i64().unwrap() as i32).bind(lease.job.generation).bind(lease.owner_token)
        .bind(body["samples"].as_i64().unwrap() as i32).bind(body["header_hash"].as_str().unwrap()).bind(body["training_hash"].as_str().unwrap())
        .bind(body["content_hash"].as_str().unwrap()).bind(text.len() as i32).bind(text).execute(&mut **tx).await
}
fn root(body: &mut Value) {
    body["content_hash"] = "".into();
    body["content_hash"] = dx::domain::policy::content_hash(body).unwrap().into();
}
#[sqlx::test(migrations = "./migrations")]
async fn comparison_statistics_persistence_rejects_rehashed_missing_models_pages_and_training(
    pool: PgPool,
) {
    let (store, reg, training, statistics) = ready(&pool).await;
    let lease = store
        .claim_comparison_statistics(reg.job_id())
        .await
        .unwrap()
        .unwrap();
    let train = serde_json::to_value(&training).unwrap();
    let complete = serde_json::to_value(&statistics).unwrap();
    for variant in 0..6 {
        let mut tx = pool.begin().await.unwrap();
        insert_training(&mut tx, &lease, &train).await.unwrap();
        let mut bad = complete.clone();
        match variant {
            0 => {
                bad["models"].as_object_mut().unwrap().remove("B6");
            }
            1 => bad["input_page_hashes"][0] = "f".repeat(64).into(),
            2 => bad["training_hash"] = "f".repeat(64).into(),
            3 => bad["unit"]["content_hash"] = "f".repeat(64).into(),
            4 => bad["models"]["B1"]["statistics"]["sample_ids"][0] = "f".repeat(64).into(),
            _ => {
                bad["models"]["B1"]["statistics"]
                    .as_object_mut()
                    .unwrap()
                    .remove("tuning");
            }
        }
        root(&mut bad);
        assert!(
            insert_batch(&mut tx, &lease, &bad).await.is_err(),
            "variant {variant}"
        );
        tx.rollback().await.unwrap();
        assert_eq!(counts(&pool, reg.job_id()).await, (0, 0, 0, 0));
    }
    let mut tx = pool.begin().await.unwrap();
    let mut bad = train.clone();
    bad["input_page_hashes"] = serde_json::json!([]);
    root(&mut bad);
    assert!(insert_training(&mut tx, &lease, &bad).await.is_err());
    tx.rollback().await.unwrap();
    let mut tx = pool.begin().await.unwrap();
    insert_training(&mut tx, &lease, &train).await.unwrap();
    // A standalone training record has no first-unit receipt and must not commit.
    assert!(tx.commit().await.is_err());
    assert_eq!(counts(&pool, reg.job_id()).await, (0, 0, 0, 0));
    store
        .commit_comparison_statistics(&lease, &reg, &training, &statistics)
        .await
        .unwrap();
    sqlx::query("ALTER TABLE comparison_statistics_batch DISABLE TRIGGER USER")
        .execute(&pool)
        .await
        .unwrap();
    sqlx::query("UPDATE comparison_statistics_batch SET content=jsonb_set(content,'{models,B1,statistics,training,sum_y}','\"999\"'::jsonb) WHERE job_id=$1")
        .bind(reg.job_id()).execute(&pool).await.unwrap();
    let corrupted = contents(&pool, reg.job_id()).await;
    assert_eq!(
        store
            .commit_comparison_statistics(&lease, &reg, &training, &statistics)
            .await
            .unwrap_err()
            .code(),
        "context_conflict"
    );
    assert_eq!(contents(&pool, reg.job_id()).await, corrupted);
}
#[sqlx::test(migrations = "./migrations")]
async fn comparison_statistics_persistence_preserves_synthetic_failed_model_state_and_denominator(
    pool: PgPool,
) {
    let (store, reg, training, statistics) = ready(&pool).await;
    let lease = store
        .claim_comparison_statistics(reg.job_id())
        .await
        .unwrap()
        .unwrap();
    // Storage shape contract only: no claim that these synthetic failed scales
    // came from this actual source. Public preparation cannot be deserialized.
    let error = serde_json::json!({"code":"numerical_failure","field":"synthetic","reason":"synthetic checked scaling overflow"});
    let mut train = serde_json::to_value(&training).unwrap();
    train["scales"]["B6"] = serde_json::json!({"status":"numerical_failure","error":error});
    root(&mut train);
    let mut body = serde_json::to_value(&statistics).unwrap();
    body["training_hash"] = train["content_hash"].clone();
    body["models"]["B6"] =
        serde_json::json!({"status":"numerical_failure","stage":"scaling","error":error});
    root(&mut body);
    let mut tx = pool.begin().await.unwrap();
    insert_training(&mut tx, &lease, &train).await.unwrap();
    insert_batch(&mut tx, &lease, &body).await.unwrap();
    sqlx::query("UPDATE m1_job SET checkpoint=1 WHERE id=$1")
        .bind(reg.job_id())
        .execute(&mut *tx)
        .await
        .unwrap();
    sqlx::query("INSERT INTO m1_committed_unit(job_id,ordinal,generation) VALUES($1,0,$2)")
        .bind(reg.job_id())
        .bind(lease.job.generation)
        .execute(&mut *tx)
        .await
        .unwrap();
    tx.commit().await.unwrap();
    let saved: Value =
        sqlx::query_scalar("SELECT content FROM comparison_statistics_batch WHERE job_id=$1")
            .bind(reg.job_id())
            .fetch_one(&pool)
            .await
            .unwrap();
    assert_eq!(saved, body);
    assert_eq!(saved["models"].as_object().unwrap().len(), 6);
    assert_eq!(
        saved["samples"].as_u64().unwrap() as usize,
        statistics.samples()
    );
    assert_eq!(counts(&pool, reg.job_id()).await, (1, 1, 1, 1));
}
#[sqlx::test(migrations = false)]
async fn comparison_statistics_persistence_upgrade_preserves_old_registration_and_input(
    pool: PgPool,
) {
    let dir = std::env::temp_dir().join(format!("dx-comparison-schema31-{}", Uuid::new_v4()));
    std::fs::create_dir(&dir).unwrap();
    for e in std::fs::read_dir("migrations").unwrap() {
        let e = e.unwrap();
        let n = e.file_name();
        if n.to_str().unwrap()[..4].parse::<usize>().unwrap() <= 31 {
            std::fs::copy(e.path(), dir.join(n)).unwrap();
        }
    }
    sqlx::migrate::Migrator::new(dir.as_path())
        .await
        .unwrap()
        .run(&pool)
        .await
        .unwrap();
    std::fs::remove_dir_all(dir).unwrap();
    let (store, reg, training, statistics) = ready(&pool).await;
    let input = super::comparison_registration::restored(&store, &reg).await;
    let before = super::research_registration::old_products(&pool).await;
    let stored = serde_json::to_vec(&reg).unwrap();
    assert!(store.ready().await.is_err());
    dx::infrastructure::database::MIGRATOR
        .run(&pool)
        .await
        .unwrap();
    dx::infrastructure::database::MIGRATOR
        .run(&pool)
        .await
        .unwrap();
    store.ready().await.unwrap();
    assert_eq!(
        stored,
        serde_json::to_vec(&store.comparison_registration(reg.job_id()).await.unwrap()).unwrap()
    );
    assert_eq!(
        input,
        super::comparison_registration::restored(&store, &reg).await
    );
    assert_eq!(
        super::research_registration::old_products(&pool).await,
        before
    );
    let lease = store
        .claim_comparison_statistics(reg.job_id())
        .await
        .unwrap()
        .unwrap();
    store
        .commit_comparison_statistics(&lease, &reg, &training, &statistics)
        .await
        .unwrap();
    assert_eq!(counts(&pool, reg.job_id()).await, (1, 1, 1, 1));
}
