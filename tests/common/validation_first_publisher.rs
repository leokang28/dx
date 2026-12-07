//! A real existing-source worker publishes between the original scan and first write.
use super::competition::{PreparedGate, query, revision, state};
use chrono::{DateTime, Utc};
use dx::{
    application::{
        error::AppError,
        m1_worker::{M1JobRepository, run_m1_worker},
        research_runs::ResearchRepository,
        theme_runs::FrozenEvidenceOnly,
        validation_first_evaluation::ValidationFirstEvaluationRepository,
        validation_first_record::ValidationFirstScan,
        validation_manifest::ValidationScenarioKind,
        validation_observation_scope::ValidationObservationKey,
        validation_protocol::ValidationProtocolRequest,
        validation_registration::{
            ValidationRegistrationRepository, ValidationRegistrationRequest,
        },
        validation_sources::ValidationSourceSelection,
    },
    domain::validation_holdout::ValidationHoldoutReason,
    infrastructure::facts::PgStore,
};
use serde_json::{Value, json};
use sqlx::PgPool;
use std::{sync::atomic::Ordering, time::Duration};
use uuid::Uuid;

pub(super) async fn exercise(
    pool: &PgPool,
    request: ValidationProtocolRequest,
    protected: &[ValidationObservationKey],
) {
    let store = PgStore::for_fixtures(pool.clone());
    let mut external = request
        .manifest
        .scenarios
        .iter()
        .find_map(|s| {
            if let ValidationScenarioKind::Main { source } = &s.evaluation
                && let ValidationSourceSelection::RegisteredRun { research, .. } = source.as_ref()
            {
                Some(research.clone())
            } else {
                None
            }
        })
        .unwrap();
    // This is an independent old publisher, not one of this parent's owned children.
    external.intent_key = format!("{}-external", request.intent_key);
    external.retry.lease_seconds = 300;
    let publisher = store.create_research_job(&external).await.unwrap().id;
    let parent = store
        .create_validation_job(
            ValidationRegistrationRequest {
                request: &request,
                reserved_bytes: 0,
                previous_source_bytes: 0,
                previous_visits: 0,
            },
            &|| Ok(()),
        )
        .await
        .unwrap()
        .job()
        .id;
    let before = revision(pool).await;
    let untouched = state(pool, parent).await;
    assert!(
        untouched
            .iter()
            .all(|rows| rows.as_array().unwrap().is_empty())
    );
    assert!(receipts(pool, publisher).await.is_empty());
    let gate = PreparedGate::new(pool).await;
    let reader = PgStore::for_fixtures(gate.pool.clone());
    let mut pending = tokio::spawn(async move {
        reader
            .validation_first_evaluation(query(parent), &|| Ok(()))
            .await
    });
    tokio::select! {
        _ = gate.reached.notified() => {},
        result = &mut pending => panic!("Start ended before publisher gate: {}", result.unwrap().map(|_| "unexpected success".to_owned()).unwrap_or_else(|e| e.code().to_owned())),
        _ = tokio::time::sleep(Duration::from_secs(300)) => panic!("publisher gate not reached"),
    }
    assert_eq!(gate.commits.load(Ordering::SeqCst), 3);
    assert_eq!(revision(pool).await, before);
    let (_sender, stop) = tokio::sync::watch::channel(false);
    run_m1_worker(&store, &FrozenEvidenceOnly, stop, true, Some(publisher))
        .await
        .unwrap();
    assert_eq!(store.m1_job(publisher).await.unwrap().state, "succeeded");
    let published = receipts(pool, publisher).await;
    assert_eq!(
        published.len(),
        2,
        "actual one-batch research and summary required"
    );
    assert_eq!(revision(pool).await, before + published.len() as i64);
    gate.release.notify_one();
    let failure = pending.await.unwrap().unwrap_err();
    assert!(
        matches!(failure, AppError::Storage { ref code, .. } if code == "40001"),
        "{failure:?}"
    );
    gate.pool.close().await;
    assert_eq!(state(pool, parent).await, untouched);
    assert_eq!(revision(pool).await, before + published.len() as i64);
    assert_eq!(receipts(pool, publisher).await, published);
    let result = store
        .validation_first_evaluation(query(parent), &|| Ok(()))
        .await
        .unwrap();
    assert_eq!(revision(pool).await, before + published.len() as i64 + 1);
    assert_eq!(
        result.record().scopes().all_test().observations(),
        protected
    );
    let ledger = result.record().ledger().content();
    let sources = ledger["sources"].as_array().unwrap();
    let matches: Vec<_> = sources
        .iter()
        .enumerate()
        .filter(|(_, s)| s["job_id"] == publisher.to_string())
        .collect();
    assert_eq!(matches.len(), 1);
    let (source_index, source) = matches[0];
    let expected: Vec<_> = published
        .iter()
        .map(|(ordinal, generation, committed_at)| {
            json!({
                "ordinal":ordinal,"generation":generation,"committed_at":committed_at
            })
        })
        .collect();
    assert_eq!(source["publications"], json!(expected));
    let uses = ledger["uses"].as_array().unwrap();
    let observed: Vec<_> = uses
        .iter()
        .enumerate()
        .filter(|(_, u)| {
            u["source_index"] == source_index
                && u["facts"]["kind"] == "published_result"
                && u["facts"]["original_stage"] == "test"
        })
        .collect();
    assert_eq!(observed.len(), published.len());
    for ((record, usage), (ordinal, _, at)) in observed.iter().zip(&published) {
        assert_eq!(usage["evidence_unit"], *ordinal);
        assert_eq!(usage["facts"]["shared_observations"], protected.len());
        assert_eq!(
            usage["observations"],
            serde_json::to_value(protected).unwrap()
        );
        assert_eq!(usage["facts"]["used_at"], json!(at));
        assert!(
            result
                .assessment()
                .rules()
                .reasons
                .contains(&ValidationHoldoutReason::PreviouslyUsed { record: *record })
        );
    }
    let ValidationFirstScan::Recorded { document, .. } = result.record().scan() else {
        panic!("actual scan required")
    };
    assert_eq!(
        document.content()["source_states"][source_index],
        "succeeded"
    );
    assert_eq!(
        document.content()["snapshot_revision"],
        before + published.len() as i64
    );
    let at: DateTime<Utc> =
        serde_json::from_value(document.content()["snapshot_read_at"].clone()).unwrap();
    assert!(published.last().unwrap().2 <= at && at <= result.record().clocks().reserved_at());
    assert_eq!(receipts(pool, publisher).await, published);
    let original_input: Value =
        sqlx::query_scalar("SELECT payload FROM research_intent WHERE job_id=$1")
            .bind(publisher)
            .fetch_one(pool)
            .await
            .unwrap();
    assert_eq!(original_input, serde_json::to_value(&external).unwrap());
    println!(
        "actual old publisher race: {} frozen Test observations, {} real receipts; stale Start40001 rolled back, retry retains complete original publications, exact overlap and both previous-use reasons",
        protected.len(),
        published.len()
    );
}

async fn receipts(pool: &PgPool, id: Uuid) -> Vec<(i32, i64, DateTime<Utc>)> {
    sqlx::query_as("SELECT ordinal,generation,committed_at FROM m1_committed_unit WHERE job_id=$1 ORDER BY ordinal")
        .bind(id).fetch_all(pool).await.unwrap()
}
