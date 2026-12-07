use dx::{
    domain::{
        record::Payload,
        time::{Mode, availability},
    },
    infrastructure::calendar_source::*,
};

#[sqlx::test]
async fn bounded_calendar_import_is_readonly_idempotent_and_missing_dates_fail(pool: sqlx::PgPool) {
    use dx::{
        application::ingestion::ingest_page,
        infrastructure::{facts::PgStore, source_database::connect_readonly},
    };
    sqlx::raw_sql("CREATE TABLE tradingdays(days date PRIMARY KEY,tradingdays date,updated_at timestamptz); INSERT INTO tradingdays VALUES ('2026-11-13','2026-11-13','2026-06-01Z'),('2026-11-14',NULL,'2026-06-01Z'),('2026-11-15',NULL,'2026-06-01Z'),('2026-11-16','2026-11-16','2026-06-01Z')").execute(&pool).await.unwrap();
    let source = connect_readonly((*pool.connect_options()).clone())
        .await
        .unwrap();
    assert!(
        sqlx::query("DELETE FROM tradingdays")
            .execute(&source)
            .await
            .is_err()
    );
    let window = CalendarWindow {
        from: "2026-11-13".parse().unwrap(),
        to: "2026-11-17".parse().unwrap(),
    };
    let page = fetch_page(&source, &window).await.unwrap();
    assert_eq!(page.records.len(), 12);
    assert_eq!(
        page.coverage_start,
        "2026-11-12T16:00:00Z"
            .parse::<chrono::DateTime<chrono::Utc>>()
            .unwrap()
    );
    let store = PgStore::new(pool.clone());
    let first = ingest_page(&store, page).await.unwrap();
    assert_eq!(first.accepted, 12);
    assert!(first.exhausted);
    assert_eq!(first.status, "partial");
    assert_eq!(first.coverage_limitation.as_deref(), Some(LIMITATION));
    let repeated = ingest_page(&store, fetch_page(&source, &window).await.unwrap())
        .await
        .unwrap();
    assert_eq!(repeated.duplicate, 12);
    assert_eq!(repeated.revision_ids, first.revision_ids);
    let counts: (i64, i64) = sqlx::query_as(
        "SELECT count(*) FILTER (WHERE (normalized_evidence#>>'{payload,is_open}')::boolean),
                count(*) FILTER (WHERE NOT (normalized_evidence#>>'{payload,is_open}')::boolean)
         FROM fact_version WHERE fact_kind='calendar'",
    )
    .fetch_one(&pool)
    .await
    .unwrap();
    assert_eq!(counts, (6, 6));
    assert_eq!(
        sqlx::query_scalar::<_, i64>(
            "SELECT coalesce(sum(jsonb_array_length(normalized_evidence#>'{payload,sessions}')),0)
             FROM fact_version WHERE fact_kind='calendar'"
        )
        .fetch_one(&pool)
        .await
        .unwrap(),
        24
    );
    sqlx::query("DELETE FROM tradingdays WHERE days='2026-11-15'")
        .execute(&pool)
        .await
        .unwrap();
    assert_eq!(
        fetch_page(&source, &window).await.unwrap_err().code(),
        "capability_missing"
    );
    let mut failed = window.empty_page();
    failed.collection_error = Some("capability_missing".into());
    let failed = ingest_page(&store, failed).await.unwrap();
    assert_eq!(failed.status, "failed");
    assert_eq!(failed.accepted, 0);
    assert!(
        !sqlx::query_scalar::<_, bool>("SELECT exhausted FROM ingestion_batch WHERE id=$1")
            .bind(failed.batch_id)
            .fetch_one(&pool)
            .await
            .unwrap()
    );
    assert_eq!(
        sqlx::query_scalar::<_, i64>(
            "SELECT count(*) FROM fact_version WHERE fact_kind='calendar'"
        )
        .fetch_one(&pool)
        .await
        .unwrap(),
        12
    );
    let excessive = CalendarWindow {
        from: "2026-11-01".parse().unwrap(),
        to: "2026-11-09".parse().unwrap(),
    };
    assert!(fetch_page(&source, &excessive).await.is_err());
    source.close().await;
}

#[test]
fn historical_multi_year_dates_2020_to_2030_are_unlocked() {
    let observed = "2026-11-18T08:00:00Z".parse().unwrap();
    for date in [
        "2020-01-02",
        "2021-06-15",
        "2024-09-24",
        "2026-11-16",
        "2030-01-02",
    ] {
        let raw = format!(
            r#"{{"days":"{date}","tradingdays":"{date}","updated_at":"2026-06-01T00:00:00Z"}}"#
        );
        let record = normalize_day(&raw, "SSE", observed).unwrap();
        assert_eq!(record.logical_fact_id, format!("SSE:{date}"));
    }
}

#[test]
fn regular_sessions_have_lunch_break_and_close_at_fifteen_without_forging_publication() {
    let raw =
        r#"{"days":"2026-11-16","tradingdays":"2026-11-16","updated_at":"2026-06-01T00:00:00Z"}"#;
    let observed = "2026-11-18T08:00:00Z".parse().unwrap();
    for exchange in ["SSE", "SZSE", "BSE"] {
        let record = normalize_day(raw, exchange, observed).unwrap();
        assert_eq!(
            availability(Mode::StrictLive, &record.times, 0).unwrap().at,
            Some(observed)
        );
        assert_eq!(
            availability(Mode::HistoricalPublic, &record.times, 0)
                .unwrap()
                .at,
            None
        );
        let evidence: serde_json::Value = serde_json::from_str(&record.raw_payload.text).unwrap();
        assert_eq!(evidence["source_row"], raw);
        assert_eq!(evidence["session_contract"], SESSION_CONTRACT);
        let Payload::Calendar(calendar) = record.fact else {
            panic!()
        };
        assert_eq!(
            calendar.close(),
            Some("2026-11-16T07:00:00Z".parse().unwrap())
        );
        assert_eq!(calendar.sessions.len(), 4);
        assert_eq!(
            calendar.sessions[0].start,
            "2026-11-16T01:15:00Z"
                .parse::<chrono::DateTime<chrono::Utc>>()
                .unwrap()
        );
        let lunch: chrono::DateTime<chrono::Utc> = "2026-11-16T04:00:00Z".parse().unwrap();
        let after_close: chrono::DateTime<chrono::Utc> = "2026-11-16T07:10:00Z".parse().unwrap();
        for at in [lunch, after_close] {
            assert!(
                !calendar
                    .sessions
                    .iter()
                    .any(|s| s.start <= at && at < s.end)
            );
        }
    }
}

#[test]
fn dates_come_from_source_and_rule_range_cannot_be_silently_extended() {
    let observed = "2026-11-18T08:00:00Z".parse().unwrap();
    // A weekday closure is honored instead of a weekday heuristic.
    let closed = r#"{"days":"2026-10-01","tradingdays":null,"updated_at":null}"#;
    let Payload::Calendar(calendar) = normalize_day(closed, "SSE", observed).unwrap().fact else {
        panic!()
    };
    assert!(!calendar.is_open);
    assert!(calendar.sessions.is_empty());
    assert_eq!(calendar.close(), None);
    assert!(normalize_day(closed, "NYSE", observed).is_err());
    let contradiction = r#"{"days":"2026-11-16","tradingdays":"2026-11-17","updated_at":null}"#;
    assert!(normalize_day(contradiction, "SSE", observed).is_err());
    let unlocked_2020 = r#"{"days":"2020-01-02","tradingdays":"2020-01-02","updated_at":null}"#;
    assert!(normalize_day(unlocked_2020, "SSE", observed).is_ok());
    let old = r#"{"days":"2019-12-31","tradingdays":"2019-12-31","updated_at":null}"#;
    assert_eq!(
        normalize_day(old, "SSE", observed).unwrap_err().code,
        "capability_missing"
    );
}
