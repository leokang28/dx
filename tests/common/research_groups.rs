//! Synthetic frozen graph outputs over actual M1-M3 storage and disposable PostgreSQL.
//! Graph statistics are prescribed test evidence, not a calibration or market claim.
use super::{
    research_sources::{domain, drive_to, request, view},
    *,
};
use dx::{
    application::{
        history_runs::HistoryRepository, market_discovery::*,
        research_inputs::ResearchSourceRepository,
    },
    domain::{
        history_request::HistoryRunRequest,
        market_features::features,
        market_graph::{CandidateEdge, CandidateGroup, graph},
        market_rules::MarketCapabilities,
        research_capabilities::ResearchCapabilityEvidence as Evidence,
        research_request::ResearchRunRequest,
        theme_market::MarketProjectionStatus,
    },
};
use std::time::Duration;

#[derive(Clone, Copy)]
pub(super) enum Case {
    Passed,
    Unvalidated,
    Empty,
    PartialEmpty,
    PartialGroup,
    Unavailable,
    WrongProjection,
}

pub(super) async fn source_fixture(
    pool: &PgPool,
    case: Case,
    wide: bool,
) -> (PgStore, DailyReportRequest, EpisodeRunRequest) {
    source_fixture_with_graph(pool, case, wide, |_, _, _| {}).await
}

pub(super) async fn source_fixture_with_graph(
    pool: &PgPool,
    case: Case,
    wide: bool,
    prepare: impl FnOnce(
        &mut dx::domain::market_features::FeatureSet,
        &mut dx::domain::market_graph::GraphResult,
        &dx::domain::market_result::MarketRunRequest,
    ),
) -> (PgStore, DailyReportRequest, EpisodeRunRequest) {
    let (store, sources, mut base) = m1::fixture(pool).await;
    if wide {
        // Capture a new full input after adding securities. The original sealed
        // manifest and its raw-source hashes are never reused with changed rows.
        sqlx::query("INSERT INTO stock_daily SELECT time,lpad(c::text,6,'0')||'.SZ',open,high,low,close,volume,openinterest,amount,adj_factor,turnover,totalcapital,floatcapital,pe_ttm,pe,pb FROM stock_daily CROSS JOIN generate_series(21,160) c WHERE code='000006.SZ'")
            .execute(pool).await.unwrap();
        let plan = store.manifest(base.input_manifest_id).await.unwrap().plan;
        let manifest = store
            .create_manifest("synthetic-group-wide-input", &plan)
            .await
            .unwrap();
        for (ordinal, scope) in plan.units.iter().enumerate() {
            persist_unit(
                &store,
                manifest.id,
                ordinal,
                &sources.capture(scope).await.unwrap(),
            )
            .await
            .unwrap();
        }
        store.seal_manifest(manifest.id).await.unwrap();
        base.input_manifest_id = manifest.id;
    }
    let job = store.create_report_job(&base).await.unwrap();
    let req = base.market_request(job.id);
    let run = store.create_market_run(&req).await.unwrap();
    let input = read_market_input(&store, &sources, &req).await.unwrap();
    let mut features = features(&input, &req.rules, &req.return_policy).unwrap();
    let mut graph = graph(&features, &req.rules, req.session_date, || false).unwrap();
    graph.status = if matches!(case, Case::Unavailable) {
        "graph_capacity_exceeded"
    } else {
        "complete"
    }
    .into();
    graph.null.status = if matches!(
        case,
        Case::PartialEmpty | Case::PartialGroup | Case::Unavailable
    ) {
        "null_unavailable"
    } else {
        "complete"
    }
    .into();
    graph.null.reason = if graph.null.status == "complete" {
        None
    } else {
        Some("synthetic_registered_null_unavailable".into())
    };
    graph.null.requested = req.rules.null_replicates;
    graph.null.completed = if graph.null.status == "complete" {
        graph.null.requested
    } else {
        0
    };
    graph.null.maxima = vec!["0".into(); graph.null.completed];
    graph.edges.clear();
    graph.groups.clear();
    if matches!(
        case,
        Case::Passed | Case::Unvalidated | Case::PartialGroup | Case::WrongProjection
    ) {
        let members: Vec<_> = features
            .features
            .iter()
            .filter(|f| f.price_return.status == "qualified")
            .map(|f| f.security_id.clone())
            .collect();
        assert!(members.len() >= 3);
        if wide {
            assert!(members.len() > 128);
        }
        let status = if matches!(case, Case::Passed) {
            "passed_registered_null"
        } else {
            "unvalidated_candidate"
        };
        for pair in members.windows(2) {
            graph.edges.push(CandidateEdge {
                left: pair[0].clone(),
                right: pair[1].clone(),
                correlation: "0.8".into(),
                common_observations: 20,
                threshold_status: "anomaly".into(),
                max_statistic_tail: Some("0.05".into()),
                status: status.into(),
            });
        }
        graph.groups.push(CandidateGroup {
            id: content_hash(&(req.session_date, req.rules.fingerprint().unwrap(), &members))
                .unwrap(),
            members,
            name: None,
            status: status.into(),
            edge_count: graph.edges.len(),
            density: "0.1".into(),
            weakest_edge: "0.8".into(),
            bridges: graph.edges.len(),
        });
    }
    prepare(&mut features, &mut graph, &req);
    for page in features.features.chunks(128) {
        store.stage_features(run.id, page).await.unwrap();
    }
    store.stage_graph(run.id, &graph).await.unwrap();
    store
        .seal_market_run(
            run.id,
            &features,
            &graph,
            &MarketCapabilities::observed_daily(true),
        )
        .await
        .unwrap();
    let episode = source(&store, &sources, &base, "synthetic-research-groups").await;
    if matches!(case, Case::WrongProjection) {
        wrong_projection_with_consistent_m2_root(pool, episode.evidence_run_id).await;
    }
    (store, base, episode)
}

pub(super) async fn fixture(
    pool: &PgPool,
    case: Case,
    wide: bool,
) -> (PgStore, ResearchRunRequest) {
    let (store, base, episode) = source_fixture(pool, case, wide).await;
    let history:HistoryRunRequest=serde_json::from_value(serde_json::json!({
        "intent_key":"synthetic-history-groups","sources":[{"evidence_run_id":episode.evidence_run_id,"as_of":episode.context.as_of}],
        "calendar":base.calendar,"previous_episode_run_id":null,
    })).unwrap();
    let parent = store.create_history_job(&history).await.unwrap().id;
    drive_to(&store, parent, 1).await;
    let selected = view(&store, parent, 0, base.as_of).await;
    (store, request(&[selected]))
}

/// Corruption is confined to the sqlx-owned DB before the downstream M3 freeze.
/// Rehash the complete M2 manifest, so merely checking local/root hashes cannot
/// discover the mismatch with the unchanged M1 group projection.
async fn wrong_projection_with_consistent_m2_root(pool: &PgPool, id: Uuid) {
    use dx::domain::theme_result::{
        THEME_RULE_VERSION, ThemeObservation, ThemeOutputManifest, ThemeSummary,
    };
    use std::collections::BTreeMap;
    let (observation, body): (String, serde_json::Value) = sqlx::query_as(
        "SELECT id,content FROM theme_observation WHERE run_id=$1 AND source_kind='group'",
    )
    .bind(id)
    .fetch_one(pool)
    .await
    .unwrap();
    let mut body: ThemeObservation = serde_json::from_value(body).unwrap();
    let ThemeObservation::Group {
        observation: group, ..
    } = &mut body
    else {
        panic!("group fixture");
    };
    group.name = Some("synthetic inconsistent projection".into());
    sqlx::query("ALTER TABLE theme_observation DISABLE TRIGGER USER")
        .execute(pool)
        .await
        .unwrap();
    sqlx::query(
        "UPDATE theme_observation SET content=$3,content_hash=$4 WHERE run_id=$1 AND id=$2",
    )
    .bind(id)
    .bind(&observation)
    .bind(serde_json::to_value(&body).unwrap())
    .bind(content_hash(&body).unwrap())
    .execute(pool)
    .await
    .unwrap();
    let business: String =
        sqlx::query_scalar("SELECT business_hash FROM theme_evidence_intent WHERE job_id=$1")
            .bind(id)
            .fetch_one(pool)
            .await
            .unwrap();
    let summary: serde_json::Value =
        sqlx::query_scalar("SELECT summary FROM theme_evidence_run WHERE id=$1")
            .bind(id)
            .fetch_one(pool)
            .await
            .unwrap();
    let summary: ThemeSummary = serde_json::from_value(summary).unwrap();
    let observations: Vec<(String, String)> =
        sqlx::query_as("SELECT id,content_hash FROM theme_observation WHERE run_id=$1")
            .bind(id)
            .fetch_all(pool)
            .await
            .unwrap();
    let links: Vec<(String, String)> =
        sqlx::query_as("SELECT id,content_hash FROM theme_link WHERE run_id=$1")
            .bind(id)
            .fetch_all(pool)
            .await
            .unwrap();
    let observation_hashes: BTreeMap<_, _> = observations.into_iter().collect();
    let link_hashes: BTreeMap<_, _> = links.into_iter().collect();
    let hash = content_hash(&(
        THEME_RULE_VERSION,
        &business,
        &observation_hashes,
        &link_hashes,
        &summary,
    ))
    .unwrap();
    let output = ThemeOutputManifest {
        business_hash: business,
        observation_hashes,
        link_hashes,
        summary,
        content_hash: hash.clone(),
    };
    output.validate().unwrap();
    sqlx::query("ALTER TABLE theme_evidence_run DISABLE TRIGGER USER")
        .execute(pool)
        .await
        .unwrap();
    sqlx::query("UPDATE theme_evidence_run SET prepared_hash=$2,content_hash=$2 WHERE id=$1")
        .bind(id)
        .bind(&hash)
        .execute(pool)
        .await
        .unwrap();
}

#[sqlx::test(migrations = "./migrations")]
async fn research_groups_reject_self_consistent_m2_observation_that_differs_from_m1_projection(
    pool: PgPool,
) {
    let (store, req) = fixture(&pool, Case::WrongProjection, false).await;
    store.research_market_evidence(&req, 0).await.unwrap();
    store.research_candidate_day(&req, 0).await.unwrap();
    domain(
        store.research_group_evidence(&req, 0).await.unwrap_err(),
        "context_conflict",
        "research_group_projection",
    );
}

#[sqlx::test(migrations = "./migrations")]
async fn research_groups_preserve_all_cross_page_members_and_statistical_status_on_one_readonly_connection(
    pool: PgPool,
) {
    let (store, request) = fixture(&pool, Case::Passed, true).await;
    let one = sqlx::postgres::PgPoolOptions::new()
        .max_connections(1)
        .acquire_timeout(Duration::from_secs(3))
        .connect_with(
            (*pool.connect_options())
                .clone()
                .options([("default_transaction_read_only", "on")]),
        )
        .await
        .unwrap();
    let reader = PgStore::new(one.clone());
    let evidence = reader.research_group_evidence(&request, 0).await.unwrap();
    assert_eq!(evidence.projection_status, MarketProjectionStatus::Complete);
    assert_eq!(evidence.observed_group_count, Some(1));
    assert_eq!(evidence.passed_null_group_count, Some(1));
    let group = &evidence.groups[0];
    assert!(group.group.members.len() > 128);
    let actual:Vec<String>=sqlx::query_scalar("SELECT security_id FROM candidate_member WHERE run_id=$1 AND group_id=$2 ORDER BY security_id COLLATE \"C\"")
        .bind(evidence.market_run_id).bind(&group.group.id).fetch_all(&pool).await.unwrap();
    assert_eq!(actual, group.group.members);
    let saved: String =
        sqlx::query_scalar("SELECT content_hash FROM candidate_group WHERE run_id=$1 AND id=$2")
            .bind(evidence.market_run_id)
            .bind(&group.group.id)
            .fetch_one(&pool)
            .await
            .unwrap();
    assert_eq!(group.content_hash, saved);
    let projection: String =
        sqlx::query_scalar("SELECT content_hash FROM theme_observation WHERE run_id=$1 AND id=$2")
            .bind(evidence.evidence_run_id)
            .bind(&group.observation_id)
            .fetch_one(&pool)
            .await
            .unwrap();
    assert_eq!(group.observation_hash, projection);
    let limitations:serde_json::Value=sqlx::query_scalar("SELECT content#>'{observation,limitations}' FROM theme_observation WHERE run_id=$1 AND id=$2")
        .bind(evidence.evidence_run_id).bind(&group.observation_id).fetch_one(&pool).await.unwrap();
    assert_eq!(
        serde_json::to_value(&group.limitations).unwrap(),
        limitations
    );
    assert!(group.limitations.iter().any(|s| s == "not_causal_evidence"));
    let Evidence::Available {
        known_at,
        received_at,
        limitations,
        ..
    } = &evidence.capability
    else {
        panic!("verified frozen source");
    };
    assert!(matches!(
        known_at,
        dx::domain::time::TimeEvidence::Unverified { .. }
    ));
    assert_eq!(known_at.at(), Some(request.histories[0].as_of));
    assert!(*received_at > request.histories[0].as_of);
    assert!(
        limitations
            .iter()
            .any(|s| s == "discovery_groups_not_independently_validated_members")
    );
    assert_eq!(
        evidence.content_hash,
        reader
            .research_group_evidence(&request, 0)
            .await
            .unwrap()
            .content_hash
    );
    let market = store.research_market_evidence(&request, 0).await.unwrap();
    assert_eq!(evidence.market_evidence_hash, market.content_hash);
    let mut later = request.clone();
    later.histories[0].as_of += chrono::Duration::days(1);
    later.histories[0].prefix_hash = view(
        &store,
        later.histories[0].parent_id,
        0,
        later.histories[0].as_of,
    )
    .await
    .context
    .prefix_hash;
    assert_eq!(
        evidence.content_hash,
        reader
            .research_group_evidence(&later, 0)
            .await
            .unwrap()
            .content_hash
    );
    one.close().await;
}

#[sqlx::test(migrations = "./migrations")]
async fn research_groups_complete_empty_is_known_zero(pool: PgPool) {
    let (store, req) = fixture(&pool, Case::Empty, false).await;
    let e = store.research_group_evidence(&req, 0).await.unwrap();
    assert!(e.groups.is_empty());
    assert_eq!(e.projection_status, MarketProjectionStatus::Complete);
    assert_eq!(e.observed_group_count, Some(0));
    assert_eq!(e.passed_null_group_count, Some(0));
    assert!(matches!(e.capability, Evidence::Available { .. }));
}
#[sqlx::test(migrations = "./migrations")]
async fn research_groups_partial_empty_is_not_a_known_statistical_absence(pool: PgPool) {
    let (store, req) = fixture(&pool, Case::PartialEmpty, false).await;
    let e = store.research_group_evidence(&req, 0).await.unwrap();
    assert!(e.groups.is_empty());
    assert_eq!(e.projection_status, MarketProjectionStatus::Partial);
    assert_eq!(e.observed_group_count, Some(0));
    assert_eq!(e.passed_null_group_count, None);
    let Evidence::Available { limitations, .. } = e.capability else {
        panic!("known graph, unknown null control");
    };
    assert!(
        limitations
            .iter()
            .any(|s| s.contains("passed_group_count_unknown"))
    );
}
#[sqlx::test(migrations = "./migrations")]
async fn research_groups_unavailable_keeps_both_counts_unknown(pool: PgPool) {
    let (store, req) = fixture(&pool, Case::Unavailable, false).await;
    let e = store.research_group_evidence(&req, 0).await.unwrap();
    assert!(e.groups.is_empty());
    assert_eq!(e.projection_status, MarketProjectionStatus::Unavailable);
    assert_eq!(e.observed_group_count, None);
    assert_eq!(e.passed_null_group_count, None);
    assert!(matches!(e.capability, Evidence::Missing { .. }));
}
#[sqlx::test(migrations = "./migrations")]
async fn research_groups_partial_retains_unvalidated_group(pool: PgPool) {
    let (store, req) = fixture(&pool, Case::PartialGroup, false).await;
    let e = store.research_group_evidence(&req, 0).await.unwrap();
    assert_eq!(e.projection_status, MarketProjectionStatus::Partial);
    assert_eq!(e.observed_group_count, Some(1));
    assert_eq!(e.passed_null_group_count, None);
    assert_eq!(e.groups[0].group.status, "unvalidated_candidate");
}

#[sqlx::test(migrations = "./migrations")]
async fn research_groups_reject_missing_member_row_status_body_and_local_rehash(pool: PgPool) {
    let (store, req) = fixture(&pool, Case::Unvalidated, false).await;
    let e = store.research_group_evidence(&req, 0).await.unwrap();
    assert_eq!(e.observed_group_count, Some(1));
    assert_eq!(e.passed_null_group_count, Some(0));
    let group = &e.groups[0];
    sqlx::query("ALTER TABLE candidate_member DISABLE TRIGGER USER")
        .execute(&pool)
        .await
        .unwrap();
    sqlx::query("DELETE FROM candidate_member WHERE run_id=$1 AND group_id=$2 AND security_id=$3")
        .bind(e.market_run_id)
        .bind(&group.group.id)
        .bind(&group.group.members[0])
        .execute(&pool)
        .await
        .unwrap();
    domain(
        store.research_group_evidence(&req, 0).await.unwrap_err(),
        "context_conflict",
        "research_group_members",
    );
    sqlx::query("INSERT INTO candidate_member(run_id,group_id,security_id) VALUES($1,$2,$3)")
        .bind(e.market_run_id)
        .bind(&group.group.id)
        .bind(&group.group.members[0])
        .execute(&pool)
        .await
        .unwrap();
    sqlx::query("ALTER TABLE candidate_group DISABLE TRIGGER USER")
        .execute(&pool)
        .await
        .unwrap();
    sqlx::query("UPDATE candidate_group SET status='passed_registered_null' WHERE run_id=$1")
        .bind(e.market_run_id)
        .execute(&pool)
        .await
        .unwrap();
    domain(
        store.research_group_evidence(&req, 0).await.unwrap_err(),
        "context_conflict",
        "research_group_body",
    );
    sqlx::query("UPDATE candidate_group SET status='unvalidated_candidate',content=jsonb_set(content,'{name}','\"changed\"') WHERE run_id=$1")
        .bind(e.market_run_id).execute(&pool).await.unwrap();
    domain(
        store.research_group_evidence(&req, 0).await.unwrap_err(),
        "context_conflict",
        "research_group_body",
    );
    let mut changed = group.group.clone();
    changed.name = Some("changed".into());
    sqlx::query("UPDATE candidate_group SET content_hash=$2 WHERE run_id=$1")
        .bind(e.market_run_id)
        .bind(content_hash(&changed).unwrap())
        .execute(&pool)
        .await
        .unwrap();
    domain(
        store.research_group_evidence(&req, 0).await.unwrap_err(),
        "context_conflict",
        "research_market_output_manifest",
    );
}
