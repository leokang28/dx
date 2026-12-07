use dx::{
    domain::{record::Payload, source_read::DailyReadRequest},
    infrastructure::{
        direct_market::{ReadBudget, read_window, read_with_budget},
        source_database::connect_readonly,
    },
};
use sqlx::PgPool;
use std::time::Duration;

fn request() -> DailyReadRequest {
    DailyReadRequest {
        from: "2026-11-16".parse().unwrap(),
        to: "2026-11-18".parse().unwrap(),
        as_of: "2026-11-18T08:00:00Z".parse().unwrap(),
        securities: None,
    }
}
fn small_pages() -> ReadBudget {
    ReadBudget {
        page_size: 1,
        ..Default::default()
    }
}

#[test]
fn cli_validates_scope_before_configuration_and_keeps_target_requirements() {
    let bin = env!("CARGO_BIN_EXE_dx");
    let invalid = std::process::Command::new(bin)
        .env_remove("DATABASE_URL")
        .args([
            "read-market",
            "--from",
            "2026-11-18",
            "--to",
            "2026-11-16",
            "--as-of",
            "2026-11-18T08:00:00Z",
            "--env-file",
            "/missing-dx-config",
        ])
        .output()
        .unwrap();
    assert!(!invalid.status.success());
    let error = String::from_utf8_lossy(&invalid.stderr);
    assert!(error.contains("window"));
    assert!(!error.contains("DATABASE_URL"));
    let missing = std::process::Command::new(bin)
        .env_remove("DATABASE_URL")
        .arg("migrate")
        .output()
        .unwrap();
    assert!(!missing.status.success());
    assert!(String::from_utf8_lossy(&missing.stderr).contains("DATABASE_URL"));
}

#[sqlx::test]
async fn cli_reads_source_without_target_and_outputs_only_bounded_summary(pool: PgPool) {
    use sqlx::ConnectOptions;
    use std::{io::Write, os::unix::fs::OpenOptionsExt};
    fixture(&pool).await;
    let options = pool.connect_options();
    let url = options.to_url_lossy();
    let secret = url.password().unwrap();
    let path = std::env::temp_dir().join(format!("dx-direct-cli-{}.env", uuid::Uuid::new_v4()));
    let mut file = std::fs::OpenOptions::new()
        .create_new(true)
        .write(true)
        .mode(0o600)
        .open(&path)
        .unwrap();
    writeln!(file, "EXTERNAL_DB_HOST={}\nEXTERNAL_DB_PORT={}\nEXTERNAL_DB_USERNAME={}\nEXTERNAL_DB_DATABASE={}\nEXTERNAL_DB_PASSWORD={}", options.get_host(), options.get_port(), options.get_username(), options.get_database().unwrap(), secret).unwrap();
    drop(file);
    let run = |extra: &[&str]| {
        std::process::Command::new(env!("CARGO_BIN_EXE_dx"))
            .env_remove("DATABASE_URL")
            .args([
                "read-market",
                "--from",
                "2026-11-16",
                "--to",
                "2026-11-18",
                "--as-of",
                "2026-11-18T08:00:00Z",
                "--env-file",
            ])
            .arg(&path)
            .args(extra)
            .output()
            .unwrap()
    };
    let output = run(&[]);
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    let json: serde_json::Value = serde_json::from_slice(&output.stdout).unwrap();
    assert_eq!(json["summary"]["scanned"], 3);
    assert!(json.get("accepted").is_none());
    assert!(!String::from_utf8_lossy(&output.stdout).contains(secret));
    assert!(!String::from_utf8_lossy(&output.stderr).contains(secret));
    let filtered = run(&["--securities", "600000.SH"]);
    assert!(filtered.status.success());
    let filtered: serde_json::Value = serde_json::from_slice(&filtered.stdout).unwrap();
    assert_eq!(filtered["summary"]["scanned"], 1);
    sqlx::query("DROP TABLE stock_daily")
        .execute(&pool)
        .await
        .unwrap();
    let failed = run(&[]);
    assert!(!failed.status.success());
    assert!(failed.stdout.is_empty());
    let error = String::from_utf8_lossy(&failed.stderr);
    assert!(error.contains("database operation failed"));
    assert!(!error.contains(secret));
    std::fs::remove_file(path).unwrap();
}
async fn fixture(pool: &PgPool) {
    sqlx::raw_sql("CREATE TABLE stock_daily(time timestamp NOT NULL,code text NOT NULL,open float8,high float8,low float8,close float8,volume bigint,openinterest bigint,amount float8,adj_factor float8,turnover float8,totalcapital float8,floatcapital float8,pe_ttm float8,pe float8,pb float8,PRIMARY KEY(time,code)); INSERT INTO stock_daily(time,code,open,high,low,close,volume,amount,adj_factor) VALUES ('2026-11-16','000001.SZ',0.1,0.3,0.1,0.2,9007199254740993,123456789.12345679,162.9459164058),('2026-11-16','600000.SH',1,2,1,2,0,0,1),('2026-11-17','000001.SZ',2,3,2,3,456,1368,2)").execute(pool).await.unwrap();
}

#[sqlx::test]
async fn pagination_filtering_precision_hashes_and_readonly_no_import(pool: PgPool) {
    fixture(&pool).await;
    let source = connect_readonly((*pool.connect_options()).clone())
        .await
        .unwrap();
    assert!(
        sqlx::query("DELETE FROM stock_daily")
            .execute(&source)
            .await
            .is_err()
    );
    let before = chrono::Utc::now();
    let first = read_with_budget(&source, &request(), small_pages())
        .await
        .unwrap();
    assert_eq!(
        (
            first.summary.scanned,
            first.summary.accepted,
            first.summary.rejected
        ),
        (3, 3, 0)
    );
    assert_eq!(first.summary.pages, 4);
    assert!(first.summary.first_read_at.timestamp_micros() >= before.timestamp_micros());
    assert!(first.summary.first_read_at <= chrono::Utc::now());
    assert!(first.summary.scan_complete);
    assert!(!first.summary.research_eligible);
    let Payload::MarketBar(bar) = &first.accepted[0].record.fact else {
        panic!()
    };
    assert_eq!(bar.open.to_string(), "0.1");
    assert_eq!(bar.volume.to_string(), "9007199254740993");
    assert_eq!(bar.amount.to_string(), "123456789.12345679");
    assert_eq!(
        first.accepted[0].record.times.ingested_at,
        first.summary.first_read_at
    );
    let again = read_window(&source, &request()).await.unwrap();
    assert_eq!(again.summary.content_hash, first.summary.content_hash);
    let mut selected = request();
    selected.securities = Some(["600000.SH".into()].into());
    let filtered = read_window(&source, &selected).await.unwrap();
    assert_eq!(filtered.summary.accepted, 1);
    assert_eq!(filtered.accepted[0].reference.key.code, "600000.SH");
    selected.securities = Some(["920001.BJ".into()].into());
    let empty = read_window(&source, &selected).await.unwrap();
    assert_eq!(empty.summary.scanned, 0);
    assert!(empty.summary.scan_complete);
    let count: i64 = sqlx::query_scalar("SELECT count(*) FROM source_fact_version")
        .fetch_one(&pool)
        .await
        .unwrap();
    assert_eq!(count, 0);
    source.close().await;
}

#[sqlx::test]
async fn invalid_fields_are_accounted_but_bad_keys_and_budget_fail_entire_unit(pool: PgPool) {
    fixture(&pool).await;
    sqlx::raw_sql("UPDATE stock_daily SET open=NULL WHERE code='600000.SH'; UPDATE stock_daily SET open=0.12345678901 WHERE time='2026-11-17'").execute(&pool).await.unwrap();
    let result = read_window(&pool, &request()).await.unwrap();
    assert_eq!(
        (
            result.summary.scanned,
            result.summary.accepted,
            result.summary.rejected
        ),
        (3, 1, 2)
    );
    assert_eq!(result.summary.data_quality, "has_rejections");
    assert!(
        result
            .rejected
            .iter()
            .all(|r| r.error.code == "invalid_decimal"
                && r.error.field == "/payload/open"
                && r.reference.source_content_hash.len() == 64)
    );
    for budget in [
        ReadBudget {
            max_rows: 2,
            ..Default::default()
        },
        ReadBudget {
            max_raw_bytes: 1,
            ..Default::default()
        },
    ] {
        assert_eq!(
            read_with_budget(&pool, &request(), budget)
                .await
                .unwrap_err()
                .code(),
            "capacity_exceeded"
        );
    }
    assert_eq!(
        read_with_budget(
            &pool,
            &request(),
            ReadBudget {
                timeout: Duration::from_nanos(1),
                ..Default::default()
            }
        )
        .await
        .unwrap_err()
        .code(),
        "work_timeout"
    );
    sqlx::query("UPDATE stock_daily SET time='2026-11-17 09:30' WHERE time='2026-11-17'")
        .execute(&pool)
        .await
        .unwrap();
    assert_eq!(
        read_window(&pool, &request()).await.unwrap_err().code(),
        "invalid_schema"
    );
    sqlx::query("UPDATE stock_daily SET code='broken' WHERE time='2026-11-17 09:30'")
        .execute(&pool)
        .await
        .unwrap();
    assert_eq!(
        read_window(&pool, &request()).await.unwrap_err().code(),
        "invalid_schema"
    );
    sqlx::query("DROP TABLE stock_daily")
        .execute(&pool)
        .await
        .unwrap();
    assert_eq!(
        read_window(&pool, &request()).await.unwrap_err().code(),
        "storage_unavailable"
    );
}

#[sqlx::test]
async fn concurrent_insert_between_pages_is_excluded_from_existing_snapshot(pool: PgPool) {
    fixture(&pool).await;
    sqlx::raw_sql("ALTER TABLE stock_daily RENAME TO source_rows;
      CREATE FUNCTION guarded_open(value float8) RETURNS float8 LANGUAGE plpgsql VOLATILE AS $$ BEGIN PERFORM pg_advisory_xact_lock(71421); RETURN value; END $$;
      CREATE VIEW stock_daily AS SELECT time,code,CASE WHEN code='600000.SH' THEN guarded_open(open) ELSE open END AS open,high,low,close,volume,openinterest,amount,adj_factor,turnover,totalcapital,floatcapital,pe_ttm,pe,pb FROM source_rows;").execute(&pool).await.unwrap();
    let mut writer = pool.begin().await.unwrap();
    sqlx::query("SELECT pg_advisory_xact_lock(71421)")
        .execute(&mut *writer)
        .await
        .unwrap();
    let source = connect_readonly((*pool.connect_options()).clone())
        .await
        .unwrap();
    let reader = tokio::spawn(async move {
        let result = read_with_budget(&source, &request(), small_pages()).await;
        source.close().await;
        result
    });
    // Observe the reader at the known-row barrier, without a fixed timing guess.
    tokio::time::timeout(Duration::from_secs(3), async {
        loop {
            let waiting: bool = sqlx::query_scalar("SELECT EXISTS(SELECT 1 FROM pg_locks WHERE locktype='advisory' AND objid=71421 AND NOT granted AND database=(SELECT oid FROM pg_database WHERE datname=current_database()))").fetch_one(&pool).await.unwrap();
            if waiting { break; }
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
    }).await.unwrap();
    sqlx::query("INSERT INTO source_rows(time,code,open,high,low,close,volume,amount) VALUES ('2026-11-17','920001.BJ',1,2,1,2,100,200)").execute(&mut *writer).await.unwrap();
    writer.commit().await.unwrap();
    let old = reader.await.unwrap().unwrap();
    assert_eq!(old.summary.scanned, 3);
    assert!(
        old.accepted
            .iter()
            .all(|r| r.reference.key.code != "920001.BJ")
    );
    let new = read_window(&pool, &request()).await.unwrap();
    assert_eq!(new.summary.scanned, 4);
    assert_ne!(old.summary.content_hash, new.summary.content_hash);
}

#[sqlx::test]
async fn oversized_source_projection_fails_before_it_can_be_used(pool: PgPool) {
    fixture(&pool).await;
    sqlx::raw_sql("ALTER TABLE stock_daily DROP CONSTRAINT stock_daily_pkey; UPDATE stock_daily SET code=repeat('X',1048577) WHERE code='600000.SH'").execute(&pool).await.unwrap();
    assert_eq!(
        read_window(&pool, &request()).await.unwrap_err().code(),
        "capacity_exceeded"
    );
}

#[sqlx::test]
async fn full_unit_normalization_keeps_the_heartbeat_future_pollable(pool: PgPool) {
    fixture(&pool).await;
    sqlx::query("DELETE FROM stock_daily")
        .execute(&pool)
        .await
        .unwrap();
    sqlx::query("INSERT INTO stock_daily(time,code,open,high,low,close,volume,amount,adj_factor) SELECT d,lpad(i::text,6,'0')||'.SZ',1,2,1,2,100,200,1 FROM generate_series('2026-11-16'::timestamp,'2026-11-18'::timestamp,interval '1 day') d CROSS JOIN generate_series(1,10000) i").execute(&pool).await.unwrap();
    let source = connect_readonly((*pool.connect_options()).clone())
        .await
        .unwrap();
    let scope = DailyReadRequest {
        to: "2026-11-19".parse().unwrap(),
        as_of: "2026-11-19T08:00:00Z".parse().unwrap(),
        ..request()
    };
    let work = read_window(&source, &scope);
    tokio::pin!(work);
    let mut ticks = tokio::time::interval(Duration::from_millis(50));
    let mut last = std::time::Instant::now();
    let mut longest = Duration::ZERO;
    loop {
        tokio::select! {
            result=&mut work=>{longest=longest.max(last.elapsed());assert_eq!(result.unwrap().summary.scanned,30000);break;},
            _=ticks.tick()=>{longest=longest.max(last.elapsed());last=std::time::Instant::now();}
        }
    }
    assert!(
        longest < Duration::from_secs(2),
        "normalization blocked heartbeat polling for {longest:?}"
    );
}
