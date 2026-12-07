//! Bounded, read-only evidence for the user-confirmed complete daily source.
//! Last trading dates are observations, never inferred delisting dates.
use chrono::{NaiveDate, NaiveDateTime};
use dx::infrastructure::{security_source::exchange_for_code, source_database};
use sqlx::Row;
use std::{collections::BTreeMap, io::Write, path::Path};

async fn audit(
    pool: &sqlx::PgPool,
    from: NaiveDate,
    to: NaiveDate,
) -> anyhow::Result<serde_json::Value> {
    let mut tx = pool.begin().await?;
    sqlx::query("SET TRANSACTION ISOLATION LEVEL REPEATABLE READ READ ONLY")
        .execute(&mut *tx)
        .await?;
    let captured_at: chrono::DateTime<chrono::Utc> = sqlx::query_scalar("SELECT clock_timestamp()")
        .fetch_one(&mut *tx)
        .await?;
    let latest: Option<NaiveDateTime> =
        sqlx::query_scalar("SELECT time FROM public.stock_daily ORDER BY time DESC LIMIT 1")
            .fetch_optional(&mut *tx)
            .await?;
    let mut days = BTreeMap::new();
    let mut day = from;
    while day <= to {
        let rows = sqlx::query("SELECT time,code FROM public.stock_daily WHERE time >= $1 AND time < $2 ORDER BY time,code LIMIT 10001")
            .bind(day.and_hms_opt(0, 0, 0).unwrap())
            .bind(day.succ_opt().unwrap().and_hms_opt(0, 0, 0).unwrap())
            .fetch_all(&mut *tx).await?;
        anyhow::ensure!(
            rows.len() <= 10000,
            "daily scope exceeds 10000; no truncated scope permitted"
        );
        let mut codes: BTreeMap<String, std::collections::BTreeSet<String>> =
            ["SSE", "SZSE", "BSE"]
                .into_iter()
                .map(|e| (e.into(), Default::default()))
                .collect();
        for row in rows {
            let at: NaiveDateTime = row.try_get("time")?;
            anyhow::ensure!(
                at.time() == chrono::NaiveTime::MIN,
                "non-midnight daily label"
            );
            let code: String = row.try_get("code")?;
            let exchange = exchange_for_code(&code)?;
            anyhow::ensure!(
                codes.get_mut(exchange).unwrap().insert(code),
                "duplicate daily security"
            );
        }
        days.insert(day, codes);
        day = day.succ_opt().unwrap();
    }
    let samples: serde_json::Value = sqlx::query_scalar(
        r#"
        SELECT coalesce(jsonb_agg(to_jsonb(q) ORDER BY q.status,q.code),'[]') FROM (
          SELECT s.code,s.name,s.status,s.list_date,s.delist_date,d.time AS last_daily_time
          FROM (VALUES ('在市'),('ST'),('*ST'),('退市整理')) v(status)
          CROSS JOIN LATERAL (
            SELECT code,name,status,list_date,delist_date FROM public.stock_info
            WHERE status=v.status ORDER BY code LIMIT 2
          ) s
          LEFT JOIN LATERAL (
            SELECT time FROM public.stock_daily WHERE code=s.code ORDER BY time DESC LIMIT 1
          ) d ON true
        ) q
    "#,
    )
    .fetch_one(&mut *tx)
    .await?;
    tx.commit().await?;
    Ok(serde_json::json!({
        "latest_market_time": latest,
        "sample_latest": samples,
        "universe": {
            "securities": null,
            "evidence": "user-confirmed-complete-daily-v1:2026-11-18; complete source date slices, independent of locally imported bars; traded securities only; no inferred ST, suspension, or delisting date",
            "observed_daily": {
                "source": dx::infrastructure::market_source::SOURCE,
                "observed_at": captured_at,
                "days": days
            }
        }
    }))
}

#[tokio::main]
async fn main() -> anyhow::Result<()> {
    let args: Vec<_> = std::env::args().collect();
    let [_, env_file, output, from, to] = args.as_slice() else {
        anyhow::bail!("usage: source_daily_coverage ENV_FILE OUTPUT.json FROM_DATE TO_DATE");
    };
    let from: NaiveDate = from.parse()?;
    let to: NaiveDate = to.parse()?;
    anyhow::ensure!(
        from <= to && (to - from).num_days() < 7,
        "range must contain 1..7 dates"
    );
    anyhow::ensure!(!Path::new(output).exists(), "use a new evidence file");
    let pool =
        source_database::connect_readonly(source_database::market_options(Path::new(env_file))?)
            .await
            .map_err(|_| anyhow::anyhow!("market: read-only connection failed"))?;
    let result = audit(&pool, from, to).await;
    pool.close().await;
    let evidence =
        result.map_err(|_| anyhow::anyhow!("market: bounded daily coverage audit failed"))?;
    let mut file = std::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(output)?;
    file.write_all(&serde_json::to_vec_pretty(&evidence)?)?;
    let counts: BTreeMap<_, _> = evidence["universe"]["observed_daily"]["days"]
        .as_object()
        .unwrap()
        .iter()
        .map(|(date, exchanges)| {
            (
                date,
                exchanges
                    .as_object()
                    .unwrap()
                    .values()
                    .map(|v| v.as_array().unwrap().len())
                    .sum::<usize>(),
            )
        })
        .collect();
    println!(
        "{}",
        serde_json::json!({"latest_market_time":evidence["latest_market_time"],"daily_counts":counts,"sample_latest":evidence["sample_latest"]})
    );
    Ok(())
}
