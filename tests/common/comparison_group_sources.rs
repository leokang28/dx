//! Synthetic prescribed graph/residual evidence through real immutable M1-M4 storage.
use super::{
    comparison_samples::{finish as finish_research, request},
    research_groups::{Case, source_fixture_with_graph},
    research_registration::old_products,
    research_sources::{drive_to, view},
    *,
};
use dx::{
    application::{
        comparison_group_sources::ComparisonGroupRepository, history_runs::HistoryRepository,
        research_queries::ResearchView, research_runs::ResearchRepository,
    },
    domain::{
        comparison_features::ComparisonFeatureValue,
        history_request::HistoryRunRequest,
        market_features::{FitSummary, ResidualPoint, SecurityFeature},
        market_graph::CandidateGroup,
        market_numeric,
        research_capabilities::ResearchFeatureFamily,
        theme_evidence::ThemeOrigin,
    },
};
use std::collections::BTreeSet;

pub(super) async fn fixture(
    pool: &PgPool,
    case: Case,
    wide: bool,
    missing_residual: bool,
) -> (PgStore, ResearchView) {
    let (store, base, source) =
        source_fixture_with_graph(pool, case, wide, |features, graph, req| {
            // Registered roots bind these prescribed synthetic analytics; no claim to
            // have recomputed this test graph or fitted its residuals from raw prices.
            let members: BTreeSet<_> = graph
                .groups
                .iter()
                .flat_map(|g| g.members.iter().cloned())
                .collect();
            graph.candidate_count = members.len();
            graph.null.universe_size = features.features.len();
            graph.possible_pairs = members.len() * members.len().saturating_sub(1) / 2;
            graph.compared_pairs = graph.possible_pairs;
            graph.constant_pairs = 0;
            graph.insufficient_overlap_pairs = 0;
            for group in &mut graph.groups {
                let n = group.members.len();
                group.density =
                    market_numeric::store(2. * group.edge_count as f64 / (n * (n - 1)) as f64)
                        .unwrap();
            }
            let first_three: BTreeSet<_> = members.iter().take(3).cloned().collect();
            for feature in &mut features.features {
                if !members.contains(&feature.security_id) {
                    continue;
                }
                feature.candidate = true;
                feature.graph_qualified = true;
                feature.residuals = vec![ResidualPoint {
                    date: req.session_date,
                    status: "anomaly".into(),
                    residual: Some("0.02".into()),
                    z: (!(missing_residual && Some(&feature.security_id) == members.first())).then(
                        || {
                            if first_three.contains(&feature.security_id) {
                                "4"
                            } else {
                                "2"
                            }
                            .into()
                        },
                    ),
                    fit: Some(FitSummary {
                        training_from: req.session_date - chrono::Duration::days(30),
                        training_to: req.session_date - chrono::Duration::days(1),
                        observations: 20,
                        intercept: "0".into(),
                        market_slope: "1".into(),
                        residual_center: "0".into(),
                        residual_scale: "1".into(),
                        training_hash: "a".repeat(64),
                    }),
                }];
            }
            if wide {
                assert_eq!(members.len(), 158);
                let subset: Vec<_> = first_three.into_iter().collect();
                graph.groups.push(CandidateGroup {
                    id: content_hash(&(
                        req.session_date,
                        req.rules.fingerprint().unwrap(),
                        &subset,
                    ))
                    .unwrap(),
                    members: subset,
                    name: None,
                    status: "unvalidated_candidate".into(),
                    edge_count: 2,
                    density: "0.666666666667".into(),
                    weakest_edge: "0.6".into(),
                    bridges: 2,
                });
                graph.groups.sort_by(|a, b| a.id.cmp(&b.id));
            }
        })
        .await;
    let history: HistoryRunRequest = serde_json::from_value(serde_json::json!({
        "intent_key":"synthetic-comparison-groups-history","sources":[{"evidence_run_id":source.evidence_run_id,"as_of":source.context.as_of}],"calendar":base.calendar,
    })).unwrap();
    let parent = store.create_history_job(&history).await.unwrap().id;
    drive_to(&store, parent, 1).await;
    let mut research =
        super::research_sources::request(&[view(&store, parent, 0, base.as_of).await]);
    research.intent_key = "synthetic-comparison-groups".into();
    let id = store.create_research_job(&research).await.unwrap().id;
    let view = finish_research(&store, id).await;
    (store, view)
}

#[sqlx::test(migrations = "./migrations")]
async fn comparison_group_sources_full_cross_page_union_multiple_groups_values_and_original_roots_readonly(
    pool: PgPool,
) {
    let (store, original) = fixture(&pool, Case::Passed, true, false).await;
    let req = request(&original);
    let before = old_products(&pool).await;
    let one = sqlx::postgres::PgPoolOptions::new()
        .max_connections(1)
        .acquire_timeout(std::time::Duration::from_secs(3))
        .connect_with(
            (*pool.connect_options())
                .clone()
                .options([("default_transaction_read_only", "on")]),
        )
        .await
        .unwrap();
    let reader = PgStore::new(one.clone());
    let day = reader.comparison_group_day(&req, 0).await.unwrap();
    assert_eq!(day.original(), &original.context);
    assert_eq!(day.ordinal(), 0);
    let registration = store
        .research_registration(original.context.job_id)
        .await
        .unwrap();
    let source = &registration.prepared.source;
    assert_eq!(
        day.candidate_day_hash(),
        source.candidates[0].original_content_hash
    );
    assert_eq!(day.candidates().len(), source.candidates[0].samples.len());
    assert_eq!(
        day.evidence().content_hash,
        source.capabilities.days[0].evidence_hashes[&ResearchFeatureFamily::AbnormalGroups]
    );
    assert_eq!(
        day.market().content_hash,
        source.capabilities.days[0].evidence_hashes[&ResearchFeatureFamily::PriceHistory]
    );
    let window = day.window();
    assert_eq!(window.groups.len(), 2);
    let actual: Vec<String> = sqlx::query_scalar(
        "SELECT DISTINCT security_id FROM candidate_member WHERE run_id=$1 ORDER BY security_id",
    )
    .bind(window.run.id)
    .fetch_all(&pool)
    .await
    .unwrap();
    assert_eq!(actual.len(), 158);
    let material = window.member_features.as_ref().unwrap();
    assert_eq!(
        material.iter().map(|f| &f.security_id).collect::<Vec<_>>(),
        actual.iter().collect::<Vec<_>>()
    );
    for feature in material {
        let body: serde_json::Value = sqlx::query_scalar(
            "SELECT content FROM daily_security_feature WHERE run_id=$1 AND security_id=$2",
        )
        .bind(window.run.id)
        .bind(&feature.security_id)
        .fetch_one(&pool)
        .await
        .unwrap();
        let physical: SecurityFeature = serde_json::from_value(body).unwrap();
        assert_eq!(
            content_hash(feature).unwrap(),
            content_hash(&physical).unwrap()
        );
    }
    for candidate in day.candidates() {
        let snapshot = source
            .lineage
            .snapshots
            .iter()
            .find(|s| s.snapshot_id == candidate.snapshot_id)
            .unwrap();
        assert_eq!(
            content_hash(&candidate.observation).unwrap(),
            content_hash(&snapshot.observation).unwrap()
        );
    }
    let target = day
        .candidates()
        .iter()
        .find(|c| {
            matches!(c.observation.origin, ThemeOrigin::MarketGroup { .. })
                && c.observation.members.len() == 158
        })
        .unwrap();
    let result = day.features(&target.sample_id).unwrap();
    assert_eq!(
        (
            result.counts.matched_groups,
            result.counts.matched_members,
            result.counts.matched_group_member_references
        ),
        (2, 158, 161)
    );
    assert_eq!(
        (
            result.counts.passed_labels,
            result.counts.complete_null_unvalidated,
            result.counts.untested
        ),
        (1, 1, 0)
    );
    // First group's strength=(3*4+155*2)/158; then equal mean with the 3-member group's 4.
    for (i, (cell, expected)) in result
        .cells
        .iter()
        .zip([
            "2",
            "1",
            "0.339662447258",
            "0.7",
            "3.018987341772",
            "0.5",
            "0",
            "1",
        ])
        .enumerate()
    {
        assert!(
            matches!(&cell.value, ComparisonFeatureValue::Observed{value} if value==expected),
            "{}: {:?}",
            cell.key,
            cell.value
        );
        assert_eq!(cell.coverage.expected, Some(if i == 4 { 158 } else { 2 }));
    }
    assert_eq!(
        day.feature_input(&target.sample_id).unwrap().cells,
        result.cells
    );
    assert!(day.group_input(&"f".repeat(64)).is_err());
    assert_eq!(
        day.sources()[&window.source].received_at,
        day.evidence().latest_received_at
    );
    assert!(day.sources()[&window.source].received_at > window.run.as_of);
    sqlx::raw_sql("DROP TABLE stock_daily; DROP TABLE news_article")
        .execute(&pool)
        .await
        .unwrap();
    assert_eq!(
        day.content_hash(),
        reader
            .comparison_group_day(&req, 0)
            .await
            .unwrap()
            .content_hash()
    );
    assert!(reader.comparison_group_day(&req, 1).await.is_err());
    assert_eq!(old_products(&pool).await, before);
    one.close().await;
}

#[sqlx::test(migrations = "./migrations")]
async fn comparison_group_sources_missing_residual_keeps_group_and_member_denominators(
    pool: PgPool,
) {
    let (store, original) = fixture(&pool, Case::Unvalidated, false, true).await;
    let day = store
        .comparison_group_day(&request(&original), 0)
        .await
        .unwrap();
    let candidate = day
        .candidates()
        .iter()
        .find(|c| matches!(c.observation.origin, ThemeOrigin::MarketGroup { .. }))
        .unwrap();
    let result = day.features(&candidate.sample_id).unwrap();
    let members = candidate.observation.members.len();
    assert_eq!(result.counts.matched_members, members);
    assert_eq!(result.counts.complete_null_unvalidated, 1);
    assert_eq!(result.groups[0].residual_coverage.expected, Some(members));
    assert_eq!(result.groups[0].residual_coverage.covered, members - 1);
    assert!(
        matches!(&result.cells[4].value,ComparisonFeatureValue::Missing{reason} if reason=="original_group_member_residual_unavailable")
    );
    for index in [5, 6] {
        assert!(
            matches!(&result.cells[index].value,ComparisonFeatureValue::Observed{value} if value=="0")
        );
    }
}

#[sqlx::test(migrations = "./migrations")]
async fn comparison_group_sources_untested_is_separate_from_complete_null_failure(pool: PgPool) {
    let (store, original) = fixture(&pool, Case::PartialGroup, false, false).await;
    let day = store
        .comparison_group_day(&request(&original), 0)
        .await
        .unwrap();
    let candidate = day
        .candidates()
        .iter()
        .find(|c| matches!(c.observation.origin, ThemeOrigin::MarketGroup { .. }))
        .unwrap();
    let result = day.features(&candidate.sample_id).unwrap();
    assert_eq!(
        (
            result.counts.passed_labels,
            result.counts.complete_null_unvalidated,
            result.counts.untested
        ),
        (0, 0, 1)
    );
    assert!(matches!(&result.cells[6].value,ComparisonFeatureValue::Observed{value} if value=="1"));
    assert_eq!(day.evidence().passed_null_group_count, None);
}

#[sqlx::test(migrations = "./migrations")]
async fn comparison_group_sources_complete_empty_keeps_known_absence_and_not_applicable(
    pool: PgPool,
) {
    let (store, original) = fixture(&pool, Case::Empty, false, false).await;
    let day = store
        .comparison_group_day(&request(&original), 0)
        .await
        .unwrap();
    assert!(day.window().groups.is_empty());
    let candidate = day
        .candidates()
        .iter()
        .find(|c| !c.observation.members.is_empty())
        .unwrap();
    let result = day.features(&candidate.sample_id).unwrap();
    for (i, cell) in result.cells.iter().enumerate() {
        assert_eq!(cell.coverage.expected, Some(0));
        if [0, 1, 7].contains(&i) {
            assert!(matches!(
                cell.value,
                ComparisonFeatureValue::KnownAbsence { .. }
            ));
        } else {
            assert!(matches!(
                cell.value,
                ComparisonFeatureValue::NotApplicable { .. }
            ));
        }
    }
}

#[sqlx::test(migrations = "./migrations")]
async fn comparison_group_sources_unavailable_graph_keeps_unknown_original_denominator(
    pool: PgPool,
) {
    let (store, original) = fixture(&pool, Case::Unavailable, false, false).await;
    let day = store
        .comparison_group_day(&request(&original), 0)
        .await
        .unwrap();
    assert_eq!(day.evidence().observed_group_count, None);
    let candidate = day
        .candidates()
        .iter()
        .find(|c| !c.observation.members.is_empty())
        .unwrap();
    let result = day.features(&candidate.sample_id).unwrap();
    assert!(result.cells.iter().all(|cell|cell.coverage.expected.is_none() && matches!(&cell.value,ComparisonFeatureValue::Missing {reason} if reason=="original_group_inventory_incomplete")));
}

#[sqlx::test(migrations = "./migrations")]
async fn comparison_group_sources_reject_locally_rehashed_group_member_and_missing_physical_members(
    pool: PgPool,
) {
    let (store, original) = fixture(&pool, Case::Passed, false, false).await;
    let req = request(&original);
    let day = store.comparison_group_day(&req, 0).await.unwrap();
    let group = &day.window().groups[0];
    let mut changed = group.clone();
    changed.weakest_edge = "0.7".into();
    sqlx::query("ALTER TABLE candidate_group DISABLE TRIGGER USER")
        .execute(&pool)
        .await
        .unwrap();
    sqlx::query("UPDATE candidate_group SET content=$3,content_hash=$4 WHERE run_id=$1 AND id=$2")
        .bind(day.window().run.id)
        .bind(&group.id)
        .bind(serde_json::to_value(&changed).unwrap())
        .bind(content_hash(&changed).unwrap())
        .execute(&pool)
        .await
        .unwrap();
    assert!(store.comparison_group_day(&req, 0).await.is_err());
    sqlx::query("UPDATE candidate_group SET content=$3,content_hash=$4 WHERE run_id=$1 AND id=$2")
        .bind(day.window().run.id)
        .bind(&group.id)
        .bind(serde_json::to_value(group).unwrap())
        .bind(content_hash(group).unwrap())
        .execute(&pool)
        .await
        .unwrap();
    assert_eq!(
        day.content_hash(),
        store
            .comparison_group_day(&req, 0)
            .await
            .unwrap()
            .content_hash()
    );
    let feature = &day.window().member_features.as_ref().unwrap()[0];
    let mut changed = feature.clone();
    changed.residuals.last_mut().unwrap().z = Some("999".into());
    sqlx::query("ALTER TABLE daily_security_feature DISABLE TRIGGER USER")
        .execute(&pool)
        .await
        .unwrap();
    sqlx::query("UPDATE daily_security_feature SET content=$3,content_hash=$4 WHERE run_id=$1 AND security_id=$2")
        .bind(day.window().run.id).bind(&feature.security_id).bind(serde_json::to_value(&changed).unwrap()).bind(content_hash(&changed).unwrap()).execute(&pool).await.unwrap();
    assert!(store.comparison_group_day(&req, 0).await.is_err());
    sqlx::query("UPDATE daily_security_feature SET content=$3,content_hash=$4 WHERE run_id=$1 AND security_id=$2")
        .bind(day.window().run.id).bind(&feature.security_id).bind(serde_json::to_value(feature).unwrap()).bind(content_hash(feature).unwrap()).execute(&pool).await.unwrap();
    assert_eq!(
        day.content_hash(),
        store
            .comparison_group_day(&req, 0)
            .await
            .unwrap()
            .content_hash()
    );
    sqlx::query("ALTER TABLE candidate_member DISABLE TRIGGER USER")
        .execute(&pool)
        .await
        .unwrap();
    sqlx::query("DELETE FROM candidate_member WHERE run_id=$1 AND group_id=$2 AND security_id=$3")
        .bind(day.window().run.id)
        .bind(&group.id)
        .bind(&feature.security_id)
        .execute(&pool)
        .await
        .unwrap();
    assert!(store.comparison_group_day(&req, 0).await.is_err());
}

pub(super) async fn assert_empty(store: &PgStore, original: &ResearchView) {
    let day = store
        .comparison_group_day(&request(original), 0)
        .await
        .unwrap();
    assert!(day.candidates().is_empty() && day.window().groups.is_empty());
    assert_eq!(day.evidence().observed_group_count, Some(0));
}
