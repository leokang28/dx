use chrono::NaiveDate;
use dx::{
    application::{direct_inputs::*, market_discovery::*},
    domain::{
        direct_inputs::*, market_result::*, market_rules::*, policy::content_hash,
        source_read::DailyReadRequest, time::Mode,
    },
    infrastructure::{direct_sources::DirectSources, facts::PgStore},
};
use sqlx::PgPool;
async fn fixture(pool: &PgPool) -> (PgStore, DirectSources, MarketRunRequest) {
    fixture_count(pool, 4).await
}
async fn fixture_count(pool: &PgPool, count: usize) -> (PgStore, DirectSources, MarketRunRequest) {
    sqlx::raw_sql("CREATE TABLE stock_daily(time timestamp NOT NULL,code text NOT NULL,open float8,high float8,low float8,close float8,volume bigint,openinterest bigint,amount float8,adj_factor float8,turnover float8,totalcapital float8,floatcapital float8,pe_ttm float8,pe float8,pb float8,PRIMARY KEY(time,code))").execute(pool).await.unwrap();
    sqlx::query("INSERT INTO stock_daily(time,code,open,high,low,close,volume,amount,adj_factor) SELECT '2026-07-20'::timestamp+t*interval '1 day',lpad(c::text,6,'0')||'.SZ',10+t*.01,11+t*.01,9+t*.01,10+t*.01,100,CASE WHEN t=80 THEN 4000000 ELSE 2000000 END,1 FROM generate_series(0,80) t CROSS JOIN generate_series(1,$1::integer) c").bind(count as i32).execute(pool).await.unwrap();
    let store = PgStore::new(pool.clone());
    let sources = DirectSources {
        market: pool.clone(),
        news: pool.clone(),
    };
    let from: NaiveDate = "2026-07-20".parse().unwrap();
    let to = from + chrono::Duration::days(81);
    let as_of = "2026-11-18T00:00:00Z".parse().unwrap();
    let mut units = Vec::new();
    let mut start = from;
    while start < to {
        let end = (start + chrono::Duration::days(7)).min(to);
        units.push(InputScope::Market(DailyReadRequest {
            from: start,
            to: end,
            as_of,
            securities: None,
        }));
        start = end;
    }
    let manifest = store
        .create_manifest(
            "synthetic-market-input",
            &InputPlan {
                version: "direct-plan-v1".into(),
                as_of,
                mode: Mode::Exploratory,
                units: units.clone(),
            },
        )
        .await
        .unwrap();
    for (i, scope) in units.iter().enumerate() {
        let read = sources.capture(scope).await.unwrap();
        persist_unit(&store, manifest.id, i, &read).await.unwrap();
    }
    store.seal_manifest(manifest.id).await.unwrap();
    let days = (0..81)
        .map(|i| (from + chrono::Duration::days(i), true))
        .collect();
    let calendar = CalendarSnapshot {
        version: "synthetic-every-day-open-v1".into(),
        source: "synthetic".into(),
        observed_at: as_of,
        from,
        to,
        source_content_hash: content_hash(&days).unwrap(),
        days,
    };
    let mut rules = MarketRules::baseline();
    rules.version = "synthetic-small-universe-v1".into();
    rules.market_min_members = 3;
    rules.null_replicates = 19;
    (
        store,
        sources,
        MarketRunRequest {
            intent_key: "synthetic-market-run".into(),
            input_manifest_id: manifest.id,
            session_date: to.pred_opt().unwrap(),
            as_of,
            mode: Mode::Exploratory,
            rules,
            return_policy: ReturnPolicy::source_verified().unwrap(),
            calendar,
            numeric_environment: env!("DX_NUMERIC_ENV").into(),
        },
    )
}
#[sqlx::test]
async fn expanded_graph_persists_all_edges_and_members_and_rejects_oversized_members(pool: PgPool) {
    use dx::domain::{
        market_features::features,
        market_graph::{CandidateEdge, CandidateGroup, graph},
    };
    let (store, sources, request) = fixture_count(&pool, 257).await;
    let run = store.create_market_run(&request).await.unwrap();
    let input = read_market_input(&store, &sources, &request).await.unwrap();
    let features = features(&input, &request.rules, &request.return_policy).unwrap();
    let mut graph = graph(&features, &request.rules, request.session_date, || false).unwrap();
    // Synthetic dense graph exercises persistence capacity, not statistical significance.
    let members = features
        .features
        .iter()
        .map(|f| f.security_id.clone())
        .collect::<Vec<_>>();
    graph.edges.clear();
    for (i, left) in members.iter().enumerate() {
        for right in &members[i + 1..] {
            graph.edges.push(CandidateEdge {
                left: left.clone(),
                right: right.clone(),
                correlation: "0.8".into(),
                common_observations: 20,
                threshold_status: "anomaly".into(),
                max_statistic_tail: None,
                status: "unvalidated_candidate".into(),
            });
        }
    }
    graph.groups = vec![CandidateGroup {
        id: content_hash(&members).unwrap(),
        members: members.clone(),
        name: None,
        status: "unvalidated_candidate".into(),
        edge_count: graph.edges.len(),
        density: "1".into(),
        weakest_edge: "0.8".into(),
        bridges: 0,
    }];
    assert_eq!(graph.edges.len(), 32896);
    for batch in features.features.chunks(128) {
        store.stage_features(run.id, batch).await.unwrap();
    }
    store.stage_graph(run.id, &graph).await.unwrap();
    store.stage_graph(run.id, &graph).await.unwrap();
    let result = store
        .seal_market_run(
            run.id,
            &features,
            &graph,
            &MarketCapabilities::observed_daily(true),
        )
        .await
        .unwrap();
    assert_eq!(result.graph.edges.len(), 32896);
    assert_eq!(result.graph.groups[0].members, members);
    let count: i64 = sqlx::query_scalar(
        "SELECT coalesce(sum(cardinality(members)),0) FROM candidate_group WHERE run_id=$1",
    )
    .bind(run.id)
    .fetch_one(&pool)
    .await
    .unwrap();
    assert_eq!(count, 257);
    let mut oversized = graph;
    oversized.groups[0]
        .members
        .resize(MAX_GRAPH_CANDIDATES + 1, "999999.SZ".into());
    assert_eq!(
        store
            .stage_graph(run.id, &oversized)
            .await
            .unwrap_err()
            .code(),
        "capacity_exceeded"
    );
}
#[sqlx::test]
async fn market_run_seals_all_securities_repeats_and_preserves_source_prices(pool: PgPool) {
    let (store, sources, request) = fixture(&pool).await;
    let result = discover_market(&store, &sources, request.clone())
        .await
        .unwrap();
    assert_eq!(result.run.security_count, 4);
    assert_eq!(result.features.features.len(), 4);
    assert!(
        result
            .features
            .features
            .iter()
            .all(|s| s.activity.anomaly && s.graph_qualified)
    );
    let again = discover_market(
        &store,
        &sources,
        MarketRunRequest {
            intent_key: "independent-repeat".into(),
            ..request.clone()
        },
    )
    .await
    .unwrap();
    assert_eq!(again.run.content_hash, result.run.content_hash);
    assert!(
        sqlx::query("UPDATE daily_security_feature SET activity_status='hidden'")
            .execute(&pool)
            .await
            .is_err()
    );
    assert!(
        sqlx::query("DELETE FROM market_discovery_run")
            .execute(&pool)
            .await
            .is_err()
    );
    let close: String = sqlx::query_scalar(
        "SELECT close::text FROM stock_daily WHERE code='000001.SZ' ORDER BY time DESC LIMIT 1",
    )
    .fetch_one(&pool)
    .await
    .unwrap();
    assert_eq!(close, "10.8");
    let mut bad = request;
    bad.rules.amount_lookback = 19;
    assert_eq!(
        store.create_market_run(&bad).await.unwrap_err().code(),
        "context_conflict"
    );
}
#[sqlx::test]
async fn missing_outputs_and_conflicting_retries_cannot_seal_and_graph_members_are_frozen(
    pool: PgPool,
) {
    use dx::domain::{
        market_features::features,
        market_graph::{CandidateEdge, CandidateGroup, graph},
    };
    let (store, sources, request) = fixture(&pool).await;
    let run = store.create_market_run(&request).await.unwrap();
    let input = read_market_input(&store, &sources, &request).await.unwrap();
    let features = features(&input, &request.rules, &request.return_policy).unwrap();
    let mut graph = graph(&features, &request.rules, request.session_date, || false).unwrap();
    let caps = MarketCapabilities::observed_daily(true);
    assert!(
        store
            .seal_market_run(run.id, &features, &graph, &caps)
            .await
            .is_err()
    );
    store
        .stage_features(run.id, &features.features)
        .await
        .unwrap();
    store
        .stage_features(run.id, &features.features)
        .await
        .unwrap();
    let mut changed = features.features.clone();
    changed[0].activity.status = "changed".into();
    assert_eq!(
        store
            .stage_features(run.id, &changed)
            .await
            .unwrap_err()
            .code(),
        "context_conflict"
    );
    // Synthetic graph exercises relational edge/member integrity independently of calibration.
    let members = features.features[..3]
        .iter()
        .map(|s| s.security_id.clone())
        .collect::<Vec<_>>();
    graph.edges = vec![CandidateEdge {
        left: members[0].clone(),
        right: members[1].clone(),
        correlation: "0.8".into(),
        common_observations: 20,
        threshold_status: "anomaly".into(),
        max_statistic_tail: None,
        status: "unvalidated_candidate".into(),
    }];
    graph.edges.push(CandidateEdge {
        left: members[1].clone(),
        right: members[2].clone(),
        ..graph.edges[0].clone()
    });
    graph.groups = vec![CandidateGroup {
        id: content_hash(&members).unwrap(),
        members,
        name: None,
        status: "unvalidated_candidate".into(),
        edge_count: 2,
        density: "0.666666666667".into(),
        weakest_edge: "0.8".into(),
        bridges: 2,
    }];
    store.stage_graph(run.id, &graph).await.unwrap();
    store.stage_graph(run.id, &graph).await.unwrap();
    let saved = store
        .seal_market_run(run.id, &features, &graph, &caps)
        .await
        .unwrap();
    assert_eq!(saved.graph.groups[0].members.len(), 3);
    assert!(
        sqlx::query("DELETE FROM candidate_group WHERE run_id=$1")
            .bind(run.id)
            .execute(&pool)
            .await
            .is_err()
    );
    assert!(
        sqlx::query("UPDATE candidate_edge SET status='passed_registered_null'")
            .execute(&pool)
            .await
            .is_err()
    );
}
