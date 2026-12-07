use dx::{
    application::{decoding::decode_record, ingestion::ingest_page},
    domain::{
        record::{Payload, PriceBasis},
        time::{Mode, availability},
    },
    infrastructure::{
        facts::PgStore, market_capture::CaptureRequest, market_source::*,
        source_database::connect_readonly,
    },
};

fn sample() -> serde_json::Value {
    serde_json::json!({"time":"2026-11-16T00:00:00", "code":"000001.SZ",
        "open":"12.06","high":"12.3","low":"12.05","close":"12.3",
        "volume":"217012966","amount":"2645742573.89","adj_factor":"162.9459164058",
        "float8_bits":{"open":"40281eb851eb851f"}})
}

#[test]
fn unadjusted_mapping_preserves_prices_units_source_evidence_and_time_boundaries() {
    let raw = sample().to_string();
    let observed = "2026-11-18T08:00:00Z".parse().unwrap();
    let record = decode_record(&map_daily(&raw, observed).unwrap()).unwrap();
    record.validate().unwrap();
    assert_eq!(record.raw_payload.text, raw);
    assert!(record.source_order.is_none());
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
    assert_eq!(
        availability(Mode::Exploratory, &record.times, 0)
            .unwrap()
            .at,
        Some("2026-11-16T07:00:00Z".parse().unwrap())
    );
    assert!(record.times.version_published_at.trusted().is_none());
    let Payload::MarketBar(bar) = record.fact else {
        panic!()
    };
    assert_eq!(bar.price_basis, PriceBasis::Raw);
    assert_eq!(bar.open.to_string(), "12.06");
    assert_eq!(bar.close.to_string(), "12.3");
    assert_eq!(bar.volume.to_string(), "217012966");
    assert_eq!(bar.amount.to_string(), "2645742573.89");
    assert_eq!(bar.amount_unit.currency, "CNY");
    assert_eq!(bar.amount_unit.multiplier.to_string(), "1");
    assert_eq!(
        bar.interval_start,
        "2026-11-16T01:15:00Z"
            .parse::<chrono::DateTime<chrono::Utc>>()
            .unwrap()
    );
    assert_eq!(
        bar.interval_end,
        "2026-11-16T07:00:00Z"
            .parse::<chrono::DateTime<chrono::Utc>>()
            .unwrap()
    );
    for (code, exchange) in [
        ("600000.SH", "SSE"),
        ("000001.SZ", "SZSE"),
        ("920001.BJ", "BSE"),
    ] {
        let mut row = sample();
        row["code"] = code.into();
        let mapped = map_daily(&row.to_string(), observed).unwrap();
        assert_eq!(mapped["payload"]["exchange"], exchange);
    }
}

#[test]
fn bad_decimals_remain_in_evidence_and_bad_identities_do_not_become_bars() {
    let observed = "2026-11-18T08:00:00Z".parse().unwrap();
    for value in [
        serde_json::Value::Null,
        "NaN".into(),
        "12.00000000001".into(),
        "1e-11".into(),
    ] {
        let mut row = sample();
        row["open"] = value;
        let raw = row.to_string();
        let mapped = map_daily(&raw, observed).unwrap();
        assert_eq!(mapped["raw_payload"]["text"], raw);
        assert_eq!(decode_record(&mapped).unwrap_err().code, "invalid_decimal");
    }
    // PostgreSQL float8::text scientific notation within exact precision bounds is expanded safely.
    let mut sci = sample();
    sci["low"] = "5e-05".into();
    let raw_sci = sci.to_string();
    let mapped_sci = map_daily(&raw_sci, observed).unwrap();
    assert_eq!(mapped_sci["raw_payload"]["text"], raw_sci);
    let rec = decode_record(&mapped_sci).unwrap();
    let Payload::MarketBar(bar) = rec.fact else {
        panic!()
    };
    assert_eq!(bar.low.to_string(), "0.00005");
    for (field, value) in [
        ("time", "2026-11-16T09:30:00"),
        ("time", "2019-12-31T00:00:00"),
        ("code", "000001.US"),
    ] {
        let mut row = sample();
        row[field] = value.into();
        assert!(map_daily(&row.to_string(), observed).is_err());
    }
}

#[sqlx::test]
async fn readonly_import_preserves_precision_resumes_and_quarantines_bad_rows(pool: sqlx::PgPool) {
    sqlx::raw_sql("CREATE TABLE stock_daily(time timestamp NOT NULL,code text NOT NULL,open float8,high float8,low float8,close float8,volume bigint,openinterest bigint,amount float8,adj_factor float8,turnover float8,totalcapital float8,floatcapital float8,pe_ttm float8,pe float8,pb float8,PRIMARY KEY(time,code)); INSERT INTO stock_daily(time,code,open,high,low,close,volume,amount,adj_factor) VALUES ('2026-11-16','000001.SZ',0.1,0.3,0.1,0.2,9007199254740993,123456789.12345679,162.9459164058),('2026-11-16','600000.SH',1,2,1,2,123,246,1),('2026-11-17','000001.SZ',2,3,2,3,456,1368,2)").execute(&pool).await.unwrap();
    let source = connect_readonly((*pool.connect_options()).clone())
        .await
        .unwrap();
    assert!(
        sqlx::query("DELETE FROM stock_daily")
            .execute(&source)
            .await
            .is_err()
    );
    let store = PgStore::new(pool.clone());
    let mut request = CaptureRequest {
        from: "2026-11-16".parse().unwrap(),
        to: "2026-11-18".parse().unwrap(),
        limit: 1,
        after: None,
    };
    let before: chrono::DateTime<chrono::Utc> = sqlx::query_scalar("SELECT clock_timestamp()")
        .fetch_one(&pool)
        .await
        .unwrap();
    let first = ingest_page(&store, fetch_page(&source, &request).await.unwrap())
        .await
        .unwrap();
    assert_eq!(first.accepted, 1, "{first:?}");
    assert!(!first.exhausted);
    assert_eq!(first.status, "partial");
    let stored: (
        String,
        Option<String>,
        String,
        String,
        String,
        chrono::DateTime<chrono::Utc>,
    ) = sqlx::query_as(
        "SELECT normalized_evidence#>>'{payload,price_basis,kind}',
                    normalized_evidence#>>'{payload,price_basis,factor_version}',
                    normalized_evidence#>>'{payload,open}',
                    normalized_evidence#>>'{payload,volume}',
                    normalized_evidence#>>'{payload,amount}',
                    ingested_at
             FROM fact_version WHERE id=$1",
    )
    .bind(first.revision_ids[0])
    .fetch_one(&pool)
    .await
    .unwrap();
    assert_eq!(
        (&stored.0, &stored.1, &stored.2, &stored.3, &stored.4),
        (
            &"raw".into(),
            &None,
            &"0.1".into(),
            &"9007199254740993".into(),
            &"123456789.12345679".into()
        )
    );
    assert!(stored.5 >= before);
    let repeated = ingest_page(&store, fetch_page(&source, &request).await.unwrap())
        .await
        .unwrap();
    assert_eq!(repeated.duplicate, 1);
    assert_eq!(repeated.revision_ids, first.revision_ids);
    // A newly arrived final bar sorts before the committed checkpoint. A forward
    // cursor cannot see it; restarting the same bounded window must recover it.
    sqlx::query("INSERT INTO stock_daily(time,code,open,high,low,close,volume,amount) VALUES ('2026-11-16','000000.SZ',1,2,1,2,123,246)")
        .execute(&pool).await.unwrap();
    resume(&pool, first.batch_id, &mut request).await.unwrap();
    let checkpoint = request.after.clone();
    let mut failed = empty_page(&request).unwrap();
    failed.collection_error = Some("transport".into());
    let failed = ingest_page(&store, failed).await.unwrap();
    assert_eq!(failed.status, "failed");
    assert!(!failed.exhausted);
    resume(&pool, failed.batch_id, &mut request).await.unwrap();
    assert_eq!(request.after, checkpoint);
    let second = ingest_page(&store, fetch_page(&source, &request).await.unwrap())
        .await
        .unwrap();
    assert_eq!(second.checkpoint.as_ref().unwrap().key, "600000.SH");
    resume(&pool, second.batch_id, &mut request).await.unwrap();
    let third = ingest_page(&store, fetch_page(&source, &request).await.unwrap())
        .await
        .unwrap();
    assert_eq!(third.accepted, 1);
    assert!(third.exhausted);
    resume(&pool, third.batch_id, &mut request).await.unwrap();
    let empty = ingest_page(&store, fetch_page(&source, &request).await.unwrap())
        .await
        .unwrap();
    assert!(empty.exhausted);
    assert_eq!(empty.accepted, 0);
    assert_eq!(empty.status, "partial");
    assert_eq!(empty.coverage_limitation.as_deref(), Some(LIMITATION));
    let mut wrong = request.clone();
    wrong.from = "2026-11-15".parse().unwrap();
    assert_eq!(
        resume(&pool, first.batch_id, &mut wrong)
            .await
            .unwrap_err()
            .code(),
        "context_conflict"
    );
    // Fault injection: contradictory data must retain the old evidence. The
    // stable-final contract does not authorize silent replacement if violated.
    sqlx::raw_sql("UPDATE stock_daily SET close=0.25 WHERE code='000001.SZ' AND time='2026-11-16'; INSERT INTO stock_daily(time,code,open,high,low,close,volume,amount) VALUES ('2026-11-16','000002.SZ',NULL,2,1,2,0,0),('2026-11-16','000003.SZ',0.123456789012,2,0.1,2,0,0)").execute(&pool).await.unwrap();
    request.after = None;
    request.limit = 32;
    let rescan = ingest_page(&store, fetch_page(&source, &request).await.unwrap())
        .await
        .unwrap();
    assert_eq!(
        (rescan.accepted, rescan.duplicate, rescan.quarantined),
        (2, 2, 2)
    );
    assert_eq!(
        sqlx::query_scalar::<_, i64>(
            "SELECT count(*) FROM fact_version
             WHERE fact_kind='market_bar' AND normalized_evidence#>>'{payload,security_id}'='000000.SZ'"
        )
        .fetch_one(&pool)
        .await
        .unwrap(),
        1
    );
    let old_close: String = sqlx::query_scalar(
        "SELECT normalized_evidence#>>'{payload,close}' FROM fact_version WHERE id=$1",
    )
    .bind(first.revision_ids[0])
    .fetch_one(&pool)
    .await
    .unwrap();
    assert_eq!(old_close, "0.2");
    let invalid: Vec<String> = sqlx::query_scalar(
        "SELECT item->>'raw_record'
         FROM ingestion_batch, jsonb_array_elements(quarantine_items) WITH ORDINALITY AS q(item, ord)
         WHERE id=$1 ORDER BY q.ord",
    )
            .bind(rescan.batch_id)
            .fetch_all(&pool)
            .await
            .unwrap();
    assert_eq!(invalid.len(), 2);
    for text in invalid {
        let value: serde_json::Value = serde_json::from_str(&text).unwrap();
        assert!(
            value["raw_payload"]["text"]
                .as_str()
                .unwrap()
                .contains("float8_bits")
        );
    }
    source.close().await;
}

#[sqlx::test]
async fn final_daily_parser_upgrade_preserves_raw_capture_and_old_interpretation(
    pool: sqlx::PgPool,
) {
    use dx::{
        application::ingestion::ingest_one,
        domain::{policy::raw_hash, time::TimeEvidence},
    };
    let store = PgStore::new(pool.clone());
    let raw = sample().to_string();
    let observed = "2026-11-18T08:00:00Z".parse().unwrap();
    let final_record = decode_record(&map_daily(&raw, observed).unwrap()).unwrap();
    let mut old = final_record.clone();
    old.parser_version = "stock-daily-raw-row-v1".into();
    old.times.version_published_at = TimeEvidence::Missing {
        reason: "source daily version publication absent; bar date is not publication".into(),
    };
    let old = ingest_one(&store, old).await.unwrap();
    let evidence: (
        uuid::Uuid,
        chrono::DateTime<chrono::Utc>,
        String,
        serde_json::Value,
    ) = sqlx::query_as(
        "SELECT source_version_id,ingested_at,content_hash,normalized_evidence
             FROM fact_version WHERE id=$1",
    )
    .bind(old.revision_id)
    .fetch_one(&pool)
    .await
    .unwrap();
    let upgraded = ingest_one(&store, final_record.clone()).await.unwrap();
    assert_ne!(upgraded.revision_id, old.revision_id);
    let current: (uuid::Uuid, chrono::DateTime<chrono::Utc>, String) = sqlx::query_as(
        "SELECT source_version_id,ingested_at,raw_hash FROM fact_version WHERE id=$1",
    )
    .bind(upgraded.revision_id)
    .fetch_one(&pool)
    .await
    .unwrap();
    assert_eq!((current.0, current.1), (evidence.0, evidence.1));
    assert_eq!(current.2, raw_hash(raw.as_bytes()));
    let unchanged: (String, serde_json::Value) =
        sqlx::query_as("SELECT content_hash,normalized_evidence FROM fact_version WHERE id=$1")
            .bind(old.revision_id)
            .fetch_one(&pool)
            .await
            .unwrap();
    assert_eq!(unchanged, (evidence.2, evidence.3));
    assert!(ingest_one(&store, final_record).await.unwrap().duplicate);
}
