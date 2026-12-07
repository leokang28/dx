//! Synthetic sealed sources prove v1/v2 compatibility through real PostgreSQL consumers.
use super::{outcome_sources::fixture, *};
use dx::{
    application::{
        outcome_inputs::OutcomeSourceRepository,
        state_queries::{StatePageRequest, StateQueryRepository},
    },
    domain::{outcome_result::calculate_outcomes, state_rules::StateRules},
};
use tower::ServiceExt;

#[sqlx::test]
async fn history_state_versions_coexist_page_and_preserve_outcome_source_identity(pool: PgPool) {
    let (store, mut state_request, outcome_request) = fixture(&pool).await;
    let app = dx::api::router(store.clone());
    for (uri, status, version) in [
        ("/states/rules", 200, Some("m3-state-v1")),
        (
            "/states/rules?version=m3-state-v2",
            200,
            Some("m3-state-v2"),
        ),
        ("/states/rules?version=unknown", 400, None),
        ("/states/rules?unexpected=v2", 400, None),
    ] {
        let response = app
            .clone()
            .oneshot(
                axum::http::Request::builder()
                    .uri(uri)
                    .body(axum::body::Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(response.status().as_u16(), status);
        let bytes = axum::body::to_bytes(response.into_body(), 65536)
            .await
            .unwrap();
        let body: serde_json::Value = serde_json::from_slice(&bytes).unwrap();
        if let Some(version) = version {
            assert_eq!(body["rules"]["version"], version);
        } else {
            assert!(body["error"]["code"].is_string());
        }
    }
    state_request.intent_key = "synthetic-history-state-v1".into();
    state_request.rules = StateRules::baseline();
    let legacy = store.create_state_job(&state_request).await.unwrap();
    finish(&store, &FrozenEvidenceOnly, legacy.id).await;
    let legacy_run = store.state_run(legacy.id).await.unwrap();
    let legacy_result = store.state_result(legacy.id).await.unwrap();
    assert!(legacy_run.sealed);
    assert_eq!(legacy_run.rule_version, "m3-state-v1");
    assert_eq!(legacy_result.snapshots.len(), 2);
    let legacy_hash = legacy_run.content_hash.clone().unwrap();
    let legacy_snapshot_hashes: Vec<_> = legacy_result
        .snapshots
        .iter()
        .map(|snapshot| snapshot.content_hash.clone())
        .collect();

    state_request.intent_key = "synthetic-history-state-v2".into();
    state_request.rules = StateRules::history_compatible();
    let compatible = store.create_state_job(&state_request).await.unwrap();
    finish(&store, &FrozenEvidenceOnly, compatible.id).await;
    let compatible_run = store.state_run(compatible.id).await.unwrap();
    assert!(compatible_run.sealed);
    assert_eq!(compatible_run.rule_version, "m3-state-v2");
    assert_ne!(compatible_run.rule_hash, legacy_run.rule_hash);
    assert_ne!(compatible_run.content_hash, legacy_run.content_hash);
    let sealed: i64 =
        sqlx::query_scalar("SELECT count(*) FROM theme_state_run WHERE id IN ($1,$2) AND sealed")
            .bind(legacy.id)
            .bind(compatible.id)
            .fetch_one(&pool)
            .await
            .unwrap();
    assert_eq!(sealed, 2);

    let mut outcomes = Vec::new();
    for (run, duration) in [(&legacy_run, 3), (&compatible_run, 4)] {
        let rules = StateRules::registered(&run.rule_version).unwrap();
        assert_eq!(run.rule_hash, rules.content_hash().unwrap());
        let mut page_request = StatePageRequest {
            run_id: run.id,
            as_of: run.last_as_of,
            limit: 1,
            after: None,
        };
        let first = store.state_page(&page_request).await.unwrap();
        assert_eq!(first.items.len(), 1);
        assert!(first.next_cursor.is_some());
        page_request.after = first.next_cursor.clone();
        let second = store.state_page(&page_request).await.unwrap();
        assert_eq!(second.items.len(), 1);
        assert!(second.next_cursor.is_none());
        assert_eq!(
            first.content_hash,
            run.content_hash.as_ref().unwrap().as_str()
        );
        assert_eq!(second.content_hash, first.content_hash);
        assert_eq!(
            second.items[0].previous_hash.as_deref(),
            Some(first.items[0].content_hash.as_str())
        );
        for (snapshot, source) in first
            .items
            .iter()
            .chain(&second.items)
            .zip(&state_request.sources)
        {
            snapshot.validate(&rules).unwrap();
            assert_eq!(snapshot.rule_hash, run.rule_hash);
            assert_eq!(snapshot.frame.as_of, source.as_of);
            let inactive = snapshot
                .evidence
                .iter()
                .find(|evidence| evidence.state == dx::domain::state_rules::ThemeState::Inactive)
                .unwrap();
            assert_eq!(inactive.duration_required, duration);
        }

        // Select one version at a time for the same two source dates. Merely
        // freezing does not publish competing initial versions of an outcome plan.
        let mut request = outcome_request.clone();
        for source in &mut request.sources {
            source.state_run_id = Some(run.id);
        }
        let prepared = store.freeze_outcome_input(&request).await.unwrap();
        prepared.validate(&request).unwrap();
        assert_eq!(prepared.data.contexts.states.len(), 2);
        assert_eq!(prepared.data.input.plan.candidate.securities, ["000001.SZ"]);
        assert_eq!(
            prepared.data.input.plan.candidate.state_hash.as_deref(),
            Some(first.items[0].content_hash.as_str())
        );
        for (future, snapshot) in prepared
            .data
            .contexts
            .states
            .iter()
            .zip(first.items.iter().chain(&second.items))
        {
            assert_eq!(future.state_run_id, run.id);
            assert_eq!(future.snapshot.rule_hash, run.rule_hash);
            assert_eq!(future.snapshot.content_hash, snapshot.content_hash);
            assert!(future.pool.is_empty());
        }
        let result = calculate_outcomes(
            &prepared.data,
            &prepared.version,
            &request.rules,
            &mut || Ok(()),
        )
        .unwrap();
        assert_eq!(result.contexts.len(), 2);
        assert_eq!(result.returns.windows.len(), 4);
        for (frame, frozen) in result.contexts.iter().zip(&prepared.data.contexts.states) {
            let future = frame.future_state.as_ref().unwrap();
            assert_eq!(future.state_run_id, run.id);
            assert_eq!(future.snapshot.rule_hash, run.rule_hash);
            assert_eq!(future.snapshot.content_hash, frozen.snapshot.content_hash);
            assert_eq!(frame.state_pool_matches_candidate, Some(false));
        }
        outcomes.push((
            result.plan.content_hash,
            serde_json::to_value(result.returns).unwrap(),
            result.content_hash,
        ));
    }
    // Trigger-state evidence is part of the plan identity. Selecting another
    // state version changes that identity while retaining the pool and returns.
    assert_ne!(outcomes[0].0, outcomes[1].0);
    assert_eq!(outcomes[0].1, outcomes[1].1);
    assert_ne!(outcomes[0].2, outcomes[1].2);

    // Trigger bypass is confined to a transaction in this disposable test DB:
    // the registry CHECK must reject unknown versions on its own.
    let mut tx = pool.begin().await.unwrap();
    sqlx::query("ALTER TABLE theme_state_run DISABLE TRIGGER USER")
        .execute(&mut *tx)
        .await
        .unwrap();
    let error = sqlx::query("UPDATE theme_state_run SET rule_version='unknown' WHERE id=$1")
        .bind(legacy.id)
        .execute(&mut *tx)
        .await
        .unwrap_err();
    let database = error.as_database_error().unwrap();
    assert_eq!(database.code().as_deref(), Some("23514"));
    assert_eq!(
        database.constraint(),
        Some("theme_state_run_rule_version_check")
    );
    tx.rollback().await.unwrap();

    let unchanged = read_state(&store, legacy.id, legacy_run.last_as_of)
        .await
        .unwrap();
    assert_eq!(unchanged.rule_version, "m3-state-v1");
    assert_eq!(unchanged.rule_hash, legacy_run.rule_hash);
    assert_eq!(
        unchanged.content_hash.as_deref(),
        Some(legacy_hash.as_str())
    );
    let old_page = store
        .state_page(&StatePageRequest {
            run_id: legacy.id,
            as_of: legacy_run.last_as_of,
            limit: 2,
            after: None,
        })
        .await
        .unwrap();
    assert_eq!(old_page.content_hash, legacy_hash);
    assert_eq!(
        old_page
            .items
            .iter()
            .map(|snapshot| snapshot.content_hash.clone())
            .collect::<Vec<_>>(),
        legacy_snapshot_hashes
    );
    assert_eq!(
        serde_json::to_value(store.state_result(legacy.id).await.unwrap()).unwrap(),
        serde_json::to_value(legacy_result).unwrap()
    );
}
