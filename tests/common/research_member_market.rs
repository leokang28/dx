//! Synthetic complete source proofs against disposable PostgreSQL; no capability claim.
use super::{
    research_members::{Selection, fixture},
    research_sources::domain,
    *,
};
use dx::{
    application::research_inputs::ResearchSourceRepository,
    domain::market_features::SecurityFeature,
};
use std::{collections::BTreeMap, time::Duration};

#[sqlx::test(migrations = "./migrations")]
async fn research_member_market_missing_security_is_explicit_and_not_a_zero_feature(pool: PgPool) {
    let (store, req) = fixture(&pool, Selection::MissingSecurity, false).await;
    let value = store.research_member_market_inputs(&req, 0).await.unwrap();
    assert_eq!(value.inventory.selected_pool_rows, 1);
    let frozen = &value.inventory.runs[0].rows.frozen[0];
    assert_eq!(frozen.security_id, "000999.SZ");
    assert!(frozen.freeze_feature_hash.is_none() && frozen.evaluation_feature_hash.is_none());
    assert_eq!(value.reports.len(), 1);
    let report = &value.reports[0];
    assert_eq!(report.selected_securities, ["000999.SZ"]);
    assert_eq!(report.missing_securities, ["000999.SZ"]);
    assert!(report.features.is_empty());
    assert!(!report.feature_hashes.is_empty());
    assert!(
        report
            .feature_hashes
            .iter()
            .all(|(code, _)| code != "000999.SZ")
    );
}

#[sqlx::test(migrations = "./migrations")]
async fn research_member_market_reads_all_pages_on_one_readonly_connection_and_preserves_original_inventory(
    pool: PgPool,
) {
    let (store, req) = fixture(&pool, Selection::Group, true).await;
    let original = store.research_member_inventory(&req, 0).await.unwrap();
    let single = sqlx::postgres::PgPoolOptions::new()
        .max_connections(1)
        .acquire_timeout(Duration::from_secs(3))
        .connect_with(
            (*pool.connect_options())
                .clone()
                .options([("default_transaction_read_only", "on")]),
        )
        .await
        .unwrap();
    let reader = PgStore::new(single.clone());
    let value = tokio::time::timeout(
        Duration::from_secs(60),
        reader.research_member_market_inputs(&req, 0),
    )
    .await
    .unwrap()
    .unwrap();
    assert_eq!(value.inventory.content_hash, original.content_hash);
    assert_eq!(
        value.reports.len(),
        1,
        "shared freeze/evaluation report is read once"
    );
    let report = &value.reports[0];
    assert!(report.features.len() > 128);
    assert_eq!(
        report.selected_securities.len(),
        value.inventory.selected_pool_rows
    );
    assert!(report.missing_securities.is_empty());
    let all: Vec<(String,String)> = sqlx::query_as("SELECT security_id,content_hash FROM daily_security_feature WHERE run_id=$1 ORDER BY security_id COLLATE \"C\"")
        .bind(report.report.market_run_id).fetch_all(&pool).await.unwrap();
    assert_eq!(report.feature_hashes, all);
    let by_id: BTreeMap<_, _> = all.into_iter().collect();
    for feature in &report.features {
        assert_eq!(content_hash(feature).unwrap(), by_id[&feature.security_id]);
        let actual: serde_json::Value = sqlx::query_scalar(
            "SELECT content FROM daily_security_feature WHERE run_id=$1 AND security_id=$2",
        )
        .bind(report.report.market_run_id)
        .bind(&feature.security_id)
        .fetch_one(&pool)
        .await
        .unwrap();
        assert_eq!(serde_json::to_value(feature).unwrap(), actual);
    }
    assert!(report.latest_received_at > report.report.as_of);
    assert!(
        serde_json::to_value(&value)
            .unwrap()
            .get("capability")
            .is_none()
    );
    sqlx::query("DROP TABLE stock_daily")
        .execute(&pool)
        .await
        .unwrap();
    sqlx::query("DROP TABLE news_article")
        .execute(&pool)
        .await
        .unwrap();
    assert_eq!(
        value.content_hash,
        reader
            .research_member_market_inputs(&req, 0)
            .await
            .unwrap()
            .content_hash
    );
    single.close().await;
}

#[sqlx::test(migrations = "./migrations")]
async fn research_member_market_loads_actual_predecessor_reports_before_selected_history_day(
    pool: PgPool,
) {
    let (store, req) = fixture(&pool, Selection::CorePredecessor, false).await;
    let result = store.research_member_market_inputs(&req, 0).await.unwrap();
    assert_eq!(result.inventory.runs.len(), 2);
    assert_eq!(result.reports.len(), 2);
    let selected = result
        .inventory
        .runs
        .iter()
        .find(|r| r.run.id == result.inventory.selected_runs[0])
        .unwrap();
    assert!(
        result
            .reports
            .iter()
            .any(|r| r.report.as_of < selected.run.context.as_of)
    );
    for report in &result.reports {
        assert_eq!(report.selected_securities, ["000001.SZ"]);
        assert_eq!(report.features.len(), 1);
        assert!(report.feature_hashes.len() > report.features.len());
        let used: i64 = sqlx::query_scalar(
            "SELECT count(*) FROM theme_history_source WHERE job_id=$1 AND report_id=$2",
        )
        .bind(req.histories[0].parent_id)
        .bind(report.report.id)
        .fetch_one(&pool)
        .await
        .unwrap();
        assert_eq!(
            used,
            i64::from(report.report.as_of == selected.run.context.as_of)
        );
    }
}

#[sqlx::test(migrations = "./migrations")]
async fn research_member_market_freeze_report_does_not_require_a_theme_or_history_run(
    pool: PgPool,
) {
    let (store, req) = fixture(&pool, Selection::DistinctFreezeReport, false).await;
    let value = store.research_member_market_inputs(&req, 0).await.unwrap();
    let member = &value.inventory.runs[0].run;
    assert_ne!(member.freeze_report_id, member.evaluation_report_id);
    assert_eq!(value.reports.len(), 2);
    assert!(
        value
            .reports
            .iter()
            .any(|r| r.report.id == member.freeze_report_id)
    );
    let themes: i64 =
        sqlx::query_scalar("SELECT count(*) FROM theme_evidence_run WHERE report_id=$1")
            .bind(member.freeze_report_id)
            .fetch_one(&pool)
            .await
            .unwrap();
    let history: i64 =
        sqlx::query_scalar("SELECT count(*) FROM theme_history_source WHERE report_id=$1")
            .bind(member.freeze_report_id)
            .fetch_one(&pool)
            .await
            .unwrap();
    assert_eq!((themes, history), (0, 0));
}

#[sqlx::test(migrations = "./migrations")]
async fn research_member_market_empty_selection_does_not_read_unselected_reports(pool: PgPool) {
    let (store, req) = fixture(&pool, Selection::None, false).await;
    let value = store.research_member_market_inputs(&req, 0).await.unwrap();
    assert!(value.inventory.selected_runs.is_empty());
    assert!(value.reports.is_empty());
}

#[sqlx::test(migrations = "./migrations")]
async fn research_member_market_explicit_empty_pool_still_verifies_its_report_denominator(
    pool: PgPool,
) {
    let (store, req) = fixture(&pool, Selection::Unmapped, false).await;
    let value = store.research_member_market_inputs(&req, 0).await.unwrap();
    assert_eq!(value.inventory.selected_runs.len(), 1);
    assert_eq!(value.reports.len(), 1);
    let report = &value.reports[0];
    assert!(!report.feature_hashes.is_empty());
    assert!(
        report.selected_securities.is_empty()
            && report.features.is_empty()
            && report.missing_securities.is_empty()
    );
    sqlx::query("ALTER TABLE market_discovery_run DISABLE TRIGGER USER")
        .execute(&pool)
        .await
        .unwrap();
    sqlx::query("UPDATE market_discovery_run SET build_fingerprint=repeat('f',64) WHERE id=$1")
        .bind(report.report.market_run_id)
        .execute(&pool)
        .await
        .unwrap();
    domain(
        store
            .research_member_market_inputs(&req, 0)
            .await
            .unwrap_err(),
        "context_conflict",
        "research_market_build_context",
    );
}

#[sqlx::test(migrations = "./migrations")]
async fn research_member_market_rejects_coherent_feature_changes_outside_selected_pool_and_receipt_changes(
    pool: PgPool,
) {
    let (store, req) = fixture(&pool, Selection::CorePredecessor, false).await;
    let value = store.research_member_market_inputs(&req, 0).await.unwrap();
    let report = &value.reports[0];
    let (code, hash) = report
        .feature_hashes
        .iter()
        .find(|(code, _)| !report.selected_securities.contains(code))
        .unwrap();
    let body: serde_json::Value = sqlx::query_scalar(
        "SELECT content FROM daily_security_feature WHERE run_id=$1 AND security_id=$2",
    )
    .bind(report.report.market_run_id)
    .bind(code)
    .fetch_one(&pool)
    .await
    .unwrap();
    let mut changed: SecurityFeature = serde_json::from_value(body.clone()).unwrap();
    changed.graph_qualified = !changed.graph_qualified;
    sqlx::query("ALTER TABLE daily_security_feature DISABLE TRIGGER USER")
        .execute(&pool)
        .await
        .unwrap();
    sqlx::query("UPDATE daily_security_feature SET content=$3,content_hash=$4 WHERE run_id=$1 AND security_id=$2")
        .bind(report.report.market_run_id).bind(code).bind(serde_json::to_value(&changed).unwrap()).bind(content_hash(&changed).unwrap()).execute(&pool).await.unwrap();
    domain(
        store
            .research_member_market_inputs(&req, 0)
            .await
            .unwrap_err(),
        "context_conflict",
        "research_market_output_manifest",
    );
    sqlx::query("UPDATE daily_security_feature SET content=$3,content_hash=$4 WHERE run_id=$1 AND security_id=$2")
        .bind(report.report.market_run_id).bind(code).bind(body).bind(hash).execute(&pool).await.unwrap();
    let unit: Uuid = sqlx::query_scalar(
        "SELECT id FROM direct_input_unit WHERE manifest_id=$1 ORDER BY ordinal LIMIT 1",
    )
    .bind(report.report.input_manifest_id)
    .fetch_one(&pool)
    .await
    .unwrap();
    sqlx::query("ALTER TABLE direct_input_page DISABLE TRIGGER USER")
        .execute(&pool)
        .await
        .unwrap();
    sqlx::query("UPDATE direct_input_page SET content_hash=repeat('f',64) WHERE unit_id=$1 AND page_index=0").bind(unit).execute(&pool).await.unwrap();
    domain(
        store
            .research_member_market_inputs(&req, 0)
            .await
            .unwrap_err(),
        "context_conflict",
        "research_receipt_unit_hash",
    );
}
