//! Read-only bounded discovery of market/history capabilities. No credentials or
//! application payloads are emitted; this is schema evidence, not a data export.
use dx::infrastructure::source_database;
use sqlx::PgPool;
use std::path::Path;

async fn audit(pool: &PgPool) -> anyhow::Result<serde_json::Value> {
    let mut tx = pool.begin().await?;
    sqlx::query("SET TRANSACTION ISOLATION LEVEL REPEATABLE READ READ ONLY")
        .execute(&mut *tx)
        .await?;
    let relations:serde_json::Value=sqlx::query_scalar(r#"SELECT coalesce(jsonb_agg(to_jsonb(t)),'[]') FROM (
        SELECT n.nspname AS schema,c.relname AS relation,c.relkind::text AS kind,
          obj_description(c.oid,'pg_class') AS description
        FROM pg_class c JOIN pg_namespace n ON n.oid=c.relnamespace
        WHERE c.relkind IN ('r','p','v','m','f') AND n.nspname !~ '^(pg_|information_schema|_timescaledb)'
          AND c.relname ~* '(stock|securit|trading|calendar|suspend|halt|delist|corporate|market|quote|news_|history|change|audit)'
        ORDER BY n.nspname,c.relname LIMIT 201
    ) t"#).fetch_one(&mut *tx).await?;
    anyhow::ensure!(
        relations.as_array().is_some_and(|a| a.len() <= 200),
        "metadata relation bound exceeded"
    );
    let columns:serde_json::Value=sqlx::query_scalar(r#"SELECT coalesce(jsonb_agg(to_jsonb(t)),'[]') FROM (
        SELECT n.nspname AS schema,c.relname AS relation,a.attname AS column,
          format_type(a.atttypid,a.atttypmod) AS data_type,a.attnotnull AS required,
          col_description(c.oid,a.attnum) AS description
        FROM pg_attribute a JOIN pg_class c ON c.oid=a.attrelid JOIN pg_namespace n ON n.oid=c.relnamespace
        WHERE c.relkind IN ('r','p','v','m','f') AND n.nspname !~ '^(pg_|information_schema|_timescaledb)'
          AND c.relname ~* '(stock|securit|trading|calendar|suspend|halt|delist|corporate|market|quote|news_|history|change|audit)'
          AND a.attnum>0 AND NOT a.attisdropped
        ORDER BY n.nspname,c.relname,a.attnum LIMIT 2001
    ) t"#).fetch_one(&mut *tx).await?;
    anyhow::ensure!(
        columns.as_array().is_some_and(|a| a.len() <= 2000),
        "metadata column bound exceeded"
    );
    let triggers:serde_json::Value=sqlx::query_scalar(r#"SELECT coalesce(jsonb_agg(to_jsonb(t)),'[]') FROM (
        SELECT n.nspname AS schema,c.relname AS relation,g.tgname AS trigger,p.proname AS function,g.tgenabled::text AS enabled
        FROM pg_trigger g JOIN pg_class c ON c.oid=g.tgrelid JOIN pg_namespace n ON n.oid=c.relnamespace JOIN pg_proc p ON p.oid=g.tgfoid
        WHERE NOT g.tgisinternal AND n.nspname='public' AND c.relname IN ('stock_daily','stock_info','tradingdays','stock_minute')
        ORDER BY c.relname,g.tgname LIMIT 101
    ) t"#).fetch_one(&mut *tx).await?;
    let publications:serde_json::Value=sqlx::query_scalar("SELECT coalesce(jsonb_agg(to_jsonb(t)),'[]') FROM (SELECT schemaname,tablename FROM pg_publication_tables WHERE schemaname='public' AND tablename IN ('stock_daily','stock_info','tradingdays','stock_minute') ORDER BY tablename LIMIT 101) t").fetch_one(&mut *tx).await?;
    let observed_at: chrono::DateTime<chrono::Utc> = sqlx::query_scalar("SELECT clock_timestamp()")
        .fetch_one(&mut *tx)
        .await?;
    tx.commit().await?;
    Ok(
        serde_json::json!({"observed_at":observed_at,"relations":relations,"columns":columns,"market_triggers":triggers,"market_publications":publications}),
    )
}

#[tokio::main]
async fn main() -> anyhow::Result<()> {
    let args: Vec<_> = std::env::args().collect();
    let [_, env_file, output] = args.as_slice() else {
        anyhow::bail!("usage: source_capability_audit ENV_FILE OUTPUT.json");
    };
    let mut evidence = serde_json::Map::new();
    for (name, options) in [
        (
            "market",
            source_database::market_options(Path::new(env_file))?,
        ),
        ("news", source_database::news_options(Path::new(env_file))?),
    ] {
        let pool = source_database::connect_readonly(options).await?;
        let result = audit(&pool).await;
        pool.close().await;
        // Only sanitized stage names reach failures, never database connection details.
        let result =
            result.map_err(|_| anyhow::anyhow!("{name}: bounded metadata audit failed"))?;
        evidence.insert(name.into(), result);
    }
    std::fs::write(output, serde_json::to_vec_pretty(&evidence)?)?;
    for (name, value) in &evidence {
        let relations: Vec<_> = value["relations"]
            .as_array()
            .expect("array")
            .iter()
            .map(|r| {
                format!(
                    "{}.{}",
                    r["schema"].as_str().unwrap_or(""),
                    r["relation"].as_str().unwrap_or("")
                )
            })
            .collect();
        println!(
            "{}",
            serde_json::json!({"source":name,"relations":relations,"market_triggers":value["market_triggers"],"market_publications":value["market_publications"]})
        );
    }
    Ok(())
}
