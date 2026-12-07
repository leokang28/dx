//! Bounded query-plan comparison on read-only source sessions.
use dx::infrastructure::{market_capture::DAILY_KEYS_QUERY, source_database};
use sqlx::Row;
#[tokio::main]
async fn main() -> anyhow::Result<()> {
    let pool = source_database::connect_readonly(source_database::market_options(
        std::path::Path::new(".env"),
    )?)
    .await?;
    let mut results = Vec::new();
    for date in ["2026-07-20", "2026-08-28"] {
        let day: chrono::NaiveDate = date.parse()?;
        let at = day.and_hms_opt(0, 0, 0).unwrap();
        let keys=sqlx::query("SELECT time,code FROM public.stock_daily WHERE time=$1 ORDER BY code COLLATE \"C\" DESC LIMIT 1024").bind(at).fetch_all(&pool).await?;
        let times = keys
            .iter()
            .map(|r| r.get::<chrono::NaiveDateTime, _>("time"))
            .collect::<Vec<_>>();
        let codes = keys
            .iter()
            .map(|r| r.get::<String, _>("code"))
            .collect::<Vec<_>>();
        for custom in [false, true] {
            let mut tx = pool.begin().await?;
            sqlx::query("SET TRANSACTION ISOLATION LEVEL REPEATABLE READ READ ONLY")
                .execute(&mut *tx)
                .await?;
            if custom {
                sqlx::query("SET LOCAL plan_cache_mode='force_custom_plan'")
                    .execute(&mut *tx)
                    .await?;
            } else {
                sqlx::query("SET LOCAL plan_cache_mode='force_generic_plan'")
                    .execute(&mut *tx)
                    .await?;
            }
            let start = std::time::Instant::now();
            let rows = sqlx::query(DAILY_KEYS_QUERY)
                .bind(&times)
                .bind(&codes)
                .bind(at)
                .bind(at)
                .fetch_all(&mut *tx)
                .await?;
            let elapsed = start.elapsed().as_millis();
            results.push(serde_json::json!({"date":date,"custom":custom,"rows":rows.len(),"elapsed_ms":elapsed}));
            tx.commit().await?;
        }
    }
    pool.close().await;
    println!("{}", serde_json::to_string_pretty(&results)?);
    Ok(())
}
