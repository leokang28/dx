use dx::{
    application::direct_inputs::*,
    domain::{
        direct_inputs::*, news_input::NewsReadRequest, source_read::DailyReadRequest, time::Mode,
    },
    infrastructure::{
        direct_sources::DirectSources, facts::PgStore, source_database::connect_readonly,
    },
};
use sqlx::PgPool;

async fn sources(pool: &PgPool) -> DirectSources {
    sqlx::raw_sql("CREATE TABLE news_article(public_id text PRIMARY KEY,source text,source_item_id text,published_at timestamptz,title text,content text,source_url text,score integer); INSERT INTO news_article VALUES ('a','provider','a','2026-11-16 01:00Z','订单','1亿元',NULL,1),('b','provider','b','2026-11-16 02:00Z',NULL,NULL,NULL,1);
      CREATE TABLE stock_daily(time timestamp NOT NULL,code text NOT NULL,open float8,high float8,low float8,close float8,volume bigint,openinterest bigint,amount float8,adj_factor float8,turnover float8,totalcapital float8,floatcapital float8,pe_ttm float8,pe float8,pb float8,PRIMARY KEY(time,code)); INSERT INTO stock_daily(time,code,open,high,low,close,volume,amount,adj_factor) VALUES ('2026-11-16','000001.SZ',1,2,1,2,100,200,10),('2026-11-16','600000.SH',1,2,1,2,NULL,200,10)").execute(pool).await.unwrap();
    DirectSources {
        market: connect_readonly((*pool.connect_options()).clone())
            .await
            .unwrap(),
        news: connect_readonly((*pool.connect_options()).clone())
            .await
            .unwrap(),
    }
}
fn plan() -> InputPlan {
    let as_of = "2026-11-18T00:00:00Z".parse().unwrap();
    InputPlan {
        version: "direct-plan-v1".into(),
        as_of,
        mode: Mode::Exploratory,
        units: vec![
            InputScope::Market(DailyReadRequest {
                from: "2026-11-16".parse().unwrap(),
                to: "2026-11-17".parse().unwrap(),
                as_of,
                securities: None,
            }),
            InputScope::News(NewsReadRequest {
                from: "2026-11-16T00:00:00Z".parse().unwrap(),
                to: "2026-11-17T00:00:00Z".parse().unwrap(),
                as_of,
            }),
        ],
    }
}
#[sqlx::test]
async fn sealed_reread_ignores_new_members_keeps_time_and_detects_changes(pool: PgPool) {
    let sources = sources(&pool).await;
    let store = PgStore::new(pool.clone());
    let plan = plan();
    let manifest = store.create_manifest("reread", &plan).await.unwrap();
    for (i, scope) in plan.units.iter().enumerate() {
        let captured = sources.capture(scope).await.unwrap();
        persist_unit(&store, manifest.id, i, &captured)
            .await
            .unwrap();
    }
    let sealed = store.seal_manifest(manifest.id).await.unwrap();
    let market = store.sealed_unit(manifest.id, 0).await.unwrap().unwrap();
    let news = store.sealed_unit(manifest.id, 1).await.unwrap().unwrap();
    sqlx::raw_sql("INSERT INTO stock_daily(time,code,open,high,low,close,volume,amount,adj_factor) VALUES ('2026-11-16','920001.BJ',1,2,1,2,100,200,1); INSERT INTO news_article VALUES ('new','provider','new','2026-11-16 01:00Z','后来报道','正文',NULL,1); UPDATE news_article SET score=999").execute(&pool).await.unwrap();
    let SourceValues::Market(rows) = sources.reread(&market).await.unwrap() else {
        panic!()
    };
    assert_eq!(rows.len(), 1);
    assert_eq!(
        rows[0].record.times.ingested_at,
        market.capture.metadata.first_read_at
    );
    let SourceValues::News(rows) = sources.reread(&news).await.unwrap() else {
        panic!()
    };
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0].article.public_id, "a");
    assert_eq!(
        sealed.content_hash,
        store.manifest(manifest.id).await.unwrap().content_hash
    );
    sqlx::query("UPDATE stock_daily SET close=1.5 WHERE code='000001.SZ'")
        .execute(&pool)
        .await
        .unwrap();
    assert_eq!(
        sources.reread(&market).await.unwrap_err().code(),
        "source_changed"
    );
    sqlx::query("UPDATE news_article SET published_at='2026-11-17 01:00Z' WHERE public_id='a'")
        .execute(&pool)
        .await
        .unwrap();
    assert_eq!(
        sources.reread(&news).await.unwrap_err().code(),
        "source_changed"
    );
    sqlx::query("DELETE FROM news_article WHERE public_id='a'")
        .execute(&pool)
        .await
        .unwrap();
    assert_eq!(
        sources.reread(&news).await.unwrap_err().code(),
        "source_record_missing"
    );
    sqlx::query("DELETE FROM stock_daily WHERE code='000001.SZ'")
        .execute(&pool)
        .await
        .unwrap();
    assert_eq!(
        sources.reread(&market).await.unwrap_err().code(),
        "source_record_missing"
    );
    sources.close().await;
}
