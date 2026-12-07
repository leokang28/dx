//! Exact production re-read query; EXPLAIN only, no source writes.
use dx::infrastructure::{market_capture::DAILY_KEYS_QUERY, source_database};
use sqlx::Row;
#[tokio::main]
async fn main() -> anyhow::Result<()> {
    let pool = source_database::connect_readonly(source_database::market_options(
        std::path::Path::new(".env"),
    )?)
    .await?;
    let mut tx = pool.begin().await?;
    sqlx::query("SET TRANSACTION ISOLATION LEVEL REPEATABLE READ READ ONLY")
        .execute(&mut *tx)
        .await?;
    let date: chrono::NaiveDate = "2026-07-20".parse()?;
    let rows=sqlx::query("SELECT time,code FROM public.stock_daily WHERE time=$1 ORDER BY code COLLATE \"C\" LIMIT 1024").bind(date.and_hms_opt(0,0,0).unwrap()).fetch_all(&mut *tx).await?;
    let times = rows
        .iter()
        .map(|r| r.get::<chrono::NaiveDateTime, _>("time"))
        .collect::<Vec<_>>();
    let codes = rows
        .iter()
        .map(|r| r.get::<String, _>("code"))
        .collect::<Vec<_>>();
    let mut query = sqlx::QueryBuilder::<sqlx::Postgres>::new("EXPLAIN (FORMAT JSON) ");
    query.push(DAILY_KEYS_QUERY);
    let plan: serde_json::Value = query
        .build_query_scalar()
        .bind(&times)
        .bind(&codes)
        .bind(times.first().copied())
        .bind(times.last().copied())
        .fetch_one(&mut *tx)
        .await?;
    println!("{}", serde_json::to_string_pretty(&plan)?);
    tx.commit().await?;
    pool.close().await;
    Ok(())
}
