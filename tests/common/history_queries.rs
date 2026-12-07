//! Synthetic query evidence in isolated PostgreSQL databases; no research claim.
use super::*;
use chrono::{DateTime, Duration, Utc};
use dx::{
    application::{
        error::AppError,
        history_queries::{
            HistoryCollection, HistoryPage, HistoryPageItem, HistoryPageRequest,
            HistoryQueryRepository, HistoryReadContext, HistoryView, HistoryViewRequest,
        },
        history_runs::HistoryRepository,
    },
    domain::{
        history_request::HistoryRunRequest, outcome_access::OutcomeTarget,
        outcome_measure::OutcomeStatus, outcome_returns::OutcomeWindowReturns,
    },
};
use serde::Serialize;
use std::{collections::BTreeSet, time::Duration as Timeout};

fn bytes(value: &impl Serialize) -> Vec<u8> {
    serde_json::to_vec(value).unwrap()
}

fn domain(error: AppError, code: &str, field: &str) {
    match error {
        AppError::Domain(error) => {
            assert_eq!(error.code, code);
            assert_eq!(error.field, field);
        }
        other => panic!("expected {code}/{field}, got {other:?}"),
    }
}

async fn setup(pool: &PgPool) -> (PgStore, HistoryRunRequest, Uuid) {
    let (store, _, mut request) = super::history_sources::fixture(pool).await;
    assert_eq!(request.sources.len(), 2);
    request.retry.max_attempts = 1;
    request.retry.lease_seconds = 300;
    request.validate().unwrap();
    let parent = store.create_history_job(&request).await.unwrap().id;
    (store, request, parent)
}

async fn drive_to(store: &PgStore, parent: Uuid, checkpoint: usize) {
    let (_sender, stop) = watch::channel(false);
    tokio::time::timeout(Timeout::from_secs(120), async {
        for _ in 0..512 {
            let job = store.m1_job(parent).await.unwrap();
            assert!(
                !["failed", "cancelled"].contains(&job.state.as_str()),
                "synthetic history unexpectedly terminated: {job:?}"
            );
            if job.checkpoint >= checkpoint {
                assert_eq!(job.checkpoint, checkpoint);
                return;
            }
            run_m1_worker(store, &FrozenEvidenceOnly, stop.clone(), true, Some(parent))
                .await
                .unwrap();
            // A completing heartbeat can briefly cause SKIP LOCKED. This polls
            // claimability, without retrying failures or resetting any deadline.
            tokio::time::sleep(Timeout::from_millis(2)).await;
        }
        panic!("history exceeded 512 bounded worker invocations");
    })
    .await
    .expect("two-day synthetic replay must reach the requested checkpoint");
}

fn page_request(
    context: &HistoryReadContext,
    collection: HistoryCollection,
    day_index: Option<usize>,
) -> HistoryPageRequest {
    HistoryPageRequest {
        context: context.clone(),
        collection,
        day_index,
        limit: 1,
        after: None,
    }
}

async fn pages(store: &PgStore, mut request: HistoryPageRequest) -> Vec<HistoryPage> {
    let mut seen = BTreeSet::new();
    let mut result = Vec::new();
    let mut count = 0;
    for _ in 0..1024 {
        let page = store.history_page(&request).await.unwrap();
        page.validate(&request).unwrap();
        assert_eq!(page.context, request.context);
        if let Some(first) = result.first() {
            let first: &HistoryPage = first;
            assert_eq!(page.total, first.total);
        }
        count += page.items.len();
        request.after = page.next_cursor.clone();
        result.push(page);
        match &request.after {
            None => {
                assert_eq!(count, result[0].total, "all declared rows must be exported");
                return result;
            }
            Some(cursor) => assert!(seen.insert(cursor.clone()), "cursor cycle"),
        }
    }
    panic!("fixture exceeded bounded page traversal");
}

async fn view_at(
    store: &PgStore,
    parent: Uuid,
    through: Option<usize>,
    as_of: DateTime<Utc>,
) -> HistoryView {
    store
        .history_view(&HistoryViewRequest {
            parent_id: parent,
            through_day: through,
            as_of,
        })
        .await
        .unwrap()
}

async fn assert_inventory(store: &PgStore, view: &HistoryView) {
    let day_pages = pages(
        store,
        page_request(&view.context, HistoryCollection::Days, None),
    )
    .await;
    let exported: Vec<_> = day_pages
        .iter()
        .flat_map(|page| &page.items)
        .map(|item| match item {
            HistoryPageItem::Day { index } => index.clone(),
            _ => panic!("day page returned a child result"),
        })
        .collect();
    assert_eq!(exported, view.days);
    for index in &view.days {
        let detail = store
            .history_day_detail(&view.context, index.day_index)
            .await
            .unwrap();
        detail.validate().unwrap();
        assert_eq!(detail.result.content_hash, index.content_hash);
        assert_eq!(detail.plan.content_hash, index.day_plan_hash);
        assert_eq!(content_hash(&detail.source).unwrap(), index.source_hash);
        assert_eq!(detail.source.as_of, index.as_of);
        let states = pages(
            store,
            page_request(
                &view.context,
                HistoryCollection::States,
                Some(index.day_index),
            ),
        )
        .await;
        let mut state_refs = Vec::new();
        for page in &states {
            for item in &page.items {
                let HistoryPageItem::State { reference } = item else {
                    panic!("state page kind")
                };
                assert!(reference.state_window.is_some());
                assert!(reference.receipt.snapshot_hash.is_some());
                state_refs.push(reference.as_ref());
            }
        }
        assert_eq!(bytes(&state_refs), bytes(&detail.result.states));
        assert_eq!(state_refs.len(), index.states);
        assert!(
            !state_refs.is_empty(),
            "fixture must exercise actual state lookup"
        );
        let outcomes = pages(
            store,
            page_request(
                &view.context,
                HistoryCollection::Outcomes,
                Some(index.day_index),
            ),
        )
        .await;
        let mut outcome_refs = Vec::new();
        for page in &outcomes {
            for item in &page.items {
                let HistoryPageItem::Outcome { reference, windows } = item else {
                    panic!("outcome page kind")
                };
                outcome_refs.push(reference.as_ref());
                assert_eq!(
                    windows
                        .iter()
                        .map(|w| w.window.clock.horizon)
                        .collect::<Vec<_>>(),
                    [1, 3, 5, 10]
                );
                for window in windows {
                    assert_eq!(window.result_hash, reference.receipt.result_hash);
                    assert_eq!(
                        Some(&window.plan_hash),
                        reference.receipt.plan_hash.as_ref()
                    );
                    assert_eq!(window.query_as_of, view.context.as_of);
                    assert_eq!(window.window.clock.evaluation_as_of, index.as_of);
                    assert_eq!(window.eligibility.len(), 10);
                    for target in OutcomeTarget::ALL {
                        let eligibility = window.eligibility.get(&target).unwrap();
                        assert!(!eligibility.research_eligible);
                        assert!(
                            eligibility
                                .reasons
                                .iter()
                                .any(|r| r == "exploratory_not_research_eligible")
                        );
                    }
                }
            }
        }
        assert_eq!(bytes(&outcome_refs), bytes(&detail.result.outcomes));
        assert_eq!(outcome_refs.len(), index.outcomes);
        assert!(
            !outcome_refs.is_empty(),
            "fixture must exercise actual outcome lookup"
        );
    }
}

#[sqlx::test]
async fn history_query_fixed_prefix_survives_completion_and_later_clocks(pool: PgPool) {
    let (store, request, parent) = setup(&pool).await;
    let first_at = request.sources[0].as_of;
    assert_eq!(
        store
            .history_view(&HistoryViewRequest {
                parent_id: parent,
                through_day: None,
                as_of: first_at
            })
            .await
            .unwrap_err()
            .code(),
        "not_ready"
    );
    drive_to(&store, parent, 1).await;
    let partial = view_at(&store, parent, None, first_at).await;
    assert!(partial.partial);
    assert_eq!(partial.expected_days, 2);
    assert_eq!(partial.context.through_day, 0);
    assert_eq!(partial.days.len(), 1);
    let detail = store.history_day_detail(&partial.context, 0).await.unwrap();
    let mut saved = Vec::new();
    for collection in [
        HistoryCollection::Days,
        HistoryCollection::States,
        HistoryCollection::Outcomes,
    ] {
        let query = page_request(
            &partial.context,
            collection,
            (collection != HistoryCollection::Days).then_some(0),
        );
        let original = pages(&store, query.clone()).await;
        saved.push((query, original));
    }
    assert_inventory(&store, &partial).await;
    drive_to(&store, parent, 2).await;
    assert_eq!(store.m1_job(parent).await.unwrap().state, "succeeded");
    let same = view_at(&store, parent, Some(0), first_at).await;
    assert_eq!(
        bytes(&same),
        bytes(&partial),
        "parent progress cannot rewrite a fixed prefix"
    );
    assert_eq!(
        bytes(&store.history_day_detail(&partial.context, 0).await.unwrap()),
        bytes(&detail)
    );
    for (query, original) in &saved {
        assert_eq!(bytes(&pages(&store, query.clone()).await), bytes(original));
    }
    let complete = view_at(&store, parent, None, request.sources[1].as_of).await;
    assert!(!complete.partial);
    assert_eq!(complete.days.len(), 2);
    assert_ne!(complete.context.prefix_hash, partial.context.prefix_hash);
    assert_inventory(&store, &complete).await;

    let later = view_at(&store, parent, Some(0), first_at + Duration::days(90)).await;
    assert_eq!(later.context.prefix_hash, partial.context.prefix_hash);
    let (_, original) = saved
        .iter()
        .find(|(query, _)| query.collection == HistoryCollection::Outcomes)
        .unwrap();
    let delayed = pages(
        &store,
        page_request(&later.context, HistoryCollection::Outcomes, Some(0)),
    )
    .await;
    assert_eq!(delayed[0].total, original[0].total);
    let mut pending = 0;
    for (before, after) in original
        .iter()
        .flat_map(|page| &page.items)
        .zip(delayed.iter().flat_map(|page| &page.items))
    {
        let (
            HistoryPageItem::Outcome {
                reference: a,
                windows: old,
            },
            HistoryPageItem::Outcome {
                reference: b,
                windows: new,
            },
        ) = (before, after)
        else {
            panic!("outcome pages")
        };
        assert_eq!(bytes(a), bytes(b));
        assert_eq!(old.len(), 4);
        assert_eq!(new.len(), old.len());
        for (old, new) in old.iter().zip(new) {
            assert_eq!(
                bytes(&old.window),
                bytes(&new.window),
                "query time cannot mature or refill sealed metrics"
            );
            for target in OutcomeTarget::ALL {
                let measure = target.measure(&old.window);
                if matches!(
                    measure.status,
                    OutcomeStatus::Pending | OutcomeStatus::AnchorPending
                ) {
                    pending += 1;
                    assert!(target.measure(&new.window).value.is_none());
                    assert!(!new.eligibility[&target].temporal_eligible);
                }
            }
        }
    }
    assert!(
        pending > 0,
        "late-clock check must exercise a genuinely pending label"
    );
}

#[sqlx::test]
async fn history_query_rejects_mixed_context_cursor_bounds_and_missing_coordinates(pool: PgPool) {
    let (store, request, parent) = setup(&pool).await;
    drive_to(&store, parent, 2).await;
    let view = view_at(&store, parent, None, request.sources[1].as_of).await;
    let base = page_request(&view.context, HistoryCollection::Days, None);
    let cursor = store
        .history_page(&base)
        .await
        .unwrap()
        .next_cursor
        .unwrap();
    let mut continued = base.clone();
    continued.after = Some(cursor.clone());
    assert_eq!(store.history_page(&continued).await.unwrap().items.len(), 1);
    for field in [
        "input_hash",
        "prefix_hash",
        "history",
        "episode",
        "state",
        "outcome",
    ] {
        let mut bad = continued.clone();
        let hash = match field {
            "input_hash" => &mut bad.context.input_hash,
            "prefix_hash" => &mut bad.context.prefix_hash,
            "history" => &mut bad.context.rule_hashes.history,
            "episode" => &mut bad.context.rule_hashes.episode,
            "state" => &mut bad.context.rule_hashes.state,
            "outcome" => &mut bad.context.rule_hashes.outcome,
            _ => unreachable!(),
        };
        *hash = if hash.starts_with('a') {
            "b".repeat(64)
        } else {
            "a".repeat(64)
        };
        domain(
            store.history_page(&bad).await.unwrap_err(),
            "context_conflict",
            "history_query_context",
        );
    }
    let mut changed_clock = continued.clone();
    changed_clock.context.as_of += Duration::seconds(1);
    domain(
        store.history_page(&changed_clock).await.unwrap_err(),
        "context_conflict",
        "history_cursor_context",
    );
    let mut changed_limit = continued.clone();
    changed_limit.limit = 2;
    domain(
        store.history_page(&changed_limit).await.unwrap_err(),
        "context_conflict",
        "history_cursor_context",
    );
    let partial = view_at(&store, parent, Some(0), view.context.as_of).await;
    let mut changed_prefix = continued.clone();
    changed_prefix.context = partial.context;
    domain(
        store.history_page(&changed_prefix).await.unwrap_err(),
        "context_conflict",
        "history_cursor_context",
    );
    let state = page_request(&view.context, HistoryCollection::States, Some(0));
    let state_cursor = state.next_cursor(0).unwrap();
    for (collection, day) in [
        (HistoryCollection::States, 1),
        (HistoryCollection::Outcomes, 0),
    ] {
        let mut wrong_collection = page_request(&view.context, collection, Some(day));
        wrong_collection.after = Some(state_cursor.clone());
        domain(
            store.history_page(&wrong_collection).await.unwrap_err(),
            "context_conflict",
            "history_cursor_context",
        );
    }
    let mut wrong_position: serde_json::Value = serde_json::from_str(&cursor).unwrap();
    wrong_position["ordinal"] = serde_json::json!(2);
    let mut outside = continued.clone();
    outside.after = Some(serde_json::to_string(&wrong_position).unwrap());
    domain(
        store.history_page(&outside).await.unwrap_err(),
        "context_conflict",
        "history_cursor_context",
    );
    for invalid_cursor in ["{".to_owned(), "x".repeat(4097)] {
        let mut invalid = continued.clone();
        invalid.after = Some(invalid_cursor);
        assert_eq!(
            store.history_page(&invalid).await.unwrap_err().code(),
            "invalid_schema"
        );
    }
    for collection in [
        HistoryCollection::Days,
        HistoryCollection::States,
        HistoryCollection::Outcomes,
    ] {
        let mut invalid = page_request(
            &view.context,
            collection,
            (collection != HistoryCollection::Days).then_some(0),
        );
        invalid.limit = if collection == HistoryCollection::Days {
            64
        } else {
            129
        };
        assert_eq!(
            store.history_page(&invalid).await.unwrap_err().code(),
            "invalid_schema"
        );
        invalid.limit = 0;
        assert_eq!(
            store.history_page(&invalid).await.unwrap_err().code(),
            "invalid_schema"
        );
    }
    let unknown = Uuid::new_v4();
    assert_eq!(
        store
            .history_view(&HistoryViewRequest {
                parent_id: unknown,
                through_day: None,
                as_of: view.context.as_of
            })
            .await
            .unwrap_err()
            .code(),
        "not_found"
    );
    let mut wrong_parent = continued.clone();
    wrong_parent.context.parent_id = unknown;
    assert_eq!(
        store.history_page(&wrong_parent).await.unwrap_err().code(),
        "not_found"
    );
    assert_eq!(
        store
            .history_view(&HistoryViewRequest {
                parent_id: parent,
                through_day: Some(2),
                as_of: view.context.as_of
            })
            .await
            .unwrap_err()
            .code(),
        "not_ready"
    );
    assert_eq!(
        store
            .history_view(&HistoryViewRequest {
                parent_id: parent,
                through_day: Some(usize::MAX),
                as_of: view.context.as_of
            })
            .await
            .unwrap_err()
            .code(),
        "invalid_schema"
    );
    for day in [2, usize::MAX] {
        domain(
            store
                .history_day_detail(&view.context, day)
                .await
                .unwrap_err(),
            "context_conflict",
            "history_day_index",
        );
        let invalid = page_request(&view.context, HistoryCollection::States, Some(day));
        assert_eq!(
            store.history_page(&invalid).await.unwrap_err().code(),
            "invalid_schema"
        );
    }
    assert_eq!(
        store
            .history_view(&HistoryViewRequest {
                parent_id: parent,
                through_day: Some(1),
                as_of: request.sources[1].as_of - Duration::microseconds(1)
            })
            .await
            .unwrap_err()
            .code(),
        "context_conflict"
    );
}

async fn overwrite_window(pool: &PgPool, run: Uuid, content: &serde_json::Value, hash: &str) {
    // Corruption is deliberately injected only into this synthetic sqlx database.
    // Production immutability and hash checks remain enabled and unchanged.
    let mut tx = pool.begin().await.unwrap();
    sqlx::query("ALTER TABLE theme_outcome_window DISABLE TRIGGER USER")
        .execute(&mut *tx)
        .await
        .unwrap();
    assert_eq!(sqlx::query("UPDATE theme_outcome_window SET content=$2,content_hash=$3 WHERE run_id=$1 AND ordinal=0").bind(run).bind(content).bind(hash).execute(&mut *tx).await.unwrap().rows_affected(), 1);
    sqlx::query("SET CONSTRAINTS ALL IMMEDIATE")
        .execute(&mut *tx)
        .await
        .unwrap();
    sqlx::query("ALTER TABLE theme_outcome_window ENABLE TRIGGER USER")
        .execute(&mut *tx)
        .await
        .unwrap();
    tx.commit().await.unwrap();
}

#[sqlx::test]
async fn history_query_single_connection_rejects_rehashed_window_and_missing_published_rows(
    pool: PgPool,
) {
    let (store, request, parent) = setup(&pool).await;
    drive_to(&store, parent, 2).await;
    let options = (*pool.connect_options()).clone();
    drop(store);
    pool.close().await;
    let single = sqlx::postgres::PgPoolOptions::new()
        .max_connections(1)
        .acquire_timeout(Timeout::from_secs(2))
        .connect_with(options)
        .await
        .unwrap();
    let store = PgStore::new(single.clone());
    let view = tokio::time::timeout(Timeout::from_secs(15), async {
        let view = view_at(&store, parent, None, request.sources[1].as_of).await;
        assert_inventory(&store, &view).await;
        view
    })
    .await
    .expect(
        "view/page/detail must not acquire another pool connection while holding a transaction",
    );
    let query = page_request(&view.context, HistoryCollection::Outcomes, Some(0));
    let page = store.history_page(&query).await.unwrap();
    let HistoryPageItem::Outcome { reference, .. } = &page.items[0] else {
        panic!("outcome fixture")
    };
    let run = reference.receipt.child_id;
    let (original, hash): (serde_json::Value, String) = sqlx::query_as(
        "SELECT content,content_hash FROM theme_outcome_window WHERE run_id=$1 AND ordinal=0",
    )
    .bind(run)
    .fetch_one(&single)
    .await
    .unwrap();
    let sealed: serde_json::Value =
        sqlx::query_scalar("SELECT result FROM theme_outcome_run WHERE id=$1")
            .bind(run)
            .fetch_one(&single)
            .await
            .unwrap();
    let mut changed: OutcomeWindowReturns = serde_json::from_value(original.clone()).unwrap();
    changed
        .total_return
        .endpoint_return
        .reasons
        .push("synthetic_rehashed_window_corruption".into());
    let changed_hash = content_hash(&changed).unwrap();
    assert_ne!(changed_hash, hash);
    overwrite_window(
        &single,
        run,
        &serde_json::to_value(changed).unwrap(),
        &changed_hash,
    )
    .await;
    assert_eq!(
        sqlx::query_scalar::<_, serde_json::Value>(
            "SELECT result FROM theme_outcome_run WHERE id=$1"
        )
        .bind(run)
        .fetch_one(&single)
        .await
        .unwrap(),
        sealed
    );
    assert_eq!(
        store.history_page(&query).await.unwrap_err().code(),
        "context_conflict",
        "a self-consistent window cannot replace the version in the sealed result"
    );
    overwrite_window(&single, run, &original, &hash).await;
    assert_eq!(
        bytes(&store.history_page(&query).await.unwrap()),
        bytes(&page)
    );

    let mut tx = single.begin().await.unwrap();
    sqlx::query("ALTER TABLE theme_outcome_window DISABLE TRIGGER USER")
        .execute(&mut *tx)
        .await
        .unwrap();
    assert_eq!(
        sqlx::query("DELETE FROM theme_outcome_window WHERE run_id=$1 AND ordinal=3")
            .bind(run)
            .execute(&mut *tx)
            .await
            .unwrap()
            .rows_affected(),
        1
    );
    sqlx::query("SET CONSTRAINTS ALL IMMEDIATE")
        .execute(&mut *tx)
        .await
        .unwrap();
    sqlx::query("ALTER TABLE theme_outcome_window ENABLE TRIGGER USER")
        .execute(&mut *tx)
        .await
        .unwrap();
    tx.commit().await.unwrap();
    domain(
        store.history_page(&query).await.unwrap_err(),
        "context_conflict",
        "history_outcome_window_inventory",
    );
    let mut tx = single.begin().await.unwrap();
    sqlx::query("ALTER TABLE theme_history_day DISABLE TRIGGER USER")
        .execute(&mut *tx)
        .await
        .unwrap();
    assert_eq!(
        sqlx::query("DELETE FROM theme_history_day WHERE parent_id=$1 AND day_index=0")
            .bind(parent)
            .execute(&mut *tx)
            .await
            .unwrap()
            .rows_affected(),
        1
    );
    sqlx::query("SET CONSTRAINTS ALL IMMEDIATE")
        .execute(&mut *tx)
        .await
        .unwrap();
    sqlx::query("ALTER TABLE theme_history_day ENABLE TRIGGER USER")
        .execute(&mut *tx)
        .await
        .unwrap();
    tx.commit().await.unwrap();
    domain(
        store
            .history_view(&HistoryViewRequest {
                parent_id: parent,
                through_day: Some(1),
                as_of: view.context.as_of,
            })
            .await
            .unwrap_err(),
        "context_conflict",
        "history_query_inventory",
    );
    single.close().await;
}
