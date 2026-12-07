//! Synthetic original experiments, actual frozen M1 numerical bodies, disposable PostgreSQL.
use super::{
    comparison_samples::{finish, request},
    research_registration::{old_products, registered},
    *,
};
use dx::{
    application::{
        comparison_price_sources::ComparisonPriceRepository,
        research_queries::{ResearchQueryRepository, ResearchViewRequest},
        research_runs::ResearchRepository,
    },
    domain::{
        comparison_features::ComparisonFeatureValue, market_features::SecurityFeature,
        policy::content_hash,
    },
};

#[sqlx::test(migrations = "./migrations")]
async fn comparison_price_sources_use_one_readonly_connection_full_members_and_only_selected_current_points(
    pool: PgPool,
) {
    let (store, _, id) = registered(&pool).await;
    let view = finish(&store, id).await;
    let req = request(&view);
    let before = old_products(&pool).await;
    let frozen = serde_json::to_vec(&store.research_registration(id).await.unwrap()).unwrap();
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
    let readonly = PgStore::new(single.clone());
    let first = readonly.comparison_price_day(&req, 0).await.unwrap();
    let second = readonly.comparison_price_day(&req, 1).await.unwrap();
    assert_eq!((first.reports().len(), second.reports().len()), (1, 2));
    assert_eq!(first.original(), &view.context);
    assert!(!first.candidates().is_empty());
    let registration = store.research_registration(id).await.unwrap();
    for day in [&first, &second] {
        let original = &registration.prepared.source.candidates[day.ordinal()];
        assert_eq!(day.candidate_day_hash(), original.original_content_hash);
        assert_eq!(day.candidates().len(), original.samples.len());
        for candidate in day.candidates() {
            let snapshot = registration
                .prepared
                .source
                .lineage
                .snapshots
                .iter()
                .find(|s| s.snapshot_id == candidate.snapshot_id)
                .unwrap();
            assert_eq!(candidate.members, snapshot.observation.members);
            let input = day.price_input(&candidate.sample_id).unwrap();
            assert_eq!(input.members, candidate.members);
            assert_eq!(input.selected_sessions.len(), day.reports().len());
            for security in &input.securities {
                for observation in &security.observations {
                    let report = day
                        .reports()
                        .iter()
                        .find(|r| r.report.session_date == observation.session_date)
                        .unwrap();
                    let code = security
                        .security_id
                        .strip_prefix("TEST.")
                        .unwrap_or(&security.security_id);
                    let body:serde_json::Value = sqlx::query_scalar("SELECT content FROM daily_security_feature WHERE run_id=$1 AND security_id=$2")
                        .bind(report.report.market_run_id).bind(code).fetch_one(&pool).await.unwrap();
                    let physical: SecurityFeature = serde_json::from_value(body).unwrap();
                    assert_eq!(
                        observation.raw_close,
                        physical
                            .price_context
                            .current
                            .as_ref()
                            .map(|p| p.raw_close.clone())
                    );
                    assert_eq!(
                        observation.adj_factor,
                        physical
                            .price_context
                            .current
                            .as_ref()
                            .and_then(|p| p.adj_factor.clone())
                    );
                    assert_eq!(observation.amount_cny, physical.activity.current_amount);
                    for reference in [&observation.price_source, &observation.amount_source] {
                        let source = &day.sources()[reference.as_ref().unwrap()];
                        assert_eq!(source.content_hash, content_hash(&physical).unwrap());
                        assert_eq!(source.root_hash, report.report.summary.market_content_hash);
                        assert_eq!(source.received_at, report.latest_received_at);
                        assert!(source.received_at > input.context.trigger_at);
                    }
                }
            }
            let features = day.features(&candidate.sample_id).unwrap();
            assert_eq!(features.cells.len(), 4);
            assert!(features.cells.iter().all(|c| matches!(
                c.value,
                ComparisonFeatureValue::Missing { .. }
            ) && c.coverage.expected
                == Some(candidate.members.len())));
        }
    }
    // A later selected report's previous point must not fill earlier missing sessions.
    assert!(
        second
            .reports()
            .last()
            .unwrap()
            .features
            .iter()
            .any(|f| f.price_context.previous_trading_day.is_some())
    );
    for candidate in first.candidates() {
        assert!(
            first
                .price_input(&candidate.sample_id)
                .unwrap()
                .securities
                .iter()
                .all(|s| s
                    .observations
                    .iter()
                    .all(|p| p.session_date == first.reports()[0].report.session_date))
        );
    }
    assert_eq!(
        first.content_hash(),
        readonly
            .comparison_price_day(&req, 0)
            .await
            .unwrap()
            .content_hash()
    );
    assert!(readonly.comparison_price_day(&req, 2).await.is_err());
    assert!(first.price_input(&"f".repeat(64)).is_err());
    assert_eq!(old_products(&pool).await, before);
    assert_eq!(
        serde_json::to_vec(&store.research_registration(id).await.unwrap()).unwrap(),
        frozen
    );
    single.close().await;
}

#[sqlx::test(migrations = "./migrations")]
async fn comparison_price_sources_reject_complete_locally_rehashed_unselected_feature_and_missing_row(
    pool: PgPool,
) {
    use dx::application::comparison_feature_sources::ComparisonFeatureRepository;
    let (store, _, id) = registered(&pool).await;
    let req = request(&finish(&store, id).await);
    let original = store.comparison_price_day(&req, 0).await.unwrap();
    let report = &original.reports()[0];
    let (code, hash) = report
        .feature_hashes
        .iter()
        .find(|(c, _)| !report.selected_securities.contains(c))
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
    changed.activity.current_amount = Some("123456789.00000000000001".into());
    sqlx::query("ALTER TABLE daily_security_feature DISABLE TRIGGER USER")
        .execute(&pool)
        .await
        .unwrap();
    sqlx::query("UPDATE daily_security_feature SET content=$3,content_hash=$4 WHERE run_id=$1 AND security_id=$2")
        .bind(report.report.market_run_id).bind(code).bind(serde_json::to_value(&changed).unwrap()).bind(content_hash(&changed).unwrap()).execute(&pool).await.unwrap();
    super::research_sources::domain(
        store.comparison_price_day(&req, 0).await.unwrap_err(),
        "context_conflict",
        "research_market_output_manifest",
    );
    super::research_sources::domain(
        store.comparison_feature_day(&req, 0).await.unwrap_err(),
        "context_conflict",
        "research_market_output_manifest",
    );
    sqlx::query("UPDATE daily_security_feature SET content=$3,content_hash=$4 WHERE run_id=$1 AND security_id=$2")
        .bind(report.report.market_run_id).bind(code).bind(body).bind(hash).execute(&pool).await.unwrap();
    assert_eq!(
        store
            .comparison_price_day(&req, 0)
            .await
            .unwrap()
            .content_hash(),
        original.content_hash()
    );
    sqlx::query("DELETE FROM daily_security_feature WHERE run_id=$1 AND security_id=$2")
        .bind(report.report.market_run_id)
        .bind(code)
        .execute(&pool)
        .await
        .unwrap();
    assert!(store.comparison_price_day(&req, 0).await.is_err());
    assert!(store.comparison_feature_day(&req, 0).await.is_err());
}

#[sqlx::test(migrations = "./migrations")]
async fn comparison_price_sources_reject_partial_and_corrupt_published_sample_despite_valid_view(
    pool: PgPool,
) {
    use dx::application::comparison_feature_range::ComparisonFeatureRangeRepository;
    use dx::application::comparison_feature_sources::ComparisonFeatureRepository;
    use dx::application::comparison_group_sources::ComparisonGroupRepository;
    use dx::application::comparison_link_sources::ComparisonLinkRepository;
    use dx::application::comparison_market_sources::ComparisonMarketRepository;
    use dx::application::comparison_member_sources::ComparisonMemberRepository;
    use dx::application::comparison_news_sources::ComparisonNewsRepository;
    use dx::application::comparison_state_sources::ComparisonStateRepository;
    // GDB locates the overflow in nested history/outcome fixture creation,
    // before any comparison read; keep that poll stack separate from this
    // combined source-reader test, without increasing the default thread stack.
    let fixture_pool = pool.clone();
    let (store, _, id) = tokio::spawn(async move { registered(&fixture_pool).await })
        .await
        .unwrap();
    let registration = store.research_registration(id).await.unwrap();
    let partial = store
        .research_view(&ResearchViewRequest {
            job_id: id,
            read_as_of: registration.registered_at + chrono::Duration::days(1),
            through_batches: None,
            include_result: true,
        })
        .await
        .unwrap();
    assert!(
        store
            .comparison_feature_range(&request(&partial))
            .await
            .is_err()
    );
    assert!(
        store
            .comparison_feature_day(&request(&partial), 0)
            .await
            .is_err()
    );
    assert!(
        store
            .comparison_price_day(&request(&partial), 0)
            .await
            .is_err()
    );
    assert!(
        store
            .comparison_market_day(&request(&partial), 0)
            .await
            .is_err()
    );
    assert!(
        store
            .comparison_news_day(&request(&partial), 0)
            .await
            .is_err()
    );
    assert!(
        store
            .comparison_group_day(&request(&partial), 0)
            .await
            .is_err()
    );
    let view = finish(&store, id).await;
    assert!(
        store
            .comparison_link_day(&request(&partial), 0)
            .await
            .is_err()
    );
    let req = request(&view);
    assert!(
        store
            .comparison_member_day(&request(&partial), 0)
            .await
            .is_err()
    );
    let _: dx::application::comparison_price_sources::ComparisonPriceDay =
        store.comparison_price_day(&req, 0).await.unwrap();
    store.comparison_market_day(&req, 0).await.unwrap();
    store.comparison_news_day(&req, 0).await.unwrap();
    store.comparison_group_day(&req, 0).await.unwrap();
    store.comparison_link_day(&req, 0).await.unwrap();
    store.comparison_member_day(&req, 0).await.unwrap();
    assert!(
        store
            .comparison_state_day(&request(&partial), 0)
            .await
            .is_err()
    );
    store.comparison_state_day(&req, 0).await.unwrap();
    store.comparison_feature_day(&req, 0).await.unwrap();
    let mut body: dx::application::research_samples::ResearchSample = serde_json::from_value(
        sqlx::query_scalar::<_, serde_json::Value>(
            "SELECT content FROM research_sample WHERE job_id=$1 AND ordinal=0",
        )
        .bind(id)
        .fetch_one(&pool)
        .await
        .unwrap(),
    )
    .unwrap();
    body.dependency.combined_group_id = "f".repeat(64);
    body.content_hash = body.fingerprint(&view.configuration.rules).unwrap();
    sqlx::query("ALTER TABLE research_sample DISABLE TRIGGER USER")
        .execute(&pool)
        .await
        .unwrap();
    sqlx::query(
        "UPDATE research_sample SET content=$2,content_hash=$3 WHERE job_id=$1 AND ordinal=0",
    )
    .bind(id)
    .bind(serde_json::to_value(&body).unwrap())
    .bind(&body.content_hash)
    .execute(&pool)
    .await
    .unwrap();
    assert_eq!(
        store.research_fixed_view(&view.context).await.unwrap(),
        view
    );
    assert!(store.comparison_price_day(&req, 0).await.is_err());
    assert!(store.comparison_market_day(&req, 0).await.is_err());
    assert!(store.comparison_news_day(&req, 0).await.is_err());
    assert!(store.comparison_group_day(&req, 0).await.is_err());
    assert!(store.comparison_link_day(&req, 0).await.is_err());
    assert!(store.comparison_member_day(&req, 0).await.is_err());
    assert!(store.comparison_state_day(&req, 0).await.is_err());
    assert!(store.comparison_feature_day(&req, 0).await.is_err());
    assert!(store.comparison_feature_range(&req).await.is_err());
}

#[sqlx::test(migrations = "./migrations")]
async fn comparison_price_sources_keep_missing_original_member_and_reject_changed_receipts(
    pool: PgPool,
) {
    let (store, _, id) = registered(&pool).await;
    let req = request(&finish(&store, id).await);
    let day = store.comparison_price_day(&req, 0).await.unwrap();
    // This original news candidate refers to a security with no current day bar.
    let candidate = day
        .candidates()
        .iter()
        .find(|c| c.members.iter().any(|s| s == "000004.SZ"))
        .unwrap();
    let input = day.price_input(&candidate.sample_id).unwrap();
    let missing = input
        .securities
        .iter()
        .find(|s| s.security_id == "000004.SZ")
        .unwrap();
    assert!(
        missing
            .observations
            .iter()
            .all(|r| r.raw_close.is_none() && r.amount_cny.is_none())
    );
    assert!(
        day.features(&candidate.sample_id)
            .unwrap()
            .cells
            .iter()
            .all(|c| matches!(c.value, ComparisonFeatureValue::Missing { .. }))
    );
    let report = &day.reports()[0];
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
    super::research_sources::domain(
        store.comparison_price_day(&req, 0).await.unwrap_err(),
        "context_conflict",
        "research_receipt_unit_hash",
    );
}

pub(super) async fn assert_empty(
    store: &PgStore,
    view: &dx::application::research_queries::ResearchView,
) {
    let day = store.comparison_price_day(&request(view), 0).await.unwrap();
    assert!(day.candidates().is_empty());
    assert_eq!(day.reports().len(), 1);
    assert!(day.reports()[0].features.is_empty());
    assert!(day.sources().is_empty());
    assert_eq!(
        day.content_hash(),
        store
            .comparison_price_day(&request(view), 0)
            .await
            .unwrap()
            .content_hash()
    );
}

pub(super) async fn assert_long_window(
    store: &PgStore,
    req: &dx::domain::research_request::ResearchRunRequest,
) {
    let job = store.create_research_job(req).await.unwrap();
    let view = finish(store, job.id).await;
    let day = store
        .comparison_price_day(&request(&view), 21)
        .await
        .unwrap();
    assert_eq!(day.reports().len(), 21);
    let registration = store.research_registration(job.id).await.unwrap();
    assert_eq!(
        day.reports().first().unwrap().report.id,
        registration.prepared.source.day_sources[1].report_id
    );
    assert_eq!(
        day.reports().last().unwrap().report.id,
        registration.prepared.source.day_sources[21].report_id
    );
    let candidate = day
        .candidates()
        .iter()
        .find(|c| c.members.len() == 1 && c.members[0].ends_with("000001.SZ"))
        .unwrap();
    let input = day.price_input(&candidate.sample_id).unwrap();
    assert_eq!(input.securities[0].observations.len(), 21);
    // The fixture copies identical 000001 prices/factors/amounts into every selected day.
    let cells = day.features(&candidate.sample_id).unwrap().cells;
    for (cell, expected) in cells.iter().zip(["0", "0", "0", "1"]) {
        assert_eq!(
            cell.value,
            ComparisonFeatureValue::Observed {
                value: expected.into()
            }
        );
        assert_eq!(
            (cell.coverage.covered, cell.coverage.expected),
            (1, Some(1))
        );
    }
    assert_eq!(
        day.content_hash(),
        store
            .comparison_price_day(&request(&view), 21)
            .await
            .unwrap()
            .content_hash()
    );
    super::comparison_state_sources::assert_long_window(store, &view).await;
}
