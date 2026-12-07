//! Actual SQL sources from explicitly synthetic M0-M3 products.
use super::{
    research_sources::{domain, drive_to, request, setup, view},
    *,
};
use dx::{
    application::{
        research_inputs::ResearchSourceRepository,
        research_state_episodes::verify_episode_projection,
    },
    domain::{episode_inputs::EpisodeCoverageStatus, policy::content_hash},
};
use std::collections::BTreeMap;

#[sqlx::test(migrations = "./migrations")]
async fn research_state_episodes_complete_discovery_repeats_without_live_sources(pool: PgPool) {
    let (store, history, parent) = setup(&pool).await;
    drive_to(&store, parent, 2).await;
    let req = request(&[view(&store, parent, 1, history.sources[1].as_of).await]);
    let inventory = store.research_state_inventory(&req, 1).await.unwrap();
    let options = (*pool.connect_options())
        .clone()
        .options([("default_transaction_read_only", "on")]);
    let single_pool = sqlx::postgres::PgPoolOptions::new()
        .max_connections(1)
        .acquire_timeout(std::time::Duration::from_secs(3))
        .connect_with(options)
        .await
        .unwrap();
    let single = PgStore::new(single_pool.clone());
    let value = single.research_state_episode_inputs(&req, 1).await.unwrap();
    assert_eq!(value.inventory.content_hash, inventory.content_hash);
    assert_eq!(value.episodes.len(), 2);
    assert_eq!(value.inventory.selected_pool_rows, 0);
    assert!(
        value
            .inventory
            .runs
            .iter()
            .flat_map(|r| &r.input.input.days)
            .any(|d| !d.discovery.is_empty())
    );
    assert!(
        value
            .inventory
            .runs
            .iter()
            .all(|r| r.input.input.pool.is_empty())
    );
    assert!(
        serde_json::to_value(&value)
            .unwrap()
            .get("capability")
            .is_none()
    );
    sqlx::query("DROP TABLE stock_daily,news_article")
        .execute(&pool)
        .await
        .unwrap();
    let repeated = single.research_state_episode_inputs(&req, 1).await.unwrap();
    assert_eq!(
        serde_json::to_vec(&value).unwrap(),
        serde_json::to_vec(&repeated).unwrap()
    );
    single_pool.close().await;
}

#[sqlx::test(migrations = "./migrations")]
async fn research_state_episodes_prior_anchor_stays_on_actual_branch_and_partial_absence_is_unknown(
    pool: PgPool,
) {
    let (store, req) = super::research_state_market::with_prior(&pool, true).await;
    let value = store.research_state_episode_inputs(&req, 0).await.unwrap();
    let sources: BTreeMap<_, _> = value.episodes.into_iter().map(|s| (s.id, s)).collect();
    let run = value
        .inventory
        .runs
        .iter()
        .find(|r| !r.input.input.pool.is_empty())
        .unwrap();
    assert_eq!(run.input.input.pool[0].security_id, "000999.SZ");
    assert!(run.input.input.days[0].discovery.is_empty());
    let origins = verify_episode_projection(run, &sources).unwrap();
    assert_ne!(
        origins.anchor.run_id,
        run.input.input.days[0].episode_run_id
    );
    assert!(sources[&origins.anchor.run_id].context.as_of < run.input.input.days[0].as_of);
    // An equal canonical snapshot in a different physical run cannot replace the anchor.
    let mut duplicate = store.episode_request(origins.anchor.run_id).await.unwrap();
    duplicate.intent_key = "synthetic-state-episode-unrelated-copy".into();
    let copy = store.create_episode_job(&duplicate).await.unwrap();
    finish(&store, &FrozenEvidenceOnly, copy.id).await;
    assert!(
        store
            .episode_step(copy.id)
            .await
            .unwrap()
            .snapshots
            .iter()
            .any(|s| s.snapshot_id == origins.anchor.snapshot_id)
    );
    assert_eq!(
        store
            .research_state_episode_inputs(&req, 0)
            .await
            .unwrap()
            .content_hash,
        value.content_hash
    );
    assert!(!sources.contains_key(&copy.id));
    // Exercise the original three-valued projection using explicit synthetic alternatives;
    // this pure check alone does not grant those altered inputs physical-source proof.
    assert_eq!(run.input.input.days[0].candidate, Some(false));
    let mut partial = run.clone();
    let mut partial_sources = sources.clone();
    partial_sources
        .get_mut(&run.input.input.days[0].episode_run_id)
        .unwrap()
        .coverage
        .news = EpisodeCoverageStatus::Partial;
    assert!(verify_episode_projection(&partial, &partial_sources).is_err());
    partial.input.input.days[0].candidate = None;
    partial.input.input.days[0].discovery_complete = false;
    verify_episode_projection(&partial, &partial_sources).unwrap();
    let original_pool = content_hash(&partial.input.input.pool).unwrap();
    assert_eq!(original_pool, content_hash(&run.input.input.pool).unwrap());
    partial_sources.remove(&origins.anchor.run_id);
    assert_eq!(
        verify_episode_projection(&partial, &partial_sources)
            .unwrap_err()
            .field,
        "research_state_episode_anchor"
    );
}

#[sqlx::test(migrations = "./migrations")]
async fn research_state_episodes_reject_locally_rehashed_original_input(pool: PgPool) {
    let (store, history, parent) = setup(&pool).await;
    drive_to(&store, parent, 1).await;
    let req = request(&[view(&store, parent, 0, history.sources[0].as_of).await]);
    let value = store.research_state_episode_inputs(&req, 0).await.unwrap();
    let id = value.episodes[0].id;
    let mut input = store.episode_input(id).await.unwrap();
    input.coverage.news = if input.coverage.news == EpisodeCoverageStatus::Complete {
        EpisodeCoverageStatus::Partial
    } else {
        EpisodeCoverageStatus::Complete
    };
    let hash = input.content_hash().unwrap();
    sqlx::raw_sql("ALTER TABLE episode_intent DISABLE TRIGGER USER; ALTER TABLE episode_run DISABLE TRIGGER USER")
        .execute(&pool).await.unwrap();
    sqlx::query("UPDATE episode_intent SET frozen_input=$2,input_hash=$3 WHERE job_id=$1")
        .bind(id)
        .bind(serde_json::to_value(input).unwrap())
        .bind(&hash)
        .execute(&pool)
        .await
        .unwrap();
    sqlx::query("UPDATE episode_run SET input_hash=$2 WHERE id=$1")
        .bind(id)
        .bind(hash)
        .execute(&pool)
        .await
        .unwrap();
    // Headers remain locally coherent; the original complete step still binds the original input.
    domain(
        store
            .research_state_episode_inputs(&req, 0)
            .await
            .unwrap_err(),
        "context_conflict",
        "research_state_episode_input",
    );
}

#[sqlx::test(migrations = "./migrations")]
async fn research_state_episodes_reject_locally_rehashed_physical_anchor(pool: PgPool) {
    let (store, req) = super::research_state_market::with_prior(&pool, true).await;
    let value = store.research_state_episode_inputs(&req, 0).await.unwrap();
    let sources: BTreeMap<_, _> = value.episodes.into_iter().map(|s| (s.id, s)).collect();
    let run = value
        .inventory
        .runs
        .iter()
        .find(|r| !r.input.input.pool.is_empty())
        .unwrap();
    let anchor = verify_episode_projection(run, &sources).unwrap().anchor;
    let mut snapshot = sources[&anchor.run_id]
        .snapshots
        .iter()
        .find(|s| s.snapshot_id == anchor.snapshot_id)
        .unwrap()
        .clone();
    snapshot.observation.omitted_name_hints += 1;
    sqlx::query("ALTER TABLE episode_snapshot DISABLE TRIGGER USER")
        .execute(&pool)
        .await
        .unwrap();
    sqlx::query(
        "UPDATE episode_snapshot SET content=$3,content_hash=$4 WHERE run_id=$1 AND snapshot_id=$2",
    )
    .bind(anchor.run_id)
    .bind(anchor.snapshot_id)
    .bind(serde_json::to_value(&snapshot).unwrap())
    .bind(content_hash(&snapshot).unwrap())
    .execute(&pool)
    .await
    .unwrap();
    domain(
        store
            .research_state_episode_inputs(&req, 0)
            .await
            .unwrap_err(),
        "context_conflict",
        "research_snapshot_hash",
    );
}
