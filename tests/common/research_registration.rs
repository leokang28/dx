//! Synthetic M1-M3 products; all mutations stay in sqlx-owned databases.
use super::{
    research_sources::{domain, drive_to, request, setup, view},
    *,
};
use dx::application::research_runs::ResearchRepository;
use sqlx::Row;

pub(super) async fn registered(
    pool: &PgPool,
) -> (
    PgStore,
    dx::domain::research_request::ResearchRunRequest,
    Uuid,
) {
    let (store, history, parent) = setup(pool).await;
    drive_to(&store, parent, 2).await;
    let req = request(&[view(&store, parent, 1, history.sources[1].as_of).await]);
    let job = store.create_research_job(&req).await.unwrap();
    (store, req, job.id)
}

pub(super) async fn old_products(pool: &PgPool) -> Vec<String> {
    sqlx::query_scalar("SELECT item FROM (SELECT 'manifest:'||id||':'||content_hash item FROM direct_input_manifest WHERE sealed UNION ALL SELECT 'report:'||id||':'||content_hash FROM candidate_report WHERE sealed UNION ALL SELECT 'theme:'||id||':'||content_hash FROM theme_evidence_run WHERE sealed UNION ALL SELECT 'episode:'||id||':'||content_hash FROM episode_run WHERE sealed UNION ALL SELECT 'state:'||id||':'||content_hash FROM theme_state_run WHERE sealed UNION ALL SELECT 'outcome:'||id||':'||content_hash FROM theme_outcome_run WHERE sealed UNION ALL SELECT 'history:'||parent_id||':'||day_index||':'||content_hash FROM theme_history_day) x ORDER BY item")
        .fetch_all(pool).await.unwrap()
}

#[sqlx::test(migrations = "./migrations")]
async fn research_registration_concurrent_intent_keeps_first_clock_input_and_complete_sources(
    pool: PgPool,
) {
    let (store, history, parent) = setup(&pool).await;
    drive_to(&store, parent, 1).await;
    let req = request(&[view(&store, parent, 0, history.sources[0].as_of).await]);
    let before = old_products(&pool).await;
    assert!(before.iter().any(|x| x.starts_with("outcome:")));
    let start: chrono::DateTime<chrono::Utc> = sqlx::query_scalar("SELECT clock_timestamp()")
        .fetch_one(&pool)
        .await
        .unwrap();
    let barrier = std::sync::Arc::new(tokio::sync::Barrier::new(2));
    let spawn = || {
        let (store, req, barrier) = (store.clone(), req.clone(), barrier.clone());
        tokio::spawn(async move {
            barrier.wait().await;
            store.create_research_job(&req).await
        })
    };
    let (a, b) = (spawn(), spawn());
    let a = a.await.unwrap().unwrap();
    let b = b.await.unwrap().unwrap();
    assert_eq!(a.id, b.id);
    let registration = store.research_registration(a.id).await.unwrap();
    assert!(registration.registered_at >= start);
    assert!(registration.registered_at > history.sources[0].as_of);
    assert_eq!(
        a.total_units,
        registration.prepared.preparation.batches.len() + 1
    );
    assert_eq!(a.checkpoint, 0);
    assert_eq!(a.state, "queued");
    assert_eq!(registration.prepared.source.day_sources.len(), 1);
    assert_eq!(
        sqlx::query_scalar::<_, i64>("SELECT count(*) FROM research_intent")
            .fetch_one(&pool)
            .await
            .unwrap(),
        1
    );
    assert_eq!(
        sqlx::query_scalar::<_, i64>("SELECT count(*) FROM research_source WHERE job_id=$1")
            .bind(a.id)
            .fetch_one(&pool)
            .await
            .unwrap(),
        1
    );
    assert_eq!(old_products(&pool).await, before);
    let original = serde_json::to_vec(&registration).unwrap();
    drive_to(&store, parent, 2).await;
    assert_eq!(store.create_research_job(&req).await.unwrap().id, a.id);
    assert_eq!(
        serde_json::to_vec(&store.research_registration(a.id).await.unwrap()).unwrap(),
        original
    );
    let mut conflict = req.clone();
    conflict.random_seed = "ffffffffffffffff".into();
    domain(
        store.create_research_job(&conflict).await.unwrap_err(),
        "context_conflict",
        "intent_key",
    );
    conflict = req.clone();
    conflict.retry.total_timeout_seconds -= 1;
    conflict.validate().unwrap();
    domain(
        store.create_research_job(&conflict).await.unwrap_err(),
        "context_conflict",
        "intent_key",
    );
    conflict = req.clone();
    conflict.intent_key = history.intent_key;
    domain(
        store.create_research_job(&conflict).await.unwrap_err(),
        "context_conflict",
        "intent_key",
    );
    // Freeze is sufficient to recover its exact registered body. Re-registration
    // must not rescan even if an administrator corrupts an old source afterward.
    sqlx::query("ALTER TABLE episode_snapshot DISABLE TRIGGER USER")
        .execute(&pool)
        .await
        .unwrap();
    sqlx::query("UPDATE episode_snapshot SET content_hash=repeat('f',64)")
        .execute(&pool)
        .await
        .unwrap();
    assert_eq!(store.create_research_job(&req).await.unwrap().id, a.id);
    assert_eq!(
        serde_json::to_vec(&store.research_registration(a.id).await.unwrap()).unwrap(),
        original
    );
}

#[sqlx::test(migrations = "./migrations")]
async fn research_registration_database_guards_reject_missing_inventory_and_mutation(pool: PgPool) {
    let (store, _, id) = registered(&pool).await;
    let original = serde_json::to_vec(&store.research_registration(id).await.unwrap()).unwrap();
    for sql in [
        "UPDATE research_intent SET input_hash=repeat('f',64) WHERE job_id=$1",
        "DELETE FROM research_intent WHERE job_id=$1",
        "UPDATE research_source SET day_hash=repeat('f',64) WHERE job_id=$1",
        "DELETE FROM research_source WHERE job_id=$1",
    ] {
        let e = sqlx::query(sql).bind(id).execute(&pool).await.unwrap_err();
        assert_eq!(
            e.as_database_error().unwrap().code().as_deref(),
            Some("55000")
        );
    }
    for with_intent in [false, true] {
        let mut tx = pool.begin().await.unwrap();
        let copied = Uuid::new_v4();
        sqlx::query("INSERT INTO m1_job(id,kind,intent_key,request_hash,manifest_id,retry,build_fingerprint,total_units,deadline_at) SELECT $2,kind,$2::text,request_hash,manifest_id,retry,build_fingerprint,total_units,deadline_at FROM m1_job WHERE id=$1")
            .bind(id).bind(copied).execute(&mut *tx).await.unwrap();
        if with_intent {
            sqlx::query("INSERT INTO research_intent(job_id,business_hash,payload,frozen_input,input_hash,expected_sources,expected_samples,expected_batches) SELECT $2,business_hash,jsonb_set(payload,'{intent_key}',to_jsonb($2::text)),frozen_input,input_hash,expected_sources,expected_samples,expected_batches FROM research_intent WHERE job_id=$1")
                .bind(id).bind(copied).execute(&mut *tx).await.unwrap();
            sqlx::query("INSERT INTO research_source SELECT $2,ordinal,history_parent_id,history_day,report_id,episode_run_id,as_of,source_hash,day_hash,candidate_hash FROM research_source WHERE job_id=$1 AND ordinal=0")
                .bind(id).bind(copied).execute(&mut *tx).await.unwrap();
        }
        let error = tx.commit().await.unwrap_err();
        assert_eq!(
            error.as_database_error().unwrap().code().as_deref(),
            Some("23514")
        );
        assert_eq!(
            sqlx::query_scalar::<_, i64>("SELECT count(*) FROM m1_job WHERE id=$1")
                .bind(copied)
                .fetch_one(&pool)
                .await
                .unwrap(),
            0
        );
    }
    // A matching count cannot compensate for a reference that differs from the frozen ordinal.
    let mut tx = pool.begin().await.unwrap();
    sqlx::query("ALTER TABLE research_source DISABLE TRIGGER research_source_immutable")
        .execute(&mut *tx)
        .await
        .unwrap();
    let row = sqlx::query("DELETE FROM research_source WHERE job_id=$1 AND ordinal=1 RETURNING *")
        .bind(id)
        .fetch_one(&mut *tx)
        .await
        .unwrap();
    let error=sqlx::query("INSERT INTO research_source(job_id,ordinal,history_parent_id,history_day,report_id,episode_run_id,as_of,source_hash,day_hash,candidate_hash) VALUES($1,1,$2,$3,$4,$5,$6,repeat('f',64),$7,$8)")
        .bind(id).bind(row.get::<Uuid,_>("history_parent_id")).bind(row.get::<i32,_>("history_day"))
        .bind(row.get::<Uuid,_>("report_id")).bind(row.get::<Uuid,_>("episode_run_id"))
        .bind(row.get::<chrono::DateTime<chrono::Utc>,_>("as_of")).bind(row.get::<String,_>("day_hash"))
        .bind(row.get::<String,_>("candidate_hash")).execute(&mut *tx).await.unwrap_err();
    assert_eq!(
        error.as_database_error().unwrap().code().as_deref(),
        Some("23514")
    );
    tx.rollback().await.unwrap();
    assert_eq!(
        serde_json::to_vec(&store.research_registration(id).await.unwrap()).unwrap(),
        original
    );
}

#[sqlx::test(migrations = "./migrations")]
async fn research_registration_read_rejects_corrupt_frozen_body_and_physical_references(
    pool: PgPool,
) {
    let (store, _, id) = registered(&pool).await;
    let body: serde_json::Value =
        sqlx::query_scalar("SELECT frozen_input FROM research_intent WHERE job_id=$1")
            .bind(id)
            .fetch_one(&pool)
            .await
            .unwrap();
    sqlx::query("ALTER TABLE research_intent DISABLE TRIGGER USER")
        .execute(&pool)
        .await
        .unwrap();
    sqlx::query("UPDATE research_intent SET frozen_input=jsonb_set(frozen_input,'{preparation,counts,stages,train,partition_eligible}','100') WHERE job_id=$1").bind(id).execute(&pool).await.unwrap();
    assert!(store.research_registration(id).await.is_err());
    sqlx::query("UPDATE research_intent SET frozen_input=$2 WHERE job_id=$1")
        .bind(id)
        .bind(body)
        .execute(&pool)
        .await
        .unwrap();
    sqlx::query("ALTER TABLE research_source DISABLE TRIGGER USER")
        .execute(&pool)
        .await
        .unwrap();
    sqlx::query("DELETE FROM research_source WHERE job_id=$1 AND ordinal=1")
        .bind(id)
        .execute(&pool)
        .await
        .unwrap();
    domain(
        store.research_registration(id).await.unwrap_err(),
        "context_conflict",
        "research_registration_sources",
    );
}

#[sqlx::test(migrations = false)]
async fn research_registration_additive_upgrade_preserves_existing_products_and_retries(
    pool: PgPool,
) {
    let dir = std::env::temp_dir().join(format!("dx-research-schema27-{}", Uuid::new_v4()));
    std::fs::create_dir(&dir).unwrap();
    for entry in std::fs::read_dir("migrations").unwrap() {
        let entry = entry.unwrap();
        let name = entry.file_name();
        if name.to_str().unwrap()[..4].parse::<usize>().unwrap() <= 27 {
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
    let (store, history, parent) = setup(&pool).await;
    drive_to(&store, parent, 2).await;
    let before = old_products(&pool).await;
    assert!(before.len() > 10);
    dx::infrastructure::database::MIGRATOR
        .run(&pool)
        .await
        .unwrap();
    dx::infrastructure::database::MIGRATOR
        .run(&pool)
        .await
        .unwrap();
    store.ready().await.unwrap();
    assert_eq!(old_products(&pool).await, before);
    let req = request(&[view(&store, parent, 1, history.sources[1].as_of).await]);
    let job = store.create_research_job(&req).await.unwrap();
    assert_eq!(
        store
            .research_registration(job.id)
            .await
            .unwrap()
            .prepared
            .source
            .day_sources
            .len(),
        2
    );
    assert_eq!(old_products(&pool).await, before);
}
