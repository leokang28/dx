//! Bounded, read-only EXPLAIN of the production source query; emits no credentials.
use dx::infrastructure::{market_capture::DAILY_QUERY, source_database};

#[tokio::main]
async fn main() -> anyhow::Result<()> {
    let args: Vec<String> = std::env::args().collect();
    let [_, env_file, from, to] = args.as_slice() else {
        anyhow::bail!("usage: direct_market_plan ENV_FILE FROM TO");
    };
    let from: chrono::NaiveDate = from.parse()?;
    let to: chrono::NaiveDate = to.parse()?;
    dx::infrastructure::calendar_source::CalendarWindow { from, to }.validate()?;
    let source = source_database::connect_readonly(source_database::market_options(
        std::path::Path::new(env_file),
    )?)
    .await?;
    let mut tx = source
        .begin()
        .await
        .map_err(dx::application::error::AppError::from)?;
    sqlx::query("SET TRANSACTION ISOLATION LEVEL REPEATABLE READ READ ONLY")
        .execute(&mut *tx)
        .await
        .map_err(dx::application::error::AppError::from)?;
    let mut query = sqlx::QueryBuilder::<sqlx::Postgres>::new("EXPLAIN (FORMAT JSON) ");
    query.push(DAILY_QUERY);
    let plan: serde_json::Value = query
        .build_query_scalar()
        .bind(from.and_hms_opt(0, 0, 0))
        .bind(to.and_hms_opt(0, 0, 0))
        .bind(None::<chrono::NaiveDateTime>)
        .bind(None::<String>)
        .bind(1024_i32)
        .bind(None::<Vec<String>>)
        .fetch_one(&mut *tx)
        .await
        .map_err(dx::application::error::AppError::from)?;
    let count: i64 = sqlx::query_scalar("SELECT count(*) FROM (SELECT 1 FROM public.stock_daily WHERE time >= $1 AND time < $2 LIMIT 70001) bounded")
        .bind(from.and_hms_opt(0,0,0)).bind(to.and_hms_opt(0,0,0)).fetch_one(&mut *tx).await.map_err(dx::application::error::AppError::from)?;
    anyhow::ensure!(count <= 70_000, "source unit row budget exceeded");
    tx.commit()
        .await
        .map_err(dx::application::error::AppError::from)?;
    source.close().await;
    println!(
        "{}",
        serde_json::to_string_pretty(
            &serde_json::json!({"from":from,"to":to,"source_rows":count,"explain_analyze":false,"plan":plan})
        )?
    );
    Ok(())
}
