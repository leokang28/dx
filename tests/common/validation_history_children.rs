//! Physical declaration/request/receipt assertions over existing synthetic histories.
use super::*;
use chrono::{DateTime, Utc};
use dx::application::{
    validation_history_children::{
        ValidationHistoryChildIssue as Issue, ValidationHistoryChildren,
        prepare_validation_history_child_relations, prepare_validation_history_children,
    },
    validation_registration::ValidationRegistration,
    validation_registration_scope::ValidationRegistrationScopes,
    validation_source_history::ValidationSourceHistory,
    validation_sources::ValidationSourceSelection,
};
use serde_json::Value;

pub(crate) async fn assert_projection(
    pool: &PgPool,
    history: &ValidationSourceHistory,
    current: Option<&ValidationHistoryChildren>,
) {
    for s in history.research().sources() {
        let actual: Value =
            sqlx::query_scalar("SELECT payload FROM research_intent WHERE job_id=$1")
                .bind(s.job_id())
                .fetch_one(pool)
                .await
                .unwrap();
        assert_eq!(serde_json::to_value(s.request()).unwrap(), actual);
    }
    for s in history.comparisons().sources() {
        let actual: Value =
            sqlx::query_scalar("SELECT payload FROM comparison_intent WHERE job_id=$1")
                .bind(s.context().job_id)
                .fetch_one(pool)
                .await
                .unwrap();
        assert_eq!(serde_json::to_value(s.request()).unwrap(), actual);
    }
    let prefix = history
        .reference_visits()
        .max(current.map_or(0, |c| c.reference_visits()));
    let result =
        prepare_validation_history_child_relations(history, current, 0, prefix, &|| Ok(()))
            .unwrap();
    assert_eq!(
        result.relations().len(),
        result
            .declarations()
            .iter()
            .map(|d| d.reservations().len())
            .sum::<usize>()
    );
    for d in result.declarations() {
        let body: Value =
            sqlx::query_scalar("SELECT content FROM validation_preparation WHERE job_id=$1")
                .bind(d.protocol_id())
                .fetch_one(pool)
                .await
                .unwrap();
        for s in d.declarations() {
            let id = &body["sources"][s.source_index()]["scenario_id"];
            let scenario = body["request"]["manifest"]["scenarios"]
                .as_array()
                .unwrap()
                .iter()
                .find(|s| &s["scenario_id"] == id)
                .unwrap();
            let expected = scenario["evaluation"]
                .get("source")
                .unwrap_or(&scenario["evaluation"]["alternative"]["source"]);
            assert_eq!(serde_json::to_value(s.selection()).unwrap(), *expected);
            assert_eq!(
                s.source_index_hash(),
                body["sources"][s.source_index()]["source_index_hash"]
                    .as_str()
                    .unwrap()
            );
        }
        let rows:Vec<Value>=sqlx::query_scalar("SELECT to_jsonb(c)-'job_id' FROM validation_child_reservation c WHERE job_id=$1 ORDER BY source_ordinal,kind COLLATE \"C\"").bind(d.protocol_id()).fetch_all(pool).await.unwrap();
        assert_eq!(rows.len(), d.reservations().len());
        for c in d.reservations() {
            let row = rows
                .iter()
                .find(|r| r["source_ordinal"] == c.source_ordinal() && r["kind"] == c.kind())
                .unwrap();
            assert_eq!(row["intent_key"], c.intent_key());
            assert_eq!(row["build_fingerprint"], c.build_fingerprint());
            assert_eq!(
                serde_json::from_value::<DateTime<Utc>>(row["reserved_at"].clone()).unwrap(),
                c.reserved_at()
            );
        }
    }
    for r in result.relations() {
        let actual: Option<(Uuid, DateTime<Utc>)> =
            sqlx::query_as("SELECT id,created_at FROM m1_job WHERE kind=$1 AND intent_key=$2")
                .bind(r.kind())
                .bind(r.intent_key())
                .fetch_optional(pool)
                .await
                .unwrap();
        assert_eq!(r.job_id(), actual.map(|v| v.0));
        assert_eq!(r.registered_at(), actual.map(|v| v.1));
        assert_eq!(r.issues().contains(&Issue::NotRegistered), actual.is_none());
        assert!(!r.execution_ownership_attested());
        let first: Option<DateTime<Utc>> = if let Some((id, _)) = actual {
            sqlx::query_scalar("SELECT min(committed_at) FROM m1_committed_unit WHERE job_id=$1")
                .bind(id)
                .fetch_one(pool)
                .await
                .unwrap()
        } else {
            None
        };
        assert_eq!(r.first_result_at(), first);
    }
    let rules = dx::domain::validation_rules::ValidationRules::baseline();
    let delta = result.reference_visits() - prefix;
    assert_eq!(
        serde_json::to_value(&result).unwrap(),
        serde_json::to_value(
            prepare_validation_history_child_relations(
                history,
                current,
                0,
                rules.maximum_visits - delta,
                &|| Ok(())
            )
            .unwrap()
        )
        .unwrap()
    );
    assert_eq!(
        prepare_validation_history_child_relations(
            history,
            current,
            0,
            rules.maximum_visits - delta + 1,
            &|| Ok(())
        )
        .unwrap_err()
        .code(),
        "capacity_exceeded"
    );
    assert_eq!(
        prepare_validation_history_child_relations(
            history,
            current,
            rules.maximum_frozen_bytes - history.retained_bytes(),
            prefix,
            &|| Ok(())
        )
        .unwrap_err()
        .code(),
        "capacity_exceeded"
    );
    assert_eq!(result.source_bytes_used(), history.source_bytes_used());
    println!(
        "actual child relations: {} complete original declarations, {} actual reserved children; full stored requests, kind/intent, physical clocks and no execution authority verified",
        result.declarations().len(),
        result.relations().len()
    );
}

pub(crate) fn declarations(
    registered: &ValidationRegistration,
    scopes: &ValidationRegistrationScopes,
) -> ValidationHistoryChildren {
    prepare_validation_history_children(
        registered,
        scopes,
        0,
        scopes.reference_visits(),
        &|| Ok(()),
    )
    .unwrap()
}

pub(crate) async fn matched_and_mismatched(
    pool: PgPool,
    children: &ValidationHistoryChildren,
    scopes: &ValidationRegistrationScopes,
    job: Uuid,
) {
    use dx::application::{
        comparison_request::ComparisonRequest,
        comparison_runs::ComparisonRepository,
        research_queries::{ResearchQueryRepository, ResearchViewRequest},
        research_runs::ResearchRepository,
        validation_source_history::{
            ValidationSourceHistoryQuery, ValidationSourceHistoryRepository,
        },
    };
    let store = PgStore::for_fixtures(pool.clone());
    let (research, comparison) = match children.declarations()[0].selection() {
        ValidationSourceSelection::RegisteredRun {
            research,
            comparison,
            ..
        } => (research, comparison),
        _ => panic!("registered fixture"),
    };
    let view = store
        .research_view(&ResearchViewRequest {
            job_id: job,
            include_result: true,
            read_as_of: sqlx::query_scalar("SELECT clock_timestamp()")
                .fetch_one(&pool)
                .await
                .unwrap(),
            through_batches: None,
        })
        .await
        .unwrap();
    let request = ComparisonRequest {
        intent_key: comparison.intent_key.clone(),
        original: view.context,
        score_threshold: comparison.score_threshold.clone(),
        outcome_event: comparison.outcome_event.clone(),
        rules: comparison.rules.clone(),
        retry: comparison.retry.clone(),
    };
    let comparison_job = store.create_comparison_job(&request).await.unwrap();
    let mut wrong = research.as_ref().clone();
    wrong.intent_key = match children.declarations()[1].selection() {
        ValidationSourceSelection::RegisteredRun { research, .. } => research.intent_key.clone(),
        _ => panic!("registered fixture"),
    };
    let wrong_job = store.create_research_job(&wrong).await.unwrap();
    let one = super::comparison_body_queries::readonly(&pool).await;
    let reader = PgStore::for_fixtures(one.clone());
    let history = reader
        .validation_source_history(
            ValidationSourceHistoryQuery {
                scopes,
                reserved_bytes: children.retained_bytes(),
                previous_source_bytes: scopes.source_bytes_used(),
                previous_visits: scopes.reference_visits().max(children.reference_visits()),
                timeout_seconds: 300,
            },
            &|| Ok(()),
        )
        .await
        .unwrap();
    assert_projection(&pool, &history, Some(children)).await;
    let relations = prepare_validation_history_child_relations(
        &history,
        Some(children),
        0,
        history.reference_visits(),
        &|| Ok(()),
    )
    .unwrap();
    let matched = relations
        .relations()
        .iter()
        .find(|r| r.job_id() == Some(job))
        .unwrap();
    assert_eq!(matched.issues(), &[Issue::HoldoutNotReserved]);
    assert!(matched.first_result_at().is_some());
    let comparison = relations
        .relations()
        .iter()
        .find(|r| r.job_id() == Some(comparison_job.id))
        .unwrap();
    assert_eq!(
        comparison.issues(),
        &[Issue::HoldoutNotReserved, Issue::FirstResultUnavailable]
    );
    let wrong = relations
        .relations()
        .iter()
        .find(|r| r.job_id() == Some(wrong_job.id))
        .unwrap();
    assert!(wrong.issues().contains(&Issue::RequestMismatch));
    assert!(
        relations
            .relations()
            .iter()
            .all(|r| !r.execution_ownership_attested())
    );
    one.close().await;
    println!(
        "actual child relation transitions: pending intent, exact original research after real publication, actual comparison original reference, and same-intent changed training window distinguished; all remain without execution ownership proof"
    );
}
