//! Synthetic original member graphs through actual PostgreSQL publication and receipts.
use super::{
    comparison_link_sources::register,
    comparison_samples::request,
    research_members::{Selection, fixture},
    research_registration::old_products,
    *,
};
use dx::{
    application::{
        comparison_member_sources::{ComparisonMemberDay, ComparisonMemberRepository},
        research_queries::ResearchView,
        research_runs::ResearchRepository,
    },
    domain::{
        comparison_features::ComparisonFeatureValue, member_state::MemberState,
        research_capabilities::ResearchFeatureFamily,
    },
};

async fn registered(pool: &PgPool, selection: Selection, wide: bool) -> (PgStore, ResearchView) {
    let pool = pool.clone();
    // Keep the nested M0-M3 fixture poll separate from the multi-reader assertions.
    let (store, original) = tokio::spawn(async move { fixture(&pool, selection, wide).await })
        .await
        .unwrap();
    let view = register(&store, &original).await;
    (store, view)
}

async fn original_contract(store: &PgStore, view: &ResearchView, day: &ComparisonMemberDay) {
    let registration = store
        .research_registration(view.context.job_id)
        .await
        .unwrap();
    let source = &registration.prepared.source;
    assert_eq!(day.original(), &view.context);
    assert_eq!(day.ordinal(), 0);
    assert_eq!(
        day.candidate_day_hash(),
        source.candidates[0].original_content_hash
    );
    assert_eq!(day.candidates().len(), source.candidates[0].samples.len());
    assert_eq!(
        day.material().evidence.content_hash,
        source.capabilities.days[0].evidence_hashes[&ResearchFeatureFamily::ValidatedMembers]
    );
    assert_eq!(day.proofs().len(), day.material().inventory.runs.len());
    for run in &day.material().inventory.runs {
        let reference = &day.sources()[&day.source_by_run()[&run.run.id]];
        assert_eq!(reference.root_hash, run.run.prepared_hash);
        assert_eq!(
            reference.content_hash,
            day.proofs()[&run.run.id].material_hash()
        );
        assert_eq!(reference.source_as_of, run.run.context.as_of);
        if let Some(parent) = run.run.previous_member_run_id {
            assert!(
                reference.received_at >= day.sources()[&day.source_by_run()[&parent]].received_at
            );
        }
    }
    for candidate in day.candidates() {
        let result = day.features(&candidate.sample_id).unwrap();
        assert_eq!(
            result.original_observation_members,
            candidate.observation.members.len()
        );
        assert_eq!(result.cells.len(), day.schema().definitions().len());
        assert_eq!(
            day.feature_input(&candidate.sample_id).unwrap().sample_id,
            candidate.sample_id
        );
        let selected = day.material().inventory.runs.iter().find(|r| {
            day.material().inventory.selected_runs.contains(&r.run.id)
                && r.run.frozen_context.origin == candidate.observation.origin
        });
        assert_eq!(
            result.selected.as_ref().map(|a| a.run_id),
            selected.map(|r| r.run.id)
        );
        if let Some(selected) = selected {
            assert_eq!(result.counts.original_pool, selected.rows.members.len());
        }
    }
}

#[sqlx::test(migrations = "./migrations")]
async fn comparison_member_sources_actual_parent_complete_receipts_and_readonly_repeat(
    pool: PgPool,
) {
    let (_store, original) = registered(&pool, Selection::CorePredecessor, false).await;
    let req = request(&original);
    let before = old_products(&pool).await;
    let single = sqlx::postgres::PgPoolOptions::new()
        .max_connections(1)
        .acquire_timeout(std::time::Duration::from_secs(3))
        .connect_with(
            (*pool.connect_options())
                .clone()
                .options([("default_transaction_read_only", "on")]),
        )
        .await
        .unwrap();
    let reader = PgStore::new(single.clone());
    let day = reader.comparison_member_day(&req, 0).await.unwrap();
    original_contract(&reader, &original, &day).await;
    assert_eq!(day.proofs().len(), 2);
    assert_eq!(
        day.material().evidence.counts.complete_confirmed_members,
        Some(1)
    );
    assert_eq!(day.schema().definitions().len(), 1);
    let mut later_news = false;
    for receipt in &day.material().receipts {
        let latest: chrono::DateTime<chrono::Utc> = sqlx::query_scalar(
            "SELECT max((metadata->>'first_read_at')::timestamptz) FROM direct_input_unit WHERE manifest_id=$1")
            .bind(receipt.manifest_id).fetch_one(&pool).await.unwrap();
        assert_eq!(receipt.latest_received_at, latest);
        if let Some(report) = day
            .material()
            .reports
            .iter()
            .find(|r| r.report.id == receipt.report_id)
        {
            later_news |= receipt.latest_received_at > report.latest_received_at;
        }
        for run in &day.material().inventory.runs {
            if [run.run.freeze_report_id, run.run.evaluation_report_id].contains(&receipt.report_id)
            {
                assert!(day.sources()[&day.source_by_run()[&run.run.id]].received_at >= latest);
            }
        }
    }
    assert!(
        later_news,
        "market-only receipt must not conceal the later news unit"
    );
    for statement in ["DROP TABLE stock_daily", "DROP TABLE news_article"] {
        sqlx::query(statement).execute(&pool).await.unwrap();
    }
    assert_eq!(
        day.content_hash(),
        reader
            .comparison_member_day(&req, 0)
            .await
            .unwrap()
            .content_hash()
    );
    assert_eq!(before, old_products(&pool).await);
    assert!(reader.comparison_member_day(&req, 1).await.is_err());
    assert!(day.features("not-an-original-sample").is_err());
    single.close().await;
}

#[sqlx::test(migrations = "./migrations")]
async fn comparison_member_sources_partial_core_keeps_full_pool_and_unknown_value(pool: PgPool) {
    let (store, original) = registered(&pool, Selection::PartialCore, false).await;
    let day = store
        .comparison_member_day(&request(&original), 0)
        .await
        .unwrap();
    original_contract(&store, &original, &day).await;
    assert_eq!(day.schema().definitions().len(), 1);
    let values: Vec<_> = day
        .candidates()
        .iter()
        .map(|c| day.features(&c.sample_id).unwrap())
        .filter(|v| v.selected.is_some())
        .collect();
    assert_eq!(values.len(), 1);
    let value = &values[0];
    assert_eq!(value.counts.original_pool, 2);
    assert_eq!(value.counts.independently_confirmed, 1);
    assert_eq!(value.counts.unknown, 1);
    assert_eq!(value.coverage.expected, Some(2));
    assert_eq!(value.coverage.covered, 1);
    assert!(
        matches!(&value.cells[0].value, ComparisonFeatureValue::Missing { reason }
        if reason == "original_member_independence_incomplete")
    );
    super::validation_attribution_candidates::assert_partial_member_publication(
        &pool, &store, &original, &day,
    )
    .await;
}

#[sqlx::test(migrations = "./migrations")]
async fn comparison_member_sources_complete_core_produces_observed_fraction_from_actual_facts(
    pool: PgPool,
) {
    let (store, original) = registered(&pool, Selection::Core, false).await;
    let day = store
        .comparison_member_day(&request(&original), 0)
        .await
        .unwrap();
    original_contract(&store, &original, &day).await;
    assert_eq!(day.schema().definitions().len(), 1);
    let values: Vec<_> = day
        .candidates()
        .iter()
        .map(|c| day.features(&c.sample_id).unwrap())
        .filter(|v| v.selected.is_some())
        .collect();
    assert_eq!(values.len(), 1);
    let value = &values[0];
    assert_eq!(value.counts.original_pool, 1);
    assert_eq!(value.counts.independently_confirmed, 1);
    assert_eq!(value.counts.unknown, 0);
    assert!(
        matches!(&value.cells[0].value, ComparisonFeatureValue::Observed { value } if value == "1")
    );
}

#[sqlx::test(migrations = "./migrations")]
async fn comparison_member_sources_cross_page_bootstrap_retains_every_member_without_optional_column(
    pool: PgPool,
) {
    let (store, original) = registered(&pool, Selection::Group, true).await;
    let req = request(&original);
    let day = store.comparison_member_day(&req, 0).await.unwrap();
    original_contract(&store, &original, &day).await;
    assert!(day.schema().definitions().is_empty());
    let run = &day.material().inventory.runs[0];
    assert_eq!(run.rows.members.len(), 158);
    let physical: Vec<(String, String)> = sqlx::query_as(
        "SELECT security_id,content_hash FROM theme_member_result WHERE run_id=$1 ORDER BY security_id")
        .bind(run.run.id).fetch_all(&pool).await.unwrap();
    assert_eq!(
        physical,
        run.rows
            .members
            .iter()
            .map(|m| (m.security_id.clone(), content_hash(m).unwrap()))
            .collect::<Vec<_>>()
    );
    let selected = day
        .candidates()
        .iter()
        .map(|c| day.features(&c.sample_id).unwrap())
        .find(|v| v.selected.is_some())
        .unwrap();
    assert_eq!(selected.counts.original_pool, 158);
    assert_eq!(selected.counts.unknown, 158);
    assert_eq!(selected.counts.independently_confirmed, 0);
    assert!(selected.cells.is_empty());
    assert_eq!(
        day.content_hash(),
        store
            .comparison_member_day(&req, 0)
            .await
            .unwrap()
            .content_hash()
    );
}

#[sqlx::test(migrations = "./migrations")]
async fn comparison_member_sources_no_selection_has_no_fake_zero(pool: PgPool) {
    let (store, original) = registered(&pool, Selection::None, false).await;
    let day = store
        .comparison_member_day(&request(&original), 0)
        .await
        .unwrap();
    original_contract(&store, &original, &day).await;
    assert!(day.proofs().is_empty() && day.sources().is_empty());
    assert!(day.schema().definitions().is_empty());
    assert!(!day.candidates().is_empty());
    for c in day.candidates() {
        let value = day.features(&c.sample_id).unwrap();
        assert!(value.selected.is_none() && value.cells.is_empty());
        assert_eq!(value.coverage.expected, None);
    }
}

#[sqlx::test(migrations = "./migrations")]
async fn comparison_member_sources_explicit_empty_pool_keeps_selection_without_fraction(
    pool: PgPool,
) {
    let (store, original) = registered(&pool, Selection::Unmapped, false).await;
    let day = store
        .comparison_member_day(&request(&original), 0)
        .await
        .unwrap();
    original_contract(&store, &original, &day).await;
    assert_eq!(day.proofs().len(), 1);
    assert_eq!(day.material().evidence.counts.selected_pool_rows, 0);
    assert!(day.schema().definitions().is_empty());
    let selected = day
        .candidates()
        .iter()
        .map(|c| day.features(&c.sample_id).unwrap())
        .find(|v| v.selected.is_some())
        .unwrap();
    assert_eq!(selected.counts.original_pool, 0);
    assert_eq!(selected.coverage.expected, Some(0));
    assert!(selected.cells.is_empty());
}

#[sqlx::test(migrations = "./migrations")]
async fn comparison_member_sources_missing_market_retains_unknown_security(pool: PgPool) {
    let (store, original) = registered(&pool, Selection::MissingSecurity, false).await;
    let day = store
        .comparison_member_day(&request(&original), 0)
        .await
        .unwrap();
    original_contract(&store, &original, &day).await;
    assert!(
        day.material()
            .reports
            .iter()
            .all(|r| r.missing_securities == ["000999.SZ"])
    );
    assert_eq!(day.material().evidence.counts.selected_pool_rows, 1);
    assert_eq!(day.material().evidence.counts.complete_response_trials, 0);
    assert!(
        day.material().evidence.proofs[0].members[0]
            .independent_response_passed
            .is_none()
    );
}

#[sqlx::test(migrations = "./migrations")]
async fn comparison_member_sources_old_build_and_original_statistics_are_unchanged(pool: PgPool) {
    let (store, original) = registered(&pool, Selection::OlderBuild, false).await;
    let req = request(&original);
    let before = old_products(&pool).await;
    let day = store.comparison_member_day(&req, 0).await.unwrap();
    original_contract(&store, &original, &day).await;
    assert_eq!(
        day.material().inventory.runs[0].build_fingerprint,
        "b".repeat(64)
    );
    assert_ne!(
        day.material().inventory.runs[0].build_fingerprint,
        dx::BUILD_FINGERPRINT
    );
    assert_eq!(
        day.content_hash(),
        store
            .comparison_member_day(&req, 0)
            .await
            .unwrap()
            .content_hash()
    );
    assert_eq!(before, old_products(&pool).await);
}

#[sqlx::test(migrations = "./migrations")]
async fn comparison_member_sources_reject_local_rehash_missing_parent_and_receipt_changes(
    pool: PgPool,
) {
    let (store, original) = registered(&pool, Selection::CorePredecessor, false).await;
    let req = request(&original);
    let day = store.comparison_member_day(&req, 0).await.unwrap();
    let run = day
        .material()
        .inventory
        .runs
        .iter()
        .find(|r| day.material().inventory.selected_runs.contains(&r.run.id))
        .unwrap();
    let row = &run.rows.members[0];
    let mut changed: MemberState = row.clone();
    changed.confirmations.clear();
    sqlx::query("ALTER TABLE theme_member_result DISABLE TRIGGER USER")
        .execute(&pool)
        .await
        .unwrap();
    sqlx::query("UPDATE theme_member_result SET content=$3,content_hash=$4 WHERE run_id=$1 AND security_id=$2")
        .bind(run.run.id).bind(&row.security_id).bind(serde_json::to_value(&changed).unwrap())
        .bind(content_hash(&changed).unwrap()).execute(&pool).await.unwrap();
    assert_eq!(
        store
            .comparison_member_day(&req, 0)
            .await
            .unwrap_err()
            .code(),
        "context_conflict"
    );
    sqlx::query("UPDATE theme_member_result SET content=$3,content_hash=$4 WHERE run_id=$1 AND security_id=$2")
        .bind(run.run.id).bind(&row.security_id).bind(serde_json::to_value(row).unwrap())
        .bind(content_hash(row).unwrap()).execute(&pool).await.unwrap();
    let parent = run.run.previous_member_run_id.unwrap();
    sqlx::query("ALTER TABLE theme_member_run DISABLE TRIGGER USER")
        .execute(&pool)
        .await
        .unwrap();
    sqlx::query("UPDATE theme_member_run SET previous_member_run_id=NULL WHERE id=$1")
        .bind(run.run.id)
        .execute(&pool)
        .await
        .unwrap();
    assert_eq!(
        store
            .comparison_member_day(&req, 0)
            .await
            .unwrap_err()
            .code(),
        "context_conflict"
    );
    sqlx::query("UPDATE theme_member_run SET previous_member_run_id=$2 WHERE id=$1")
        .bind(run.run.id)
        .bind(parent)
        .execute(&pool)
        .await
        .unwrap();
    assert_eq!(
        day.content_hash(),
        store
            .comparison_member_day(&req, 0)
            .await
            .unwrap()
            .content_hash()
    );
    sqlx::query("ALTER TABLE direct_input_unit DISABLE TRIGGER USER")
        .execute(&pool)
        .await
        .unwrap();
    sqlx::query("UPDATE direct_input_unit SET metadata=jsonb_set(metadata,'{first_read_at}',to_jsonb(((metadata->>'first_read_at')::timestamptz+interval '1 hour')::text)) WHERE manifest_id=$1")
        .bind(day.material().receipts[0].manifest_id).execute(&pool).await.unwrap();
    assert_eq!(
        store
            .comparison_member_day(&req, 0)
            .await
            .unwrap_err()
            .code(),
        "context_conflict"
    );
}

pub(super) async fn assert_empty(store: &PgStore, original: &ResearchView) {
    let req = request(original);
    let day = store.comparison_member_day(&req, 0).await.unwrap();
    original_contract(store, original, &day).await;
    assert!(day.candidates().is_empty() && day.proofs().is_empty());
    assert!(day.schema().definitions().is_empty());
    assert_eq!(
        day.content_hash(),
        store
            .comparison_member_day(&req, 0)
            .await
            .unwrap()
            .content_hash()
    );
}
