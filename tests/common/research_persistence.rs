//! Fenced batch/receipt/result transactions in disposable real PostgreSQL.
use super::{
    research_registration::{old_products, registered},
    *,
};
use dx::application::{
    research_persistence::{ResearchPersistenceRepository, ResearchPreparationStatus},
    research_runs::ResearchRepository,
};

#[sqlx::test(migrations = false)]
async fn research_persistence_upgrade_keeps_registered_input_and_legacy_outputs(pool: PgPool) {
    let dir = std::env::temp_dir().join(format!("dx-research-schema28-{}", Uuid::new_v4()));
    std::fs::create_dir(&dir).unwrap();
    for entry in std::fs::read_dir("migrations").unwrap() {
        let entry = entry.unwrap();
        let name = entry.file_name();
        if name.to_str().unwrap()[..4].parse::<usize>().unwrap() <= 28 {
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
    let (store, _, id) = registered(&pool).await;
    let registered = store.research_registration(id).await.unwrap();
    let original = serde_json::to_vec(&registered).unwrap();
    let before = old_products(&pool).await;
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
        original,
        serde_json::to_vec(&store.research_registration(id).await.unwrap()).unwrap()
    );
    let mut lease = store.claim_m1(Some(id)).await.unwrap().unwrap();
    for plan in &registered.prepared.preparation.batches {
        let batch = registered
            .prepared
            .batch(plan.ordinal, &registered.request.rules)
            .unwrap();
        lease.job = store.commit_research_batch(&lease, &batch).await.unwrap();
    }
    store.seal_research(&lease).await.unwrap();
    assert_eq!(
        store.research_result(id).await.unwrap().preparation_hash,
        registered.prepared.content_hash
    );
    assert_eq!(before, old_products(&pool).await);
}

#[sqlx::test(migrations = "./migrations")]
async fn research_persistence_empty_actual_source_seals_one_summary_without_sample_batches(
    pool: PgPool,
) {
    use dx::application::history_runs::HistoryRepository;
    let (store, sources, base) = m1::fixture(&pool).await;
    sqlx::raw_sql("DELETE FROM stock_daily; DELETE FROM news_article;")
        .execute(&pool)
        .await
        .unwrap();
    let selected = next_day(&pool, &store, &sources, &base, 1, false).await;
    let calendar:serde_json::Value=sqlx::query_scalar("SELECT i.payload->'calendar' FROM candidate_report_intent i JOIN theme_evidence_run e ON e.report_id=i.job_id WHERE e.id=$1")
        .bind(selected.evidence_run_id).fetch_one(&pool).await.unwrap();
    let history:dx::domain::history_request::HistoryRunRequest=serde_json::from_value(serde_json::json!({
        "intent_key":"synthetic-research-empty-history","sources":[{"evidence_run_id":selected.evidence_run_id,"as_of":selected.context.as_of}],
        "calendar":calendar,"previous_episode_run_id":null,
    })).unwrap();
    let parent = store.create_history_job(&history).await.unwrap();
    super::research_sources::drive_to(&store, parent.id, 1).await;
    let req = super::research_sources::request(&[super::research_sources::view(
        &store,
        parent.id,
        0,
        selected.context.as_of,
    )
    .await]);
    let job = store.create_research_job(&req).await.unwrap();
    let registered = store.research_registration(job.id).await.unwrap();
    assert_eq!(registered.prepared.preparation.counts.registered, 0);
    assert!(registered.prepared.preparation.batches.is_empty());
    assert_eq!(job.total_units, 1);
    let (_sender, stop) = watch::channel(false);
    run_m1_worker(&store, &FrozenEvidenceOnly, stop, true, Some(job.id))
        .await
        .unwrap();
    assert_eq!(store.m1_job(job.id).await.unwrap().state, "succeeded");
    let result = store.research_result(job.id).await.unwrap();
    assert_eq!(result.status, ResearchPreparationStatus::InsufficientData);
    assert_eq!(result.empty_eligible_stages.len(), 4);
    assert_eq!(result.batches, 0);
    use dx::application::research_queries::{ResearchQueryRepository, ResearchViewRequest};
    let read_as_of = sqlx::query_scalar("SELECT clock_timestamp()")
        .fetch_one(&pool)
        .await
        .unwrap();
    let view = store
        .research_view(&ResearchViewRequest {
            job_id: job.id,
            read_as_of,
            through_batches: None,
            include_result: true,
        })
        .await
        .unwrap();
    assert!(!view.partial && view.batches.is_empty());
    assert_eq!(view.committed_samples, 0);
    use dx::application::research_pages::{
        ResearchPageProgress, ResearchPageRepository, ResearchPageRequest,
    };
    assert_eq!(
        ResearchPageProgress::new(&view).unwrap().finish().unwrap(),
        view.counts
    );
    assert!(
        store
            .research_sample_page(&ResearchPageRequest {
                context: view.context.clone(),
                batch: 0
            })
            .await
            .is_err()
    );
    super::research_report_render::assert_empty(&view).await;
    super::research_report_export::assert_empty(&store, &view).await;
    super::comparison_samples::assert_empty(&view);
    super::comparison_cohorts::assert_empty(&view);
    super::comparison_detection::assert_empty(&view);
    super::comparison_price_sources::assert_empty(&store, &view).await;
    super::comparison_market_sources::assert_empty(&store, &view).await;
    super::comparison_news_sources::assert_empty(&store, &view).await;
    super::comparison_group_sources::assert_empty(&store, &view).await;
    super::comparison_link_sources::assert_empty(&store, &view).await;
    super::comparison_member_sources::assert_empty(&store, &view).await;
    super::comparison_state_sources::assert_empty(&store, &view).await;
    super::comparison_feature_sources::assert_empty(&store, &view).await;
    super::comparison_feature_range::assert_empty(&store, &view).await;
    super::comparison_registration::assert_empty(&store, &view).await;
    super::comparison_model_storage::assert_empty(&pool, &store, &view).await;
    assert_eq!(view.result.unwrap().content, result);
    assert_eq!(
        sqlx::query_scalar::<_, i64>("SELECT count(*) FROM research_batch WHERE job_id=$1")
            .bind(job.id)
            .fetch_one(&pool)
            .await
            .unwrap(),
        0
    );
    assert_eq!(
        sqlx::query_scalar::<_, i64>("SELECT count(*) FROM m1_committed_unit WHERE job_id=$1")
            .bind(job.id)
            .fetch_one(&pool)
            .await
            .unwrap(),
        1
    );
}

#[sqlx::test(migrations = "./migrations")]
async fn research_persistence_commits_complete_batches_and_insufficient_result_atomically(
    pool: PgPool,
) {
    let (store, _, id) = registered(&pool).await;
    let original = old_products(&pool).await;
    let registration = store.research_registration(id).await.unwrap();
    let prepared = &registration.prepared;
    let mut lease = store.claim_m1(Some(id)).await.unwrap().unwrap();
    assert!(store.seal_research(&lease).await.is_err());
    for plan in &prepared.preparation.batches {
        let batch = prepared
            .batch(plan.ordinal, &registration.request.rules)
            .unwrap();
        let (a, b) = tokio::join!(
            store.commit_research_batch(&lease, &batch),
            store.commit_research_batch(&lease, &batch)
        );
        let next = a.unwrap();
        assert_eq!(b.unwrap().checkpoint, next.checkpoint);
        assert_eq!(next.checkpoint, plan.ordinal + 1);
        assert_eq!(next.state, "running");
        // Simulate a lost acknowledgement: reuse the exact original owner and input.
        assert_eq!(
            store
                .commit_research_batch(&lease, &batch)
                .await
                .unwrap()
                .checkpoint,
            next.checkpoint
        );
        let saved = store.research_batch(id, plan.ordinal).await.unwrap();
        assert_eq!(
            serde_json::to_vec(&saved).unwrap(),
            serde_json::to_vec(&batch).unwrap()
        );
        let receipt:i64=sqlx::query_scalar("SELECT count(*) FROM m1_committed_unit WHERE job_id=$1 AND ordinal=$2 AND generation=$3")
            .bind(id).bind(plan.ordinal as i32).bind(lease.job.generation).fetch_one(&pool).await.unwrap();
        assert_eq!(receipt, 1);
        lease.job = next;
    }
    let mut forged =
        dx::application::research_persistence::ResearchResult::from_registration(&registration)
            .unwrap();
    forged.model_fitted = true;
    forged.content_hash = forged.fingerprint(&registration.request.rules).unwrap();
    let error=sqlx::query("INSERT INTO research_result(job_id,ordinal,generation,owner_token,content,content_hash) VALUES($1,$2,$3,$4,$5,$6)")
        .bind(id).bind(lease.job.checkpoint as i32).bind(lease.job.generation).bind(lease.owner_token)
        .bind(serde_json::to_value(&forged).unwrap()).bind(&forged.content_hash).execute(&pool).await.unwrap_err();
    assert_eq!(
        error.as_database_error().unwrap().code().as_deref(),
        Some("23514")
    );
    let succeeded = store.seal_research(&lease).await.unwrap();
    assert_eq!(succeeded.state, "succeeded");
    assert_eq!(succeeded.checkpoint, succeeded.total_units);
    let result = store.research_result(id).await.unwrap();
    assert_eq!(result.status, ResearchPreparationStatus::InsufficientData);
    assert_eq!(result.counts, prepared.preparation.counts);
    assert!(!result.model_fitted && !result.research_eligible);
    assert_eq!(result.registered_at, registration.registered_at);
    assert_eq!(
        sqlx::query_scalar::<_, i64>("SELECT count(*) FROM research_sample WHERE job_id=$1")
            .bind(id)
            .fetch_one(&pool)
            .await
            .unwrap(),
        result.counts.registered as i64
    );
    assert_eq!(
        sqlx::query_scalar::<_, i64>("SELECT count(*) FROM m1_committed_unit WHERE job_id=$1")
            .bind(id)
            .fetch_one(&pool)
            .await
            .unwrap(),
        succeeded.total_units as i64
    );
    assert_eq!(
        sqlx::query_scalar::<_, String>(
            "SELECT outcome FROM m1_attempt WHERE job_id=$1 AND generation=$2"
        )
        .bind(id)
        .bind(lease.job.generation)
        .fetch_one(&pool)
        .await
        .unwrap(),
        "succeeded"
    );
    assert_eq!(result, store.research_result(id).await.unwrap());
    assert_eq!(old_products(&pool).await, original);
    for command in [
        "DELETE FROM research_sample WHERE job_id=$1",
        "DELETE FROM research_batch WHERE job_id=$1",
        "DELETE FROM research_result WHERE job_id=$1",
        "UPDATE research_sample SET content_hash=repeat('f',64) WHERE job_id=$1",
        "UPDATE research_batch SET content_hash=repeat('f',64) WHERE job_id=$1",
        "UPDATE research_result SET content_hash=repeat('f',64) WHERE job_id=$1",
    ] {
        let e = sqlx::query(command)
            .bind(id)
            .execute(&pool)
            .await
            .unwrap_err();
        assert_eq!(
            e.as_database_error().unwrap().code().as_deref(),
            Some("55000")
        );
    }
}

#[sqlx::test(migrations = "./migrations")]
async fn research_persistence_fences_stale_owner_and_rolls_back_lost_receipt(pool: PgPool) {
    let (store, _, id) = registered(&pool).await;
    let registration = store.research_registration(id).await.unwrap();
    let batch = registration
        .prepared
        .batch(0, &registration.request.rules)
        .unwrap();
    let old = store.claim_m1(Some(id)).await.unwrap().unwrap();
    sqlx::query("UPDATE m1_job SET lease_until=clock_timestamp()-interval '1 second' WHERE id=$1")
        .bind(id)
        .execute(&pool)
        .await
        .unwrap();
    let current = store.claim_m1(Some(id)).await.unwrap().unwrap();
    assert!(current.job.generation > old.job.generation);
    let error=sqlx::query("INSERT INTO research_batch(job_id,ordinal,generation,owner_token,first_sample,sample_count,preparation_hash,source_index_hash,content_hash) VALUES($1,0,$2,$3,0,$4,$5,$6,$7)")
        .bind(id).bind(old.job.generation).bind(old.owner_token).bind(batch.samples.len() as i32)
        .bind(&batch.preparation_hash).bind(&batch.source_index_hash).bind(&batch.content_hash).execute(&pool).await.unwrap_err();
    assert_eq!(
        error.as_database_error().unwrap().code().as_deref(),
        Some("23514")
    );
    assert_eq!(
        store
            .commit_research_batch(&old, &batch)
            .await
            .unwrap_err()
            .code(),
        "ownership_lost"
    );
    let mut forged = batch.clone();
    forged.samples[0].dependency.combined_group_id = "f".repeat(64);
    forged.samples[0].content_hash = forged.samples[0]
        .fingerprint(&registration.request.rules)
        .unwrap();
    forged.content_hash = forged.fingerprint(&registration.request.rules).unwrap();
    assert!(
        store
            .commit_research_batch(&current, &forged)
            .await
            .is_err()
    );
    sqlx::raw_sql("CREATE FUNCTION reject_research_test_receipt() RETURNS trigger LANGUAGE plpgsql AS $$ BEGIN IF EXISTS(SELECT 1 FROM m1_job WHERE id=NEW.job_id AND kind='research_experiment') THEN RAISE EXCEPTION 'synthetic lost receipt' USING ERRCODE='23514'; END IF; RETURN NEW; END; $$; CREATE TRIGGER reject_research_test_receipt BEFORE INSERT ON m1_committed_unit FOR EACH ROW EXECUTE FUNCTION reject_research_test_receipt();")
        .execute(&pool).await.unwrap();
    assert!(store.commit_research_batch(&current, &batch).await.is_err());
    assert_eq!(store.m1_job(id).await.unwrap().checkpoint, 0);
    for query in [
        "SELECT count(*) FROM research_batch WHERE job_id=$1",
        "SELECT count(*) FROM research_sample WHERE job_id=$1",
        "SELECT count(*) FROM m1_committed_unit WHERE job_id=$1",
    ] {
        assert_eq!(
            sqlx::query_scalar::<_, i64>(query)
                .bind(id)
                .fetch_one(&pool)
                .await
                .unwrap(),
            0
        );
    }
    sqlx::query("DROP TRIGGER reject_research_test_receipt ON m1_committed_unit")
        .execute(&pool)
        .await
        .unwrap();
    let next = store.commit_research_batch(&current, &batch).await.unwrap();
    assert_eq!(next.checkpoint, 1);
    store.cancel_m1(id).await.unwrap();
    assert_eq!(
        store
            .commit_research_batch(&current, &batch)
            .await
            .unwrap_err()
            .code(),
        "ownership_lost"
    );
    assert_eq!(
        store.research_batch(id, 0).await.unwrap().samples.len(),
        batch.samples.len()
    );
    assert!(store.research_result(id).await.is_err());
}

#[sqlx::test(migrations = "./migrations")]
async fn research_persistence_rejects_corrupt_body_before_sealing_and_missing_sample_counts(
    pool: PgPool,
) {
    let (store, _, id) = registered(&pool).await;
    let registration = store.research_registration(id).await.unwrap();
    assert_eq!(
        registration.prepared.preparation.batches.len(),
        1,
        "fixture must isolate final seal from later batches"
    );
    let batch = registration
        .prepared
        .batch(0, &registration.request.rules)
        .unwrap();
    let mut lease = store.claim_m1(Some(id)).await.unwrap().unwrap();
    lease.job = store.commit_research_batch(&lease, &batch).await.unwrap();
    sqlx::query("ALTER TABLE research_sample DISABLE TRIGGER USER")
        .execute(&pool)
        .await
        .unwrap();
    sqlx::query("UPDATE research_sample SET content=jsonb_set(content,'{dependency,combined_group_id}',to_jsonb(repeat('f',64))) WHERE job_id=$1 AND ordinal=0").bind(id).execute(&pool).await.unwrap();
    assert!(store.research_batch(id, 0).await.is_err());
    assert!(store.seal_research(&lease).await.is_err());
    assert_eq!(store.m1_job(id).await.unwrap().checkpoint, 1);
    assert_eq!(
        sqlx::query_scalar::<_, i64>("SELECT count(*) FROM research_result WHERE job_id=$1")
            .bind(id)
            .fetch_one(&pool)
            .await
            .unwrap(),
        0
    );
    sqlx::query("UPDATE research_sample SET content=$2 WHERE job_id=$1 AND ordinal=0")
        .bind(id)
        .bind(serde_json::to_value(&batch.samples[0]).unwrap())
        .execute(&pool)
        .await
        .unwrap();
    store.research_batch(id, 0).await.unwrap();
    sqlx::query("DELETE FROM research_sample WHERE job_id=$1 AND ordinal=0")
        .bind(id)
        .execute(&pool)
        .await
        .unwrap();
    assert!(store.seal_research(&lease).await.is_err());
    assert!(store.research_batch(id, 0).await.is_err());
    assert_eq!(store.m1_job(id).await.unwrap().state, "running");
}

#[sqlx::test(migrations = "./migrations")]
async fn research_persistence_sql_cannot_advance_without_output_or_commit_partial_batch(
    pool: PgPool,
) {
    let (store, _, id) = registered(&pool).await;
    let registration = store.research_registration(id).await.unwrap();
    let batch = registration
        .prepared
        .batch(0, &registration.request.rules)
        .unwrap();
    let lease = store.claim_m1(Some(id)).await.unwrap().unwrap();
    for partial in [false, true] {
        let mut tx = pool.begin().await.unwrap();
        if partial {
            sqlx::query("INSERT INTO research_batch(job_id,ordinal,generation,owner_token,first_sample,sample_count,preparation_hash,source_index_hash,content_hash) VALUES($1,0,$2,$3,0,$4,$5,$6,$7)")
                .bind(id).bind(lease.job.generation).bind(lease.owner_token).bind(batch.samples.len() as i32)
                .bind(&batch.preparation_hash).bind(&batch.source_index_hash).bind(&batch.content_hash).execute(&mut *tx).await.unwrap();
        }
        sqlx::query("UPDATE m1_job SET checkpoint=1 WHERE id=$1")
            .bind(id)
            .execute(&mut *tx)
            .await
            .unwrap();
        sqlx::query("INSERT INTO m1_committed_unit(job_id,ordinal,generation) VALUES($1,0,$2)")
            .bind(id)
            .bind(lease.job.generation)
            .execute(&mut *tx)
            .await
            .unwrap();
        let error = tx.commit().await.unwrap_err();
        assert_eq!(
            error.as_database_error().unwrap().code().as_deref(),
            Some("23514")
        );
        assert_eq!(store.m1_job(id).await.unwrap().checkpoint, 0);
    }
    let mut missing = batch.clone();
    missing.samples.pop();
    missing.content_hash = missing.fingerprint(&registration.request.rules).unwrap();
    assert!(store.commit_research_batch(&lease, &missing).await.is_err());
    assert_eq!(store.m1_job(id).await.unwrap().checkpoint, 0);
}
