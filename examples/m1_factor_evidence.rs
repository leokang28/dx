//! Bounded source-only factor sample for independent decimal reference checks.
use dx::infrastructure::source_database;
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
    let codes = [
        "000001.SZ",
        "600036.SH",
        "601318.SH",
        "600519.SH",
        "601398.SH",
        "601288.SH",
        "601939.SH",
        "600000.SH",
        "000002.SZ",
        "002594.SZ",
        "300750.SZ",
        "600900.SH",
        "601088.SH",
    ];
    let from: chrono::NaiveDate = "2026-06-01".parse()?;
    let to: chrono::NaiveDate = "2026-11-18".parse()?;
    let rows=sqlx::query("SELECT time,code,close::text AS close,adj_factor::text AS factor FROM public.stock_daily WHERE code=ANY($1) AND time>=$2 AND time<$3 ORDER BY code COLLATE \"C\",time LIMIT 10001")
        .bind(codes.as_slice()).bind(from.and_hms_opt(0,0,0).unwrap()).bind(to.and_hms_opt(0,0,0).unwrap()).fetch_all(&mut *tx).await?;
    anyhow::ensure!(rows.len() <= 10000, "factor sample capacity exceeded");
    let values=rows.into_iter().map(|r|Ok(serde_json::json!({"time":r.try_get::<chrono::NaiveDateTime,_>("time")?,"code":r.try_get::<String,_>("code")?,"close":r.try_get::<Option<String>,_>("close")?,"factor":r.try_get::<Option<String>,_>("factor")?}))).collect::<Result<Vec<_>,sqlx::Error>>()?;
    tx.commit().await?;
    pool.close().await;
    println!("{}", serde_json::to_string(&values)?);
    Ok(())
}
