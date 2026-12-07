//! Synthetic source rows through real capture, M1-M4 publication and disposable PostgreSQL.
use super::{
    comparison_samples::{finish as finish_research, request},
    research_registration::{old_products, registered},
    research_sources::{domain, drive_to, view},
    *,
};
use dx::{
    application::{
        comparison_market_sources::ComparisonMarketRepository,
        comparison_price_sources::ComparisonPriceRepository, history_runs::HistoryRepository,
        research_queries::ResearchView, research_runs::ResearchRepository,
    },
    domain::{
        comparison_features::ComparisonFeatureValue, history_request::HistoryRunRequest,
        market_features::SecurityFeature,
    },
};

#[sqlx::test(migrations = "./migrations")]
async fn comparison_market_sources_bind_complete_original_days_on_one_readonly_connection(
    pool: PgPool,
) {
    let (store, _, id) = registered(&pool).await;
    let original = finish_research(&store, id).await;
    let req = request(&original);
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
    for ordinal in 0..2 {
        let value = readonly.comparison_market_day(&req, ordinal).await.unwrap();
        let (price, market) = readonly
            .comparison_price_market_day(&req, ordinal)
            .await
            .unwrap();
        let separate_price = readonly.comparison_price_day(&req, ordinal).await.unwrap();
        assert_eq!(
            serde_json::to_vec(&price).unwrap(),
            serde_json::to_vec(&separate_price).unwrap()
        );
        assert_eq!(
            serde_json::to_vec(&market).unwrap(),
            serde_json::to_vec(&value).unwrap()
        );
        drop((price, market, separate_price));
        assert_eq!(value.original(), &original.context);
        assert_eq!(value.ordinal(), ordinal);
        assert_eq!(value.reports().len(), ordinal + 1);
        let registration = store.research_registration(id).await.unwrap();
        assert_eq!(
            value.candidate_day_hash(),
            registration.prepared.source.candidates[ordinal].original_content_hash
        );
        assert_eq!(
            value.candidates().len(),
            registration.prepared.source.candidates[ordinal]
                .samples
                .len()
        );
        let input = value.market_input().unwrap();
        let features = value.features().unwrap();
        assert_eq!(features.cells.len(), 3);
        assert!(
            features
                .cells
                .iter()
                .all(|c| matches!(c.value, ComparisonFeatureValue::Missing { .. }))
        );
        assert!(
            matches!(&features.days[0].value, ComparisonFeatureValue::Missing { reason } if reason == "market_previous_session_not_selected")
        );
        for report in value.reports() {
            let count:i64 = sqlx::query_scalar("SELECT count(*) FROM direct_input_member m JOIN direct_input_unit u ON u.id=m.unit_id WHERE u.manifest_id=$1 AND m.source_key->>'kind'='market' AND (m.source_key#>>'{key,time}')::timestamp::date=$2")
                .bind(report.report.input_manifest_id).bind(report.report.session_date).fetch_one(&pool).await.unwrap();
            assert_eq!(report.roster.len(), count as usize);
            assert_eq!(report.coverage.observed_rows, count as usize);
            assert_eq!(report.feature_hashes.len(), 20);
            assert!(report.roster.len() < report.feature_hashes.len());
            let day = input
                .days
                .iter()
                .find(|d| d.session_date == report.report.session_date)
                .unwrap();
            let source = &value.sources()[&day.source];
            assert_eq!(source.content_hash, content_hash(report).unwrap());
            assert_eq!(source.root_hash, report.report.summary.market_content_hash);
            assert!(source.received_at > input.context.trigger_at);
            assert_eq!(day.observations.len(), report.roster.len());
            for row in &report.roster {
                let body: serde_json::Value = sqlx::query_scalar(
                    "SELECT content FROM daily_security_feature WHERE run_id=$1 AND security_id=$2",
                )
                .bind(report.report.market_run_id)
                .bind(&row.observation.security_id)
                .fetch_one(&pool)
                .await
                .unwrap();
                let physical: SecurityFeature = serde_json::from_value(body).unwrap();
                assert_eq!(
                    row.observation.adjusted_change,
                    physical.price_return.adjusted_change
                );
                assert_eq!(row.observation.return_status, physical.price_return.status);
                assert_eq!(row.rejection, physical.source_error);
            }
        }
        for candidate in value.candidates() {
            assert_eq!(
                value.feature_input(&candidate.sample_id).unwrap().cells,
                features.cells
            );
        }
        assert_eq!(
            value.content_hash(),
            readonly
                .comparison_market_day(&req, ordinal)
                .await
                .unwrap()
                .content_hash()
        );
    }
    assert!(readonly.comparison_market_day(&req, 2).await.is_err());
    assert!(readonly.comparison_price_market_day(&req, 2).await.is_err());
    assert_eq!(old_products(&pool).await, before);
    assert_eq!(
        serde_json::to_vec(&store.research_registration(id).await.unwrap()).unwrap(),
        frozen
    );
    single.close().await;
}

async fn wide(pool: &PgPool, partial: bool, days: usize) -> (PgStore, ResearchView) {
    let (store, sources, mut base) = m1::fixture(pool).await;
    // Source-shaped fixture only: constant prices allow independent exact zero expectations.
    sqlx::query("UPDATE stock_daily SET open=10,high=11,low=9,close=10")
        .execute(pool)
        .await
        .unwrap();
    sqlx::query("INSERT INTO stock_daily SELECT time,lpad(c::text,6,'0')||'.SZ',open,high,low,close,volume,openinterest,amount,adj_factor,turnover,totalcapital,floatcapital,pe_ttm,pe,pb FROM stock_daily CROSS JOIN generate_series(21,160) c WHERE code='000006.SZ'")
        .execute(pool).await.unwrap();
    sqlx::query("UPDATE stock_daily SET volume=-1 WHERE time=$1 AND code='000002.SZ'")
        .bind(base.session_date.and_hms_opt(0, 0, 0).unwrap())
        .execute(pool)
        .await
        .unwrap();
    let mut plan = store.manifest(base.input_manifest_id).await.unwrap().plan;
    let markets = plan
        .units
        .iter()
        .filter(|u| matches!(u, InputScope::Market(_)))
        .count();
    // Seven days in the last unit: 1119 rows cross the actual 1024-member page boundary.
    let boundary = base.calendar.to - chrono::Duration::days(7);
    if let InputScope::Market(scope) = &mut plan.units[markets - 2] {
        scope.to = boundary;
    }
    if let InputScope::Market(scope) = &mut plan.units[markets - 1] {
        scope.from = boundary;
    }
    if partial {
        for unit in &mut plan.units {
            if let InputScope::Market(scope) = unit {
                scope.securities = Some((1..=160).map(|c| format!("{c:06}.SZ")).collect());
            }
        }
    }
    let manifest = store
        .create_manifest("synthetic-market-comparison-wide", &plan)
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
    let root = source(&store, &sources, &base, "synthetic-market-wide-root").await;
    let mut selected = vec![
        serde_json::json!({"evidence_run_id":root.evidence_run_id,"as_of":root.context.as_of}),
    ];
    let mut calendar = base.calendar.clone();
    for offset in 1..days {
        if offset == 20 {
            // An exact +10% on the final day proves nonzero compounding and variance.
            // next_day preserves preinserted rows, then captures them normally.
            sqlx::query("INSERT INTO stock_daily SELECT $1::date::timestamp,code,open,high,low,11,volume,openinterest,amount,adj_factor,turnover,totalcapital,floatcapital,pe_ttm,pe,pb FROM stock_daily WHERE time=$2")
                .bind(base.session_date + chrono::Duration::days(offset as i64))
                .bind(base.session_date.and_hms_opt(0,0,0).unwrap()).execute(pool).await.unwrap();
        }
        let next = next_day(pool, &store, &sources, &base, offset as i64, true).await;
        let report = store
            .theme_run(next.evidence_run_id)
            .await
            .unwrap()
            .report_id;
        calendar = store.report_request(report).await.unwrap().calendar;
        selected.push(
            serde_json::json!({"evidence_run_id":next.evidence_run_id,"as_of":next.context.as_of}),
        );
    }
    let history: HistoryRunRequest = serde_json::from_value(serde_json::json!({
        "intent_key":"synthetic-market-wide-history","sources":selected,"calendar":calendar,
    }))
    .unwrap();
    let parent = store.create_history_job(&history).await.unwrap().id;
    for day in 1..=days {
        drive_to(&store, parent, day).await;
    }
    let research = super::research_sources::request(&[view(
        &store,
        parent,
        days - 1,
        history.sources[days - 1].as_of,
    )
    .await]);
    let job = store.create_research_job(&research).await.unwrap();
    let result = finish_research(&store, job.id).await;
    (store, result)
}

#[sqlx::test(migrations = "./migrations")]
async fn comparison_market_sources_wide_window_computes_three_fields_and_keeps_rejected_denominator(
    pool: PgPool,
) {
    let (store, original) = wide(&pool, false, 21).await;
    let req = request(&original);
    let before = old_products(&pool).await;
    let first = store.comparison_market_day(&req, 0).await.unwrap();
    let initial = &first.reports()[0];
    assert_eq!(initial.feature_hashes.len(), 160);
    assert_eq!(initial.coverage.observed_rows, 159);
    assert_eq!(initial.coverage.valid_returns, 157);
    let rejected = initial
        .roster
        .iter()
        .find(|r| r.observation.security_id == "000002.SZ")
        .unwrap();
    assert!(rejected.rejection.is_some());
    // The rejected code 2 is row 961; later current-day codes cross page 1024.
    assert_eq!(rejected.reference.member_ordinal, 961);
    assert!(
        initial
            .roster
            .iter()
            .any(|r| r.reference.member_ordinal >= 1024)
    );
    assert!(rejected.observation.adjusted_change.is_none());
    assert!(
        initial
            .roster
            .iter()
            .all(|r| r.observation.security_id != "000004.SZ")
    );
    let middle = store.comparison_market_day(&req, 5).await.unwrap();
    assert!(
        matches!(&middle.features().unwrap().cells[0].value, ComparisonFeatureValue::Observed { value } if value == "0")
    );
    assert!(matches!(
        &middle.features().unwrap().cells[1].value,
        ComparisonFeatureValue::Missing { .. }
    ));
    let last = store.comparison_market_day(&req, 20).await.unwrap();
    assert_eq!(last.reports().len(), 20);
    assert_eq!(last.market_input().unwrap().selected_sessions.len(), 21);
    let features = last.features().unwrap();
    assert_eq!(features.days.len(), 20);
    assert!(
        features
            .days
            .iter()
            .all(|d| d.coverage.expected == Some(159) && d.coverage.covered == 157)
    );
    for (cell, expected) in features.cells.iter().zip(["0.1", "0.1", "0.000475"]) {
        assert!(
            matches!(&cell.value, ComparisonFeatureValue::Observed { value } if value == expected)
        );
    }
    assert_eq!(
        last.content_hash(),
        store
            .comparison_market_day(&req, 20)
            .await
            .unwrap()
            .content_hash()
    );
    assert_eq!(
        first.content_hash(),
        store
            .comparison_market_day(&req, 0)
            .await
            .unwrap()
            .content_hash()
    );
    super::comparison_feature_sources::assert_price_market(&store, &original, 0).await;
    super::comparison_feature_sources::assert_price_market(&store, &original, 20).await;
    assert_eq!(old_products(&pool).await, before);
}

#[sqlx::test(migrations = "./migrations")]
async fn comparison_market_sources_partial_scope_keeps_unknown_denominator(pool: PgPool) {
    let (store, original) = wide(&pool, true, 1).await;
    let value = store
        .comparison_market_day(&request(&original), 0)
        .await
        .unwrap();
    let features = value.features().unwrap();
    assert_eq!(features.days[0].observed_rows, 159);
    assert_eq!(features.days[0].coverage.covered, 157);
    assert_eq!(features.days[0].coverage.expected, None);
    assert!(
        matches!(&features.days[0].value, ComparisonFeatureValue::Missing { reason } if reason == "market_denominator_unknown")
    );
    super::comparison_feature_sources::assert_price_market(&store, &original, 0).await;
}

#[sqlx::test(migrations = "./migrations")]
async fn comparison_market_sources_reject_locally_rehashed_feature_and_missing_row(pool: PgPool) {
    let (store, _, id) = registered(&pool).await;
    let req = request(&finish_research(&store, id).await);
    let original = store.comparison_market_day(&req, 0).await.unwrap();
    let report = &original.reports()[0];
    let code = "000006.SZ";
    let body: serde_json::Value = sqlx::query_scalar(
        "SELECT content FROM daily_security_feature WHERE run_id=$1 AND security_id=$2",
    )
    .bind(report.report.market_run_id)
    .bind(code)
    .fetch_one(&pool)
    .await
    .unwrap();
    let mut changed: SecurityFeature = serde_json::from_value(body.clone()).unwrap();
    let hash = content_hash(&changed).unwrap();
    changed.price_return.adjusted_change = Some("0.123".into());
    sqlx::query("ALTER TABLE daily_security_feature DISABLE TRIGGER USER")
        .execute(&pool)
        .await
        .unwrap();
    sqlx::query("UPDATE daily_security_feature SET content=$3,content_hash=$4 WHERE run_id=$1 AND security_id=$2")
        .bind(report.report.market_run_id).bind(code).bind(serde_json::to_value(changed.clone()).unwrap()).bind(content_hash(&changed).unwrap()).execute(&pool).await.unwrap();
    domain(
        store.comparison_market_day(&req, 0).await.unwrap_err(),
        "context_conflict",
        "research_market_output_manifest",
    );
    domain(
        store
            .comparison_price_market_day(&req, 0)
            .await
            .unwrap_err(),
        "context_conflict",
        "research_market_output_manifest",
    );
    sqlx::query("UPDATE daily_security_feature SET content=$3,content_hash=$4 WHERE run_id=$1 AND security_id=$2")
        .bind(report.report.market_run_id).bind(code).bind(body).bind(hash).execute(&pool).await.unwrap();
    assert_eq!(
        original.content_hash(),
        store
            .comparison_market_day(&req, 0)
            .await
            .unwrap()
            .content_hash()
    );
    sqlx::query("DELETE FROM daily_security_feature WHERE run_id=$1 AND security_id=$2")
        .bind(report.report.market_run_id)
        .bind(code)
        .execute(&pool)
        .await
        .unwrap();
    assert!(store.comparison_market_day(&req, 0).await.is_err());
    assert!(store.comparison_price_market_day(&req, 0).await.is_err());
}

#[sqlx::test(migrations = "./migrations")]
async fn comparison_market_sources_reject_changed_rejection_and_locally_consistent_input_key(
    pool: PgPool,
) {
    use dx::application::comparison_feature_sources::ComparisonFeatureRepository;
    let (store, original) = wide(&pool, false, 1).await;
    let req = request(&original);
    let frozen = store.comparison_market_day(&req, 0).await.unwrap();
    let row = frozen.reports()[0]
        .roster
        .iter()
        .find(|r| r.rejection.is_some())
        .unwrap();
    let unit = row.reference.input_unit_id;
    let ordinal = row.reference.member_ordinal as i32;
    sqlx::query("ALTER TABLE direct_input_rejection DISABLE TRIGGER USER")
        .execute(&pool)
        .await
        .unwrap();
    sqlx::query("UPDATE direct_input_rejection SET reason='synthetic changed evidence' WHERE unit_id=$1 AND ordinal=$2").bind(unit).bind(ordinal).execute(&pool).await.unwrap();
    domain(
        store.comparison_market_day(&req, 0).await.unwrap_err(),
        "context_conflict",
        "comparison_market_input_page",
    );
    domain(
        store.comparison_feature_day(&req, 0).await.unwrap_err(),
        "context_conflict",
        "comparison_market_input_page",
    );
    sqlx::query("UPDATE direct_input_rejection SET reason=$3 WHERE unit_id=$1 AND ordinal=$2")
        .bind(unit)
        .bind(ordinal)
        .bind(&row.rejection.as_ref().unwrap().reason)
        .execute(&pool)
        .await
        .unwrap();
    assert_eq!(
        frozen.content_hash(),
        store
            .comparison_market_day(&req, 0)
            .await
            .unwrap()
            .content_hash()
    );
    let mut key: InputKey = serde_json::from_value(
        sqlx::query_scalar::<_, serde_json::Value>(
            "SELECT source_key FROM direct_input_member WHERE unit_id=$1 AND ordinal=$2",
        )
        .bind(unit)
        .bind(ordinal)
        .fetch_one(&pool)
        .await
        .unwrap(),
    )
    .unwrap();
    if let InputKey::Market(k) = &mut key {
        k.code = "000002.SH".into();
    }
    sqlx::query("ALTER TABLE direct_input_member DISABLE TRIGGER USER")
        .execute(&pool)
        .await
        .unwrap();
    sqlx::query(
        "UPDATE direct_input_member SET source_key=$3,key_hash=$4 WHERE unit_id=$1 AND ordinal=$2",
    )
    .bind(unit)
    .bind(ordinal)
    .bind(serde_json::to_value(&key).unwrap())
    .bind(content_hash(&key).unwrap())
    .execute(&pool)
    .await
    .unwrap();
    assert!(store.comparison_market_day(&req, 0).await.is_err());
    assert!(store.comparison_feature_day(&req, 0).await.is_err());
}

pub(super) async fn assert_empty(store: &PgStore, original: &ResearchView) {
    let value = store
        .comparison_market_day(&request(original), 0)
        .await
        .unwrap();
    assert!(value.candidates().is_empty());
    assert!(value.reports()[0].roster.is_empty());
    assert_eq!(value.reports()[0].coverage.observed_rows, 0);
    assert!(
        value
            .features()
            .unwrap()
            .cells
            .iter()
            .all(|c| matches!(c.value, ComparisonFeatureValue::Missing { .. }))
    );
}
