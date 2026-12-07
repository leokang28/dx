//! Synthetic contracts over real M1-M3 products in sqlx-owned databases only.
use super::*;
use chrono::{DateTime, Duration, Utc};
use dx::{
    application::{
        error::AppError,
        history_queries::{HistoryQueryRepository, HistoryView, HistoryViewRequest},
        history_runs::HistoryRepository,
        research_inputs::ResearchSourceRepository,
    },
    domain::{history_request::HistoryRunRequest, research_request::ResearchRunRequest},
};
use std::time::Duration as Timeout;

pub(super) async fn setup(pool: &PgPool) -> (PgStore, HistoryRunRequest, Uuid) {
    let (store, _, mut request) = super::history_sources::fixture(pool).await;
    request.retry.max_attempts = 1;
    request.retry.lease_seconds = 300;
    let id = store.create_history_job(&request).await.unwrap().id;
    (store, request, id)
}

pub(super) async fn drive_to(store: &PgStore, id: Uuid, day: usize) {
    let (_sender, stop) = watch::channel(false);
    tokio::time::timeout(Timeout::from_secs(120), async {
        for _ in 0..512 {
            let job = store.m1_job(id).await.unwrap();
            assert!(!["failed", "cancelled"].contains(&job.state.as_str()));
            if job.checkpoint == day {
                return;
            }
            assert!(job.checkpoint < day);
            run_m1_worker(store, &FrozenEvidenceOnly, stop.clone(), true, Some(id))
                .await
                .unwrap();
            tokio::time::sleep(Timeout::from_millis(2)).await;
        }
        panic!("synthetic history exceeded registered test invocation budget");
    })
    .await
    .expect("synthetic history exceeded 120 seconds");
}

pub(super) async fn view(store: &PgStore, id: Uuid, day: usize, at: DateTime<Utc>) -> HistoryView {
    store
        .history_view(&HistoryViewRequest {
            parent_id: id,
            through_day: Some(day),
            as_of: at,
        })
        .await
        .unwrap()
}

pub(super) fn request(views: &[HistoryView]) -> ResearchRunRequest {
    let at = views[0].days[0].as_of;
    let partition = |offset| {
        serde_json::json!({
            "start":at+Duration::days(offset),"end":at+Duration::days(offset+10),
            "label_read_as_of":at+Duration::days(offset+10),
        })
    };
    let request:ResearchRunRequest=serde_json::from_value(serde_json::json!({
        "intent_key":"synthetic-research-history-index",
        "histories":views.iter().map(|v|serde_json::json!({"parent_id":v.context.parent_id,
            "through_day":v.context.through_day,"as_of":v.context.as_of,"prefix_hash":v.context.prefix_hash})).collect::<Vec<_>>(),
        "track":"common","population":"news_and_market_candidate_union",
        "target":{"horizon":1,"metric":{"kind":"outcome","target":"analysis_price_return"},"response":{"kind":"continuous"}},
        "partitions":{"train":partition(-20),"tune":partition(-10),"calibration":partition(0),"test":partition(10)},
        "isolation":{"embargo_sessions":0,"time_block_sessions":5},"random_seed":"0123456789abcdef",
    })).unwrap();
    request.validate().unwrap();
    request
}

pub(super) fn domain(error: AppError, code: &str, field: &str) {
    match error {
        AppError::Domain(error) => {
            assert_eq!(error.code, code);
            assert_eq!(error.field, field);
        }
        other => panic!("expected {code}/{field}, got {other:?}"),
    }
}

#[sqlx::test(migrations = "./migrations")]
async fn research_history_index_uses_one_read_only_connection_and_keeps_partial_prefix_after_later_commit(
    pool: PgPool,
) {
    let (store, history, parent) = setup(&pool).await;
    drive_to(&store, parent, 1).await;
    let selected = view(&store, parent, 0, history.sources[0].as_of).await;
    assert!(selected.partial);
    let request = request(std::slice::from_ref(&selected));
    let options = (*pool.connect_options())
        .clone()
        .options([("default_transaction_read_only", "on")]);
    let single_pool = sqlx::postgres::PgPoolOptions::new()
        .max_connections(1)
        .acquire_timeout(Timeout::from_secs(3))
        .connect_with(options)
        .await
        .unwrap();
    let single = PgStore::new(single_pool.clone());
    let jobs: i64 = sqlx::query_scalar("SELECT count(*) FROM m1_job")
        .fetch_one(&pool)
        .await
        .unwrap();
    let before = tokio::time::timeout(
        Timeout::from_secs(10),
        single.research_history_index(&request),
    )
    .await
    .expect("must not acquire a nested pool connection")
    .unwrap();
    assert_eq!(before.days.len(), 1);
    assert_eq!(before.sources[0].context, selected.context);
    assert_eq!(before.sources[0].selected_days, 1);
    assert_eq!(before.sources[0].parent_requested_days, 2);
    assert_eq!(
        before.days[0].day.content_hash,
        selected.days[0].content_hash
    );
    assert_eq!(
        before.sources[0].build_fingerprint,
        selected.build_fingerprint
    );
    assert_eq!(
        sqlx::query_scalar::<_, i64>("SELECT count(*) FROM m1_job")
            .fetch_one(&pool)
            .await
            .unwrap(),
        jobs
    );
    drive_to(&store, parent, 2).await;
    let after = single.research_history_index(&request).await.unwrap();
    assert_eq!(before.content_hash, after.content_hash);
    assert_eq!(before.days, after.days);
    let full = view(&store, parent, 1, history.sources[1].as_of).await;
    let full_request = super::research_sources::request(&[full]);
    let complete = single.research_history_index(&full_request).await.unwrap();
    assert_eq!(complete.days.len(), 2);
    assert!(!complete.sources[0].parent_partial);
    assert_eq!(complete.days[1].day.as_of, history.sources[1].as_of);
    single_pool.close().await;
}

#[sqlx::test(migrations = "./migrations")]
async fn research_history_index_rejects_wrong_prefix_unpublished_day_missing_parent_and_missing_day_row(
    pool: PgPool,
) {
    let (store, history, parent) = setup(&pool).await;
    drive_to(&store, parent, 2).await;
    let selected = view(&store, parent, 1, history.sources[1].as_of).await;
    let original = request(&[selected]);
    let mut wrong = original.clone();
    wrong.histories[0].prefix_hash = "f".repeat(64);
    domain(
        store.research_history_index(&wrong).await.unwrap_err(),
        "context_conflict",
        "research_history_selector",
    );
    let mut wrong = original.clone();
    wrong.histories[0].through_day = 2;
    domain(
        store.research_history_index(&wrong).await.unwrap_err(),
        "not_ready",
        "history_prefix",
    );
    let mut wrong = original.clone();
    wrong.histories[0].parent_id = Uuid::from_u128(456789);
    assert!(matches!(
        store.research_history_index(&wrong).await,
        Err(AppError::NotFound)
    ));
    let mut wrong = original.clone();
    wrong.histories[0].as_of = history.sources[0].as_of;
    assert!(store.research_history_index(&wrong).await.is_err());
    // Corrupt only this sqlx-owned database: publication metadata still says two days.
    sqlx::query("ALTER TABLE theme_history_day DISABLE TRIGGER USER")
        .execute(&pool)
        .await
        .unwrap();
    sqlx::query("DELETE FROM theme_history_day WHERE parent_id=$1 AND day_index=0")
        .bind(parent)
        .execute(&pool)
        .await
        .unwrap();
    domain(
        store.research_history_index(&original).await.unwrap_err(),
        "context_conflict",
        "history_query_inventory",
    );
}

#[sqlx::test(migrations = "./migrations")]
async fn research_history_index_rejects_overlapping_actual_dates_from_distinct_complete_parents(
    pool: PgPool,
) {
    let (store, mut history, first) = setup(&pool).await;
    drive_to(&store, first, 2).await;
    history.intent_key = "synthetic-independent-overlapping-history".into();
    let second = store.create_history_job(&history).await.unwrap().id;
    drive_to(&store, second, 2).await;
    assert_ne!(first, second);
    let at = history.sources[1].as_of;
    let views = vec![
        view(&store, first, 1, at).await,
        view(&store, second, 1, at + Duration::days(1)).await,
    ];
    domain(
        store
            .research_history_index(&request(&views))
            .await
            .unwrap_err(),
        "context_conflict",
        "research_history_chronology",
    );
}

#[sqlx::test(migrations = "./migrations")]
async fn research_candidates_keep_complete_unmapped_inventory_and_same_ids_after_prefix_extension(
    pool: PgPool,
) {
    use dx::domain::{policy::content_hash, research_candidates::ResearchRegistrationNote};
    use std::collections::BTreeSet;
    let (store, _, history) = super::history_sources::complete_candidate_fixture(&pool).await;
    let parent = store.create_history_job(&history).await.unwrap().id;
    drive_to(&store, parent, 1).await;
    let selected = view(&store, parent, 0, history.sources[0].as_of).await;
    let original = request(&[selected]);
    let options = (*pool.connect_options())
        .clone()
        .options([("default_transaction_read_only", "on")]);
    let single_pool = sqlx::postgres::PgPoolOptions::new()
        .max_connections(1)
        .acquire_timeout(Timeout::from_secs(3))
        .connect_with(options)
        .await
        .unwrap();
    let single = PgStore::new(single_pool.clone());
    let before = tokio::time::timeout(
        Timeout::from_secs(10),
        single.research_candidate_day(&original, 0),
    )
    .await
    .expect("one caller-owned read-only connection required")
    .unwrap();
    assert!(before.samples.iter().any(|s| {
        s.registration_notes
            .contains(&ResearchRegistrationNote::NoMappedMembers)
    }));
    assert!(
        before
            .samples
            .iter()
            .any(|s| !s.snapshot.observation.members.is_empty())
    );
    let actual: Vec<String> =
        sqlx::query_scalar("SELECT id FROM theme_observation WHERE run_id=$1 ORDER BY id")
            .bind(history.sources[0].evidence_run_id)
            .fetch_all(&pool)
            .await
            .unwrap();
    assert_eq!(
        before
            .raw_observations
            .iter()
            .map(|r| r.id.clone())
            .collect::<Vec<_>>(),
        actual
    );
    let covered: BTreeSet<_> = before
        .samples
        .iter()
        .flat_map(|s| {
            s.snapshot
                .observation
                .source_observation_ids
                .iter()
                .cloned()
        })
        .collect();
    assert_eq!(covered, actual.into_iter().collect());
    assert_eq!(
        before.counts.covered_raw_observations,
        before.counts.raw_observations
    );
    assert_eq!(
        before.fingerprint(&original.rules).unwrap(),
        before.content_hash
    );
    drive_to(&store, parent, 2).await;
    let later = view(
        &store,
        parent,
        1,
        history.sources[1].as_of + Duration::days(1),
    )
    .await;
    let extended = request(&[later]);
    for selection in [&original, &extended] {
        let after = single.research_candidate_day(selection, 0).await.unwrap();
        assert_eq!(
            content_hash(&before).unwrap(),
            content_hash(&after).unwrap()
        );
    }
    assert!(
        single
            .research_candidate_day(&extended, 1)
            .await
            .unwrap()
            .counts
            .registered_samples
            > 0
    );
    for ordinal in [2, usize::MAX] {
        domain(
            single
                .research_candidate_day(&extended, ordinal)
                .await
                .unwrap_err(),
            "invalid_schema",
            "research_day_ordinal",
        );
    }
    single_pool.close().await;
}

#[sqlx::test(migrations = "./migrations")]
async fn research_candidates_reject_changed_raw_body_even_when_its_row_hash_is_repaired(
    pool: PgPool,
) {
    use dx::domain::{policy::content_hash, theme_result::ThemeObservation};
    let (store, history, parent) = setup(&pool).await;
    drive_to(&store, parent, 1).await;
    let request = request(&[view(&store, parent, 0, history.sources[0].as_of).await]);
    store.research_candidate_day(&request, 0).await.unwrap();
    let evidence = history.sources[0].evidence_run_id;
    let (id,original,hash):(String,serde_json::Value,String)=sqlx::query_as("SELECT id,content,content_hash FROM theme_observation WHERE run_id=$1 AND source_kind='news' ORDER BY id LIMIT 1").bind(evidence).fetch_one(&pool).await.unwrap();
    let mut changed = original.clone();
    changed["observation"]["description"] = serde_json::json!("synthetic changed after sealing");
    sqlx::query("ALTER TABLE theme_observation DISABLE TRIGGER USER")
        .execute(&pool)
        .await
        .unwrap();
    sqlx::query("UPDATE theme_observation SET content=$3 WHERE run_id=$1 AND id=$2")
        .bind(evidence)
        .bind(&id)
        .bind(&changed)
        .execute(&pool)
        .await
        .unwrap();
    domain(
        store.research_candidate_day(&request, 0).await.unwrap_err(),
        "context_conflict",
        "research_raw_hash",
    );
    let typed: ThemeObservation = serde_json::from_value(changed).unwrap();
    sqlx::query("UPDATE theme_observation SET content_hash=$3 WHERE run_id=$1 AND id=$2")
        .bind(evidence)
        .bind(&id)
        .bind(content_hash(&typed).unwrap())
        .execute(&pool)
        .await
        .unwrap();
    domain(
        store.research_candidate_day(&request, 0).await.unwrap_err(),
        "context_conflict",
        "theme_output",
    );
    sqlx::query(
        "UPDATE theme_observation SET content=$3,content_hash=$4 WHERE run_id=$1 AND id=$2",
    )
    .bind(evidence)
    .bind(&id)
    .bind(original)
    .bind(hash)
    .execute(&pool)
    .await
    .unwrap();
    store.research_candidate_day(&request, 0).await.unwrap();
    sqlx::query("UPDATE theme_observation SET content=jsonb_set(content,'{observation,description}',to_jsonb(repeat('x',9000))) WHERE run_id=$1 AND id=$2")
        .bind(evidence).bind(&id).execute(&pool).await.unwrap();
    domain(
        store.research_candidate_day(&request, 0).await.unwrap_err(),
        "capacity_exceeded",
        "observation",
    );
    sqlx::query("ALTER TABLE theme_observation ENABLE TRIGGER USER")
        .execute(&pool)
        .await
        .unwrap();
}

#[sqlx::test(migrations = "./migrations")]
async fn research_candidates_reject_missing_rows_and_snapshot_body_identity_changes(pool: PgPool) {
    let (store, history, parent) = setup(&pool).await;
    drive_to(&store, parent, 1).await;
    let request = request(&[view(&store, parent, 0, history.sources[0].as_of).await]);
    let before = store.research_candidate_day(&request, 0).await.unwrap();
    let episode = before.source.episode_run_id;
    let snapshot = &before.samples[0].snapshot;
    sqlx::query("ALTER TABLE episode_snapshot DISABLE TRIGGER ALL")
        .execute(&pool)
        .await
        .unwrap();
    sqlx::query("UPDATE episode_snapshot SET content=jsonb_set(content,'{observation,omitted_name_hints}','99') WHERE run_id=$1 AND snapshot_id=$2").bind(episode).bind(&snapshot.snapshot_id).execute(&pool).await.unwrap();
    domain(
        store.research_candidate_day(&request, 0).await.unwrap_err(),
        "context_conflict",
        "research_snapshot_body",
    );
    sqlx::query("UPDATE episode_snapshot SET content=$3 WHERE run_id=$1 AND snapshot_id=$2")
        .bind(episode)
        .bind(&snapshot.snapshot_id)
        .bind(serde_json::to_value(snapshot).unwrap())
        .execute(&pool)
        .await
        .unwrap();
    sqlx::query("UPDATE episode_snapshot SET theme_id=$3 WHERE run_id=$1 AND snapshot_id=$2")
        .bind(episode)
        .bind(&snapshot.snapshot_id)
        .bind("f".repeat(64))
        .execute(&pool)
        .await
        .unwrap();
    domain(
        store.research_candidate_day(&request, 0).await.unwrap_err(),
        "context_conflict",
        "research_snapshot_body",
    );
    sqlx::query("UPDATE episode_snapshot SET theme_id=$3 WHERE run_id=$1 AND snapshot_id=$2")
        .bind(episode)
        .bind(&snapshot.snapshot_id)
        .bind(snapshot.observation.theme_id().unwrap())
        .execute(&pool)
        .await
        .unwrap();
    let saved: serde_json::Value = sqlx::query_scalar(
        "DELETE FROM episode_snapshot s WHERE run_id=$1 AND snapshot_id=$2 RETURNING to_jsonb(s)",
    )
    .bind(episode)
    .bind(&snapshot.snapshot_id)
    .fetch_one(&pool)
    .await
    .unwrap();
    domain(
        store.research_candidate_day(&request, 0).await.unwrap_err(),
        "context_conflict",
        "research_episode_inventory",
    );
    sqlx::query("INSERT INTO episode_snapshot SELECT * FROM jsonb_populate_record(NULL::episode_snapshot,$1)").bind(saved).execute(&pool).await.unwrap();
    sqlx::query("ALTER TABLE episode_snapshot ENABLE TRIGGER ALL")
        .execute(&pool)
        .await
        .unwrap();
    let original_step: serde_json::Value =
        sqlx::query_scalar("SELECT step FROM episode_run WHERE id=$1")
            .bind(episode)
            .fetch_one(&pool)
            .await
            .unwrap();
    let mut changed_step = original_step.clone();
    changed_step["snapshots"][0]["observation"]["omitted_name_hints"] = serde_json::json!(99);
    sqlx::query("ALTER TABLE episode_run DISABLE TRIGGER USER")
        .execute(&pool)
        .await
        .unwrap();
    sqlx::query("UPDATE episode_run SET step=$2 WHERE id=$1")
        .bind(episode)
        .bind(changed_step)
        .execute(&pool)
        .await
        .unwrap();
    domain(
        store.research_candidate_day(&request, 0).await.unwrap_err(),
        "context_conflict",
        "research_episode_source",
    );
    sqlx::query("UPDATE episode_run SET step=$2 WHERE id=$1")
        .bind(episode)
        .bind(original_step)
        .execute(&pool)
        .await
        .unwrap();
    sqlx::query("ALTER TABLE episode_run ENABLE TRIGGER USER")
        .execute(&pool)
        .await
        .unwrap();
    // Deleting a raw observation must fail closed even if its referencing rows survive
    // deliberate corruption of this disposable test database.
    sqlx::query("ALTER TABLE theme_observation DISABLE TRIGGER ALL")
        .execute(&pool)
        .await
        .unwrap();
    sqlx::query("DELETE FROM theme_observation WHERE run_id=$1 AND id=$2")
        .bind(before.source.evidence_run_id)
        .bind(&before.raw_observations[0].id)
        .execute(&pool)
        .await
        .unwrap();
    domain(
        store.research_candidate_day(&request, 0).await.unwrap_err(),
        "context_conflict",
        "research_raw_inventory",
    );
}
