//! Synthetic fixtures through real sealed source references and M1-M3 rows.
use super::{
    research_sources::{domain, drive_to, request, setup, view},
    *,
};
use dx::{
    application::research_inputs::ResearchSourceRepository,
    domain::{
        market_features::SecurityFeature,
        policy::content_hash,
        research_capabilities::{
            ResearchCapabilityEvidence as Evidence, ResearchFeatureFamily as Family,
        },
    },
};

#[sqlx::test(migrations = "./migrations")]
async fn research_market_evidence_reads_complete_features_in_one_readonly_snapshot_and_preserves_receipts(
    pool: PgPool,
) {
    let (store, history, parent) = setup(&pool).await;
    drive_to(&store, parent, 1).await;
    let selected = view(&store, parent, 0, history.sources[0].as_of).await;
    let req = request(&[selected]);
    let single_pool = sqlx::postgres::PgPoolOptions::new()
        .max_connections(1)
        .acquire_timeout(std::time::Duration::from_secs(3))
        .connect_with(
            (*pool.connect_options())
                .clone()
                .options([("default_transaction_read_only", "on")]),
        )
        .await
        .unwrap();
    let single = PgStore::new(single_pool.clone());
    let evidence = tokio::time::timeout(
        std::time::Duration::from_secs(20),
        single.research_market_evidence(&req, 0),
    )
    .await
    .unwrap()
    .unwrap();
    let rows:Vec<(String,String)>=sqlx::query_as("SELECT security_id,content_hash FROM daily_security_feature WHERE run_id=$1 ORDER BY security_id COLLATE \"C\"").bind(evidence.market_run_id).fetch_all(&pool).await.unwrap();
    assert_eq!(evidence.feature_hashes, rows);
    let counts:(i64,i64,i64)=sqlx::query_as("SELECT count(*) FILTER(WHERE content#>'{price_context,current}'<>'null'),count(*) FILTER(WHERE content#>'{price_context,previous_trading_day}'<>'null'),count(*) FILTER(WHERE content->>'source_status'='accepted' AND content#>'{activity,current_amount}'<>'null') FROM daily_security_feature WHERE run_id=$1")
        .bind(evidence.market_run_id).fetch_one(&pool).await.unwrap();
    assert_eq!(
        (
            evidence.current_prices,
            evidence.previous_prices,
            evidence.current_amounts
        ),
        (counts.0 as usize, counts.1 as usize, counts.2 as usize)
    );
    let latest:chrono::DateTime<chrono::Utc>=sqlx::query_scalar("SELECT max((u.metadata->>'first_read_at')::timestamptz) FROM direct_input_unit u JOIN candidate_report r ON r.input_manifest_id=u.manifest_id WHERE r.id=$1 AND u.state='sealed' AND u.metadata#>>'{scope,kind}'='market'")
        .bind(evidence.report_id).fetch_one(&pool).await.unwrap();
    assert_eq!(evidence.latest_received_at, latest);
    assert!(latest > history.sources[0].as_of);
    assert!(evidence.current_prices > 0 && evidence.current_amounts > 0);
    assert_eq!(evidence.families.len(), 6);
    assert!(matches!(
        evidence.families[&Family::PriceHistory],
        Evidence::Available { .. }
    ));
    assert!(matches!(
        evidence.families[&Family::TurnoverHistory],
        Evidence::Available { .. }
    ));
    for family in [
        Family::HistoricalIndustry,
        Family::HistoricalStyle,
        Family::HistoricalConcept,
    ] {
        assert!(matches!(
            evidence.families[&family],
            Evidence::Missing { .. }
        ));
    }
    for capability in evidence.families.values() {
        if let Evidence::Available {
            known_at,
            received_at,
            ..
        } = capability
        {
            assert_eq!(known_at.at(), Some(history.sources[0].as_of));
            assert!(matches!(
                known_at,
                dx::domain::time::TimeEvidence::Unverified { .. }
            ));
            assert_eq!(*received_at, latest);
        }
    }
    drive_to(&store, parent, 2).await;
    assert_eq!(
        evidence,
        single.research_market_evidence(&req, 0).await.unwrap()
    );
    single_pool.close().await;
}

#[sqlx::test(migrations = "./migrations")]
async fn research_market_evidence_rejects_mutated_receipt_page_and_physical_source_key(
    pool: PgPool,
) {
    let (store, history, parent) = setup(&pool).await;
    drive_to(&store, parent, 1).await;
    let req = request(&[view(&store, parent, 0, history.sources[0].as_of).await]);
    let original = store.research_market_evidence(&req, 0).await.unwrap();
    let (unit,ordinal):(Uuid,i32)=sqlx::query_as("SELECT current_input_unit,current_member_ordinal FROM daily_security_feature WHERE run_id=$1 AND current_input_unit IS NOT NULL ORDER BY security_id LIMIT 1")
        .bind(original.market_run_id).fetch_one(&pool).await.unwrap();
    for statement in [
        "ALTER TABLE direct_input_unit DISABLE TRIGGER USER",
        "ALTER TABLE direct_input_page DISABLE TRIGGER USER",
        "ALTER TABLE direct_input_member DISABLE TRIGGER USER",
    ] {
        sqlx::query(statement).execute(&pool).await.unwrap();
    }
    let metadata: serde_json::Value =
        sqlx::query_scalar("SELECT metadata FROM direct_input_unit WHERE id=$1")
            .bind(unit)
            .fetch_one(&pool)
            .await
            .unwrap();
    let mut changed = metadata.clone();
    let at: chrono::DateTime<chrono::Utc> =
        serde_json::from_value(changed["first_read_at"].clone()).unwrap();
    changed["first_read_at"] = serde_json::json!(at + chrono::Duration::seconds(1));
    sqlx::query("UPDATE direct_input_unit SET metadata=$2 WHERE id=$1")
        .bind(unit)
        .bind(changed)
        .execute(&pool)
        .await
        .unwrap();
    domain(
        store.research_market_evidence(&req, 0).await.unwrap_err(),
        "context_conflict",
        "research_receipt_unit_hash",
    );
    sqlx::query("UPDATE direct_input_unit SET metadata=$2 WHERE id=$1")
        .bind(unit)
        .bind(&metadata)
        .execute(&pool)
        .await
        .unwrap();
    let page_hash: String = sqlx::query_scalar(
        "SELECT content_hash FROM direct_input_page WHERE unit_id=$1 AND page_index=0",
    )
    .bind(unit)
    .fetch_one(&pool)
    .await
    .unwrap();
    sqlx::query("UPDATE direct_input_page SET content_hash=repeat('f',64) WHERE unit_id=$1 AND page_index=0").bind(unit).execute(&pool).await.unwrap();
    domain(
        store.research_market_evidence(&req, 0).await.unwrap_err(),
        "context_conflict",
        "research_receipt_unit_hash",
    );
    sqlx::query("UPDATE direct_input_page SET content_hash=$2 WHERE unit_id=$1 AND page_index=0")
        .bind(unit)
        .bind(page_hash)
        .execute(&pool)
        .await
        .unwrap();
    assert_eq!(
        original,
        store.research_market_evidence(&req, 0).await.unwrap()
    );
    sqlx::query(
        "UPDATE direct_input_member SET key_hash=repeat('f',64) WHERE unit_id=$1 AND ordinal=$2",
    )
    .bind(unit)
    .bind(ordinal)
    .execute(&pool)
    .await
    .unwrap();
    domain(
        store.research_market_evidence(&req, 0).await.unwrap_err(),
        "context_conflict",
        "research_market_reference",
    );
}

#[sqlx::test(migrations = "./migrations")]
async fn research_market_evidence_binds_feature_bodies_to_complete_manifest_and_original_build(
    pool: PgPool,
) {
    let (store, history, parent) = setup(&pool).await;
    drive_to(&store, parent, 1).await;
    let req = request(&[view(&store, parent, 0, history.sources[0].as_of).await]);
    let original = store.research_market_evidence(&req, 0).await.unwrap();
    for statement in [
        "ALTER TABLE daily_security_feature DISABLE TRIGGER USER",
        "ALTER TABLE market_discovery_run DISABLE TRIGGER USER",
    ] {
        sqlx::query(statement).execute(&pool).await.unwrap();
    }
    let (code, hash) = &original.feature_hashes[0];
    let body: serde_json::Value = sqlx::query_scalar(
        "SELECT content FROM daily_security_feature WHERE run_id=$1 AND security_id=$2",
    )
    .bind(original.market_run_id)
    .bind(code)
    .fetch_one(&pool)
    .await
    .unwrap();
    let mut changed: SecurityFeature = serde_json::from_value(body.clone()).unwrap();
    changed.graph_qualified = !changed.graph_qualified;
    sqlx::query("UPDATE daily_security_feature SET content=$3 WHERE run_id=$1 AND security_id=$2")
        .bind(original.market_run_id)
        .bind(code)
        .bind(serde_json::to_value(&changed).unwrap())
        .execute(&pool)
        .await
        .unwrap();
    domain(
        store.research_market_evidence(&req, 0).await.unwrap_err(),
        "context_conflict",
        "state_source_hash",
    );
    sqlx::query(
        "UPDATE daily_security_feature SET content_hash=$3 WHERE run_id=$1 AND security_id=$2",
    )
    .bind(original.market_run_id)
    .bind(code)
    .bind(content_hash(&changed).unwrap())
    .execute(&pool)
    .await
    .unwrap();
    domain(
        store.research_market_evidence(&req, 0).await.unwrap_err(),
        "context_conflict",
        "research_market_output_manifest",
    );
    sqlx::query("UPDATE daily_security_feature SET content=$3,content_hash=$4 WHERE run_id=$1 AND security_id=$2").bind(original.market_run_id).bind(code).bind(body).bind(hash).execute(&pool).await.unwrap();
    assert_eq!(
        original,
        store.research_market_evidence(&req, 0).await.unwrap()
    );
    sqlx::query("UPDATE market_discovery_run SET build_fingerprint=repeat('f',64) WHERE id=$1")
        .bind(original.market_run_id)
        .execute(&pool)
        .await
        .unwrap();
    domain(
        store.research_market_evidence(&req, 0).await.unwrap_err(),
        "context_conflict",
        "research_market_build_context",
    );
}
