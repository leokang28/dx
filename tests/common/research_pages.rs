//! Actual stored sample bodies and projections, never mocked repository responses.
use super::*;
use dx::application::{
    research_pages::*, research_persistence::ResearchPersistenceRepository, research_queries::*,
    research_runs::ResearchRepository,
};

async fn fixture(pool: &PgPool) -> (PgStore, Uuid) {
    let pool = pool.clone();
    let (store, _, id) =
        tokio::spawn(async move { super::research_registration::registered(&pool).await })
            .await
            .unwrap();
    (store, id)
}
async fn finish_research(store: &PgStore, id: Uuid) {
    let (_sender, stop) = watch::channel(false);
    run_m1_worker(store, &FrozenEvidenceOnly, stop, true, Some(id))
        .await
        .unwrap();
    assert_eq!(store.m1_job(id).await.unwrap().state, "succeeded");
}
async fn current_view(store: &PgStore, id: Uuid) -> ResearchView {
    let registration = store.research_registration(id).await.unwrap();
    store
        .research_view(&ResearchViewRequest {
            job_id: id,
            read_as_of: registration.registered_at + chrono::Duration::days(1),
            through_batches: None,
            include_result: true,
        })
        .await
        .unwrap()
}

#[sqlx::test(migrations = "./migrations")]
async fn research_pages_read_complete_bodies_exclusions_and_counts_with_one_readonly_connection(
    pool: PgPool,
) {
    let (store, id) = fixture(&pool).await;
    finish_research(&store, id).await;
    let view = current_view(&store, id).await;
    let before = super::research_registration::old_products(&pool).await;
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
    let mut progress = ResearchPageProgress::new(&view).unwrap();
    let mut excluded_count = 0;
    for index in &view.batches {
        let request = ResearchPageRequest {
            context: view.context.clone(),
            batch: index.plan.ordinal,
        };
        let page = reader.research_sample_page(&request).await.unwrap();
        let exclusions = reader.research_exclusion_page(&request).await.unwrap();
        page.validate_against(&view).unwrap();
        exclusions.validate_against_samples(&view, &page).unwrap();
        assert_eq!(
            serde_json::to_vec(&page).unwrap(),
            serde_json::to_vec(&reader.research_sample_page(&request).await.unwrap()).unwrap()
        );
        assert_eq!(page.batch.samples.len(), exclusions.scanned_samples);
        assert_eq!(page.next_batch, exclusions.next_batch);
        for excluded in &exclusions.excluded {
            let row = &page.batch.samples[excluded.ordinal - index.plan.first_sample];
            assert!(!row.isolation.partition_eligible);
            assert_eq!(excluded.isolation, row.isolation);
            assert_eq!(excluded.label, row.outcome.label);
            assert_eq!(excluded.partition, row.partition);
            assert_eq!(excluded.dependency, row.dependency);
        }
        excluded_count += exclusions.excluded.len();
        progress.accept_with_exclusions(&page, &exclusions).unwrap();
    }
    let counts = progress.finish().unwrap();
    assert_eq!(counts, view.counts);
    assert_eq!(
        excluded_count,
        counts.registered
            - counts
                .stages
                .values()
                .map(|s| s.partition_eligible)
                .sum::<usize>()
    );
    assert_eq!(
        before,
        super::research_registration::old_products(&pool).await
    );
    single.close().await;
}

#[sqlx::test(migrations = "./migrations")]
async fn research_pages_reject_omissions_duplicates_mixed_context_and_rehashed_bodies(
    pool: PgPool,
) {
    let (store, id) = fixture(&pool).await;
    finish_research(&store, id).await;
    let view = current_view(&store, id).await;
    let request = ResearchPageRequest {
        context: view.context.clone(),
        batch: 0,
    };
    let page = store.research_sample_page(&request).await.unwrap();
    let exclusions = store.research_exclusion_page(&request).await.unwrap();
    assert!(ResearchPageProgress::new(&view).unwrap().finish().is_err());
    let mut progress = ResearchPageProgress::new(&view).unwrap();
    let mut omitted = exclusions.clone();
    assert!(omitted.excluded.pop().is_some());
    assert!(progress.accept_with_exclusions(&page, &omitted).is_err());
    let mut changed = page.clone();
    changed.next_batch = Some(view.batches.len());
    assert!(progress.accept(&changed).is_err());
    let mut changed = page.clone();
    changed.context.job_id = Uuid::new_v4();
    assert!(progress.accept(&changed).is_err());
    let mut changed = page.clone();
    changed.batch.samples[0].dependency.combined_group_id = "f".repeat(64);
    changed.batch.samples[0].content_hash = changed.batch.samples[0]
        .fingerprint(&view.configuration.rules)
        .unwrap();
    changed.batch.content_hash = changed
        .batch
        .fingerprint(&view.configuration.rules)
        .unwrap();
    assert!(progress.accept(&changed).is_err());
    let mut changed = page.clone();
    changed.batch.samples.pop();
    changed.batch.content_hash = changed
        .batch
        .fingerprint(&view.configuration.rules)
        .unwrap();
    assert!(progress.accept(&changed).is_err());
    progress.accept_with_exclusions(&page, &exclusions).unwrap();
    assert!(progress.accept(&page).is_err());
    for index in view.batches.iter().skip(1) {
        progress
            .accept(
                &store
                    .research_sample_page(&ResearchPageRequest {
                        context: view.context.clone(),
                        batch: index.plan.ordinal,
                    })
                    .await
                    .unwrap(),
            )
            .unwrap();
    }
    assert_eq!(progress.finish().unwrap(), view.counts);
    for ordinal in [view.batches.len(), usize::MAX] {
        let bad = ResearchPageRequest {
            context: view.context.clone(),
            batch: ordinal,
        };
        assert_eq!(
            store.research_sample_page(&bad).await.unwrap_err().code(),
            "context_conflict"
        );
        assert_eq!(
            store
                .research_exclusion_page(&bad)
                .await
                .unwrap_err()
                .code(),
            "context_conflict"
        );
    }
    let mut bad = request;
    bad.context.target_hash = "f".repeat(64);
    assert_eq!(
        store.research_sample_page(&bad).await.unwrap_err().code(),
        "context_conflict"
    );
}

#[sqlx::test(migrations = "./migrations")]
async fn research_pages_keep_original_partial_prefix_after_summary_is_sealed(pool: PgPool) {
    let (store, id) = fixture(&pool).await;
    let registration = store.research_registration(id).await.unwrap();
    let empty = current_view(&store, id).await;
    assert_eq!(
        ResearchPageProgress::new(&empty)
            .unwrap()
            .finish()
            .unwrap()
            .registered,
        0
    );
    let mut lease = store.claim_m1(Some(id)).await.unwrap().unwrap();
    let batch = registration
        .prepared
        .batch(0, &registration.request.rules)
        .unwrap();
    lease.job = store.commit_research_batch(&lease, &batch).await.unwrap();
    let prefix = current_view(&store, id).await;
    assert!(prefix.partial);
    let request = ResearchPageRequest {
        context: prefix.context.clone(),
        batch: 0,
    };
    let page = store.research_sample_page(&request).await.unwrap();
    let exclusions = store.research_exclusion_page(&request).await.unwrap();
    let (_sender, stop) = watch::channel(false);
    assert_eq!(
        run_m1_owned(&store, &FrozenEvidenceOnly, lease, stop)
            .await
            .unwrap()
            .state,
        "succeeded"
    );
    assert_eq!(
        serde_json::to_vec(&page).unwrap(),
        serde_json::to_vec(&store.research_sample_page(&request).await.unwrap()).unwrap()
    );
    assert_eq!(
        exclusions,
        store.research_exclusion_page(&request).await.unwrap()
    );
    let mut progress = ResearchPageProgress::new(&prefix).unwrap();
    progress.accept_with_exclusions(&page, &exclusions).unwrap();
    assert_eq!(progress.finish().unwrap().registered, batch.samples.len());
    assert!(
        page.validate_against(&current_view(&store, id).await)
            .is_err()
    );
}

#[sqlx::test(migrations = "./migrations")]
async fn research_pages_reject_corrupt_actual_body_before_returning_exclusions(pool: PgPool) {
    let (store, id) = fixture(&pool).await;
    finish_research(&store, id).await;
    let view = current_view(&store, id).await;
    let request = ResearchPageRequest {
        context: view.context.clone(),
        batch: 0,
    };
    let original = store.research_sample_page(&request).await.unwrap();
    sqlx::query("ALTER TABLE research_sample DISABLE TRIGGER USER")
        .execute(&pool)
        .await
        .unwrap();
    sqlx::query("UPDATE research_sample SET content=jsonb_set(content,'{dependency,combined_group_id}',to_jsonb(repeat('f',64))) WHERE job_id=$1 AND ordinal=0")
        .bind(id).execute(&pool).await.unwrap();
    // Physical counts and publication metadata still match. Actual body verification must fail.
    assert_eq!(
        store.research_fixed_view(&view.context).await.unwrap(),
        view
    );
    assert_eq!(
        store
            .research_sample_page(&request)
            .await
            .unwrap_err()
            .code(),
        "context_conflict"
    );
    assert_eq!(
        store
            .research_exclusion_page(&request)
            .await
            .unwrap_err()
            .code(),
        "context_conflict"
    );
    sqlx::query("UPDATE research_sample SET content=$2 WHERE job_id=$1 AND ordinal=0")
        .bind(id)
        .bind(serde_json::to_value(&original.batch.samples[0]).unwrap())
        .execute(&pool)
        .await
        .unwrap();
    sqlx::query("ALTER TABLE research_sample ENABLE TRIGGER USER")
        .execute(&pool)
        .await
        .unwrap();
    assert_eq!(
        serde_json::to_vec(&store.research_sample_page(&request).await.unwrap()).unwrap(),
        serde_json::to_vec(&original).unwrap()
    );
}
