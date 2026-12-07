#![allow(dead_code)]
use chrono::NaiveDate;
use dx::{
    application::direct_inputs::*,
    domain::{
        daily_report::*, direct_inputs::*, market_rules::*, news_entities::EntityDictionary,
        news_input::NewsReadRequest, news_rules::NewsRules, policy::content_hash,
        replay::RetryPolicy, source_read::DailyReadRequest, time::Mode,
    },
    infrastructure::{direct_sources::DirectSources, facts::PgStore},
};
use sqlx::PgPool;
pub async fn fixture(pool: &PgPool) -> (PgStore, DirectSources, DailyReportRequest) {
    fixture_with_news(pool, None).await
}
pub async fn fixture_with_news(
    pool: &PgPool,
    article: Option<&str>,
) -> (PgStore, DirectSources, DailyReportRequest) {
    sqlx::raw_sql("CREATE TABLE stock_daily(time timestamp NOT NULL,code text NOT NULL,open float8,high float8,low float8,close float8,volume bigint,openinterest bigint,amount float8,adj_factor float8,turnover float8,totalcapital float8,floatcapital float8,pe_ttm float8,pe float8,pb float8,PRIMARY KEY(time,code)); INSERT INTO stock_daily(time,code,open,high,low,close,volume,amount,adj_factor) SELECT '2026-07-20'::timestamp+t*interval '1 day',lpad(c::text,6,'0')||'.SZ',10+t*.01,11+t*.01,9+t*.01,10+t*.01,100,CASE WHEN t=80 AND c=1 THEN 4000000 ELSE 2000000 END,CASE WHEN t=80 AND c=3 THEN NULL ELSE 1 END FROM generate_series(0,80) t CROSS JOIN generate_series(1,20) c WHERE NOT(t=80 AND c=4); CREATE TABLE news_article(public_id text PRIMARY KEY,source text,source_item_id text,published_at timestamptz,title text,content text,source_url text); INSERT INTO news_article VALUES ('anomaly','synthetic','a','2026-10-08 02:00Z','000001.SZ 签订订单1亿元','000001.SZ 签订订单1亿元',NULL),('normal','synthetic','n','2026-10-08 03:00Z','000002.SZ 扩产','000002.SZ 扩产',NULL),('missing','synthetic','m','2026-10-08 04:00Z','000004.SZ 收到订单','000004.SZ 收到订单',NULL),('unknown','synthetic','u','2026-10-08 05:00Z','天气晴朗','天气晴朗',NULL),('title','synthetic','t','2026-10-08 06:00Z','只有标题',NULL,NULL),('bad','synthetic','b','2026-10-08 06:01Z',NULL,'缺标题',NULL)").execute(pool).await.unwrap();
    if let Some(article) = article {
        sqlx::query("UPDATE news_article SET title=$1,content=$1 WHERE public_id='anomaly'")
            .bind(article)
            .execute(pool)
            .await
            .unwrap();
    }
    let store = PgStore::new(pool.clone());
    let sources = DirectSources {
        market: pool.clone(),
        news: pool.clone(),
    };
    let from: NaiveDate = "2026-07-20".parse().unwrap();
    let to = from + chrono::Duration::days(81);
    let as_of = "2026-10-08T08:00:00Z".parse().unwrap();
    let mut units = Vec::new();
    let mut start = from;
    while start < to {
        let end = (start + chrono::Duration::days(7)).min(to);
        units.push(InputScope::Market(DailyReadRequest {
            from: start,
            to: end,
            as_of,
            securities: None,
        }));
        start = end;
    }
    units.push(InputScope::News(NewsReadRequest {
        from: "2026-10-07T08:00:00Z".parse().unwrap(),
        to: as_of,
        as_of,
    }));
    let manifest = store
        .create_manifest(
            "synthetic-report-input",
            &InputPlan {
                version: "direct-plan-v1".into(),
                as_of,
                mode: Mode::Exploratory,
                units: units.clone(),
            },
        )
        .await
        .unwrap();
    for (i, scope) in units.iter().enumerate() {
        let read = sources.capture(scope).await.unwrap();
        persist_unit(&store, manifest.id, i, &read).await.unwrap();
    }
    store.seal_manifest(manifest.id).await.unwrap();
    let days = (0..81)
        .map(|i| (from + chrono::Duration::days(i), true))
        .collect();
    let calendar = CalendarSnapshot {
        version: "synthetic-every-day-open-v1".into(),
        source: "synthetic".into(),
        observed_at: as_of,
        from,
        to,
        source_content_hash: content_hash(&days).unwrap(),
        days,
    };
    let mut market_rules = MarketRules::baseline();
    market_rules.version = "synthetic-report-v1".into();
    market_rules.market_min_members = 3;
    market_rules.null_replicates = 19;
    (
        store,
        sources,
        DailyReportRequest {
            intent_key: "synthetic-report".into(),
            input_manifest_id: manifest.id,
            session_date: to.pred_opt().unwrap(),
            as_of,
            mode: Mode::Exploratory,
            news_rules: NewsRules::baseline(),
            dictionary: EntityDictionary {
                version: "empty-synthetic-v1".into(),
                observed_at: as_of,
                entries: vec![],
            },
            market_rules,
            return_policy: ReturnPolicy::source_verified().unwrap(),
            calendar,
            numeric_environment: env!("DX_NUMERIC_ENV").into(),
            retry: RetryPolicy {
                unit_timeout_seconds: 60,
                progress_timeout_seconds: 120,
                ..Default::default()
            },
        },
    )
}
