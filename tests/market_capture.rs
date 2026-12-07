use dx::infrastructure::{market_capture::*, source_database::connect_readonly};
use sqlx::PgPool;

#[sqlx::test]
async fn batch_failure_rolls_back_capture_and_resume_checkpoint(pool: PgPool) {
    sqlx::raw_sql("CREATE TABLE stock_daily(time timestamp,code text,open float8,high float8,low float8,close float8,volume bigint,openinterest bigint,amount float8,adj_factor float8,turnover float8,totalcapital float8,floatcapital float8,pe_ttm float8,pe float8,pb float8); INSERT INTO stock_daily(time,code,open) VALUES ('2026-11-16','000001.SZ',0.1); CREATE TRIGGER test_reject_batch BEFORE INSERT ON raw_market_batch FOR EACH ROW EXECUTE FUNCTION reject_mutation();")
        .execute(&pool).await.unwrap();
    let source = connect_readonly((*pool.connect_options()).clone())
        .await
        .unwrap();
    let request = CaptureRequest {
        from: "2026-11-16".parse().unwrap(),
        to: "2026-11-17".parse().unwrap(),
        limit: 1,
        after: None,
    };
    let page = fetch_page(&source, &request).await.unwrap();
    assert!(persist(&pool, &request, Ok(page.clone())).await.is_err());
    let counts:(i64,i64,i64)=sqlx::query_as("SELECT (SELECT count(*) FROM raw_market_capture),(SELECT count(*) FROM raw_market_batch),(SELECT count(*) FROM raw_market_batch_member)").fetch_one(&pool).await.unwrap();
    assert_eq!(counts, (0, 0, 0));
    sqlx::query("DROP TRIGGER test_reject_batch ON raw_market_batch")
        .execute(&pool)
        .await
        .unwrap();
    let retried = persist(&pool, &request, Ok(page)).await.unwrap();
    assert_eq!(retried.accepted, 1);
    assert_eq!(retried.duplicate, 0);
    assert_eq!(retried.checkpoint.unwrap().code, "000001.SZ");
    source.close().await;
}

#[sqlx::test]
async fn raw_capture_retains_exact_evidence_and_isolated_from_normalized_facts(pool: PgPool) {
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
    let mut request = CaptureRequest {
        from: "2026-11-16".parse().unwrap(),
        to: "2026-11-18".parse().unwrap(),
        limit: 1,
        after: None,
    };
    let first = persist(&pool, &request, fetch_page(&source, &request).await)
        .await
        .unwrap();
    assert_eq!(first.accepted, 1);
    assert!(!first.exhausted);
    assert_eq!(first.status, "partial");
    let raw: String = sqlx::query_scalar("SELECT raw_payload FROM raw_market_capture WHERE id=$1")
        .bind(first.capture_ids[0])
        .fetch_one(&pool)
        .await
        .unwrap();
    let value: serde_json::Value = serde_json::from_str(&raw).unwrap();
    assert_eq!(value["open"], "0.1");
    assert_eq!(value["volume"], "9007199254740993");
    assert_eq!(value["float8_bits"]["open"], "3fb999999999999a");
    assert_eq!(value["float8_bits"]["amount"],sqlx::query_scalar::<_,String>("SELECT encode(float8send(amount),'hex') FROM stock_daily WHERE code='000001.SZ' ORDER BY time LIMIT 1").fetch_one(&pool).await.unwrap());
    assert!(value["turnover"].is_null());
    assert!(value.get("price_basis").is_none());
    let (a, b) = tokio::join!(
        persist(&pool, &request, fetch_page(&source, &request).await),
        persist(&pool, &request, fetch_page(&source, &request).await)
    );
    assert_eq!(a.unwrap().duplicate, 1);
    assert_eq!(b.unwrap().capture_ids, first.capture_ids);
    resume(&pool, first.batch_id, &mut request).await.unwrap();
    let second = persist(&pool, &request, fetch_page(&source, &request).await)
        .await
        .unwrap();
    assert_eq!(second.checkpoint.as_ref().unwrap().code, "600000.SH");
    resume(&pool, second.batch_id, &mut request).await.unwrap();
    let third = persist(&pool, &request, fetch_page(&source, &request).await)
        .await
        .unwrap();
    assert!(third.exhausted);
    resume(&pool, third.batch_id, &mut request).await.unwrap();
    let empty = persist(&pool, &request, fetch_page(&source, &request).await)
        .await
        .unwrap();
    assert_eq!(empty.accepted, 0);
    assert!(empty.exhausted);
    assert_eq!(empty.checkpoint, third.checkpoint);
    assert_eq!(empty.coverage_limitation, LIMITATION);
    sqlx::query("UPDATE stock_daily SET close=0.25 WHERE code='000001.SZ' AND time='2026-11-16'")
        .execute(&pool)
        .await
        .unwrap();
    request.after = None;
    let changed = persist(&pool, &request, fetch_page(&source, &request).await)
        .await
        .unwrap();
    assert_ne!(changed.capture_ids, first.capture_ids);
    assert_eq!(changed.accepted, 1);
    assert_eq!(
        sqlx::query_scalar::<_, i64>("SELECT count(*) FROM raw_market_capture")
            .fetch_one(&pool)
            .await
            .unwrap(),
        4
    );
    assert_eq!(
        sqlx::query_scalar::<_, i64>("SELECT count(*) FROM source_fact_version")
            .fetch_one(&pool)
            .await
            .unwrap(),
        0
    );
    assert_eq!(
        sqlx::query_scalar::<_, i64>("SELECT count(*) FROM market_bar_version")
            .fetch_one(&pool)
            .await
            .unwrap(),
        0
    );
    assert!(
        sqlx::query("UPDATE raw_market_capture SET raw_payload='changed'")
            .execute(&pool)
            .await
            .is_err()
    );
    assert!(
        sqlx::query("DELETE FROM raw_market_batch")
            .execute(&pool)
            .await
            .is_err()
    );
    let mut wrong = request.clone();
    wrong.to = "2026-11-19".parse().unwrap();
    assert!(resume(&pool, first.batch_id, &mut wrong).await.is_err());
    source.close().await;
    let failed = persist(&pool, &request, fetch_page(&source, &request).await)
        .await
        .unwrap();
    assert_eq!(failed.status, "failed");
    assert_eq!(failed.error_code.as_deref(), Some("transport"));
    assert_eq!(failed.checkpoint, request.after);
    assert!(!failed.exhausted);
}
