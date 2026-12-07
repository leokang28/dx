//! Fixed publication clocks and prefixes over actual synthetic PostgreSQL outputs.
use super::{
    research_registration::{old_products, registered as register_fixture},
    *,
};
use chrono::Duration;
use dx::application::{
    research_persistence::ResearchPersistenceRepository,
    research_queries::{ResearchQueryRepository, ResearchViewRequest},
    research_runs::ResearchRepository,
};

async fn registered(
    pool: &PgPool,
) -> (
    PgStore,
    dx::domain::research_request::ResearchRunRequest,
    Uuid,
) {
    // The multi-stage M1-M3 fixture has its own executor frame. GDB showed the
    // caller's large query assertions plus fixture setup exceeded the test stack
    // before the first query ran; no larger stack or production change is needed.
    let pool = pool.clone();
    tokio::spawn(async move { register_fixture(&pool).await })
        .await
        .unwrap()
}

async fn complete(store: &PgStore, id: Uuid) {
    let (_sender, stop) = watch::channel(false);
    run_m1_worker(store, &FrozenEvidenceOnly, stop, true, Some(id))
        .await
        .unwrap();
    assert_eq!(store.m1_job(id).await.unwrap().state, "succeeded");
}

#[sqlx::test(migrations = "./migrations")]
async fn research_query_view_freezes_empty_partial_and_final_prefixes_with_exact_clocks(
    pool: PgPool,
) {
    let (store, _, id) = registered(&pool).await;
    let reg = store.research_registration(id).await.unwrap();
    let before = old_products(&pool).await;
    let request = ResearchViewRequest {
        job_id: id,
        read_as_of: reg.registered_at + Duration::days(1),
        through_batches: None,
        include_result: true,
    };
    let empty = store.research_view(&request).await.unwrap();
    assert!(empty.partial && empty.result.is_none() && empty.batches.is_empty());
    assert_eq!(empty.committed_samples, 0);
    assert!(empty.counts.registered > 0);
    let mut earlier = request.clone();
    earlier.read_as_of = reg.registered_at - Duration::microseconds(1);
    assert_eq!(
        store.research_view(&earlier).await.unwrap_err().code(),
        "context_conflict"
    );
    earlier.read_as_of = reg.registered_at;
    assert_eq!(
        store
            .research_view(&earlier)
            .await
            .unwrap()
            .committed_samples,
        0
    );
    let mut lease = store.claim_m1(Some(id)).await.unwrap().unwrap();
    for plan in &reg.prepared.preparation.batches {
        let batch = reg
            .prepared
            .batch(plan.ordinal, &reg.request.rules)
            .unwrap();
        lease.job = store.commit_research_batch(&lease, &batch).await.unwrap();
    }
    let partial = store.research_view(&request).await.unwrap();
    assert!(partial.partial && partial.result.is_none());
    assert_eq!(
        partial.committed_samples,
        reg.prepared.preparation.samples.len()
    );
    let mut boundary = request.clone();
    boundary.read_as_of = partial.batches[0].available_at;
    let exact = store.research_view(&boundary).await.unwrap();
    assert_eq!(exact.context.through_batches, 1);
    boundary.read_as_of -= Duration::microseconds(1);
    assert!(
        store
            .research_view(&boundary)
            .await
            .unwrap()
            .batches
            .is_empty()
    );
    store.seal_research(&lease).await.unwrap();
    assert_eq!(
        store.research_fixed_view(&empty.context).await.unwrap(),
        empty
    );
    assert_eq!(
        store.research_fixed_view(&partial.context).await.unwrap(),
        partial
    );
    let full = store.research_view(&request).await.unwrap();
    full.validate().unwrap();
    assert!(!full.partial);
    let result = full.result.as_ref().unwrap();
    assert_eq!(full.committed_samples, full.counts.registered);
    boundary.read_as_of = result.available_at;
    assert!(
        store
            .research_view(&boundary)
            .await
            .unwrap()
            .result
            .is_some()
    );
    boundary.read_as_of -= Duration::microseconds(1);
    assert!(
        store
            .research_view(&boundary)
            .await
            .unwrap()
            .result
            .is_none()
    );
    assert_eq!(full.configuration.partitions, reg.request.partitions);
    assert_eq!(full.counts, reg.prepared.preparation.counts);
    assert!(!result.content.research_eligible && !result.content.model_fitted);
    let mut later = request.clone();
    later.read_as_of += Duration::days(365);
    let later = store.research_view(&later).await.unwrap();
    assert_eq!(full.configuration, later.configuration);
    assert_eq!(full.result, later.result);
    assert_eq!(full.counts, later.counts);
    assert_eq!(
        store.research_fixed_view(&full.context).await.unwrap(),
        full
    );
    assert_eq!(before, old_products(&pool).await);
}

#[sqlx::test(migrations = "./migrations")]
async fn research_query_view_rejects_forged_mixed_context_and_oversized_prefix(pool: PgPool) {
    let (store, mut req, id) = registered(&pool).await;
    complete(&store, id).await;
    let reg = store.research_registration(id).await.unwrap();
    let request = ResearchViewRequest {
        job_id: id,
        read_as_of: reg.registered_at + Duration::days(1),
        through_batches: None,
        include_result: true,
    };
    let view = store.research_view(&request).await.unwrap();
    let mut contexts = Vec::new();
    let mut changed = view.context.clone();
    changed.preparation_hash = "f".repeat(64);
    contexts.push(changed);
    let mut changed = view.context.clone();
    changed.target_hash = "f".repeat(64);
    contexts.push(changed);
    let mut changed = view.context.clone();
    changed.partitions_hash = "f".repeat(64);
    contexts.push(changed);
    let mut changed = view.context.clone();
    changed.read_as_of += Duration::seconds(1);
    contexts.push(changed);
    let mut changed = view.context.clone();
    changed.result_hash = None;
    contexts.push(changed);
    let mut changed = view.clone();
    changed
        .counts
        .stages
        .get_mut(&dx::domain::research_partitions::ResearchStage::Train)
        .unwrap()
        .partition_eligible = 1;
    changed.context.view_hash = changed.fingerprint().unwrap();
    contexts.push(changed.context);
    req.intent_key = "synthetic-research-other-query".into();
    req.random_seed = "ffffffffffffffff".into();
    let other = store.create_research_job(&req).await.unwrap();
    let mut changed = view.context.clone();
    changed.job_id = other.id;
    contexts.push(changed);
    for context in contexts {
        assert_eq!(
            store
                .research_fixed_view(&context)
                .await
                .unwrap_err()
                .code(),
            "context_conflict"
        );
    }
    for count in [view.expected_batches + 1, 513, usize::MAX] {
        let mut oversized = request.clone();
        oversized.through_batches = Some(count);
        assert_eq!(
            store.research_view(&oversized).await.unwrap_err().code(),
            "context_conflict"
        );
    }
    let mut json = serde_json::to_value(&request).unwrap();
    json["label_read_as_of"] = serde_json::json!(request.read_as_of);
    assert!(serde_json::from_value::<ResearchViewRequest>(json).is_err());
}

#[sqlx::test(migrations = "./migrations")]
async fn research_query_view_keeps_cancelled_prefix_and_uses_one_read_only_connection(
    pool: PgPool,
) {
    let (store, _, id) = registered(&pool).await;
    let reg = store.research_registration(id).await.unwrap();
    let request = ResearchViewRequest {
        job_id: id,
        read_as_of: reg.registered_at + Duration::days(1),
        through_batches: None,
        include_result: true,
    };
    let lease = store.claim_m1(Some(id)).await.unwrap().unwrap();
    let batch = reg.prepared.batch(0, &reg.request.rules).unwrap();
    store.commit_research_batch(&lease, &batch).await.unwrap();
    let before = store.research_view(&request).await.unwrap();
    store.cancel_m1(id).await.unwrap();
    let options = (*pool.connect_options())
        .clone()
        .options([("default_transaction_read_only", "on")]);
    let single = sqlx::postgres::PgPoolOptions::new()
        .max_connections(1)
        .acquire_timeout(std::time::Duration::from_secs(3))
        .connect_with(options)
        .await
        .unwrap();
    let reader = PgStore::new(single.clone());
    let after = reader.research_fixed_view(&before.context).await.unwrap();
    assert_eq!(after, before);
    assert!(after.partial && after.result.is_none());
    assert_eq!(after.committed_samples, batch.samples.len());
    assert_eq!(reader.m1_job(id).await.unwrap().state, "cancelled");
    single.close().await;
}

#[sqlx::test(migrations = "./migrations")]
async fn research_query_view_rejects_actual_missing_rows_and_rehashed_result(pool: PgPool) {
    let (store, _, id) = registered(&pool).await;
    complete(&store, id).await;
    let reg = store.research_registration(id).await.unwrap();
    let request = ResearchViewRequest {
        job_id: id,
        read_as_of: reg.registered_at + Duration::days(1),
        through_batches: None,
        include_result: true,
    };
    let view = store.research_view(&request).await.unwrap();
    let original = view.result.as_ref().unwrap().content.clone();
    let mut forged = original.clone();
    forged
        .counts
        .stages
        .get_mut(&dx::domain::research_partitions::ResearchStage::Train)
        .unwrap()
        .partition_eligible = 1;
    forged.content_hash = forged.fingerprint(&reg.request.rules).unwrap();
    sqlx::query("ALTER TABLE research_result DISABLE TRIGGER USER")
        .execute(&pool)
        .await
        .unwrap();
    sqlx::query("UPDATE research_result SET content=$2,content_hash=$3 WHERE job_id=$1")
        .bind(id)
        .bind(serde_json::to_value(&forged).unwrap())
        .bind(&forged.content_hash)
        .execute(&pool)
        .await
        .unwrap();
    assert_eq!(
        store.research_view(&request).await.unwrap_err().code(),
        "context_conflict"
    );
    sqlx::query("UPDATE research_result SET content=$2,content_hash=$3 WHERE job_id=$1")
        .bind(id)
        .bind(serde_json::to_value(&original).unwrap())
        .bind(&original.content_hash)
        .execute(&pool)
        .await
        .unwrap();
    sqlx::query("ALTER TABLE research_result ENABLE TRIGGER USER")
        .execute(&pool)
        .await
        .unwrap();
    assert_eq!(
        store.research_fixed_view(&view.context).await.unwrap(),
        view
    );
    sqlx::query("ALTER TABLE research_sample DISABLE TRIGGER USER")
        .execute(&pool)
        .await
        .unwrap();
    sqlx::query("DELETE FROM research_sample WHERE job_id=$1 AND ordinal=0")
        .bind(id)
        .execute(&pool)
        .await
        .unwrap();
    assert_eq!(
        store
            .research_fixed_view(&view.context)
            .await
            .unwrap_err()
            .code(),
        "context_conflict"
    );
}
