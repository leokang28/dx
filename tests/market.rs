mod common;
use dx::{
    application::ingestion::ingest_one,
    domain::{record::*, value::*},
    infrastructure::facts::PgStore,
};
use sqlx::PgPool;
fn bar() -> NormalizedRecord {
    let mut r = common::news("1");
    r.source = "TEST.market".into();
    r.logical_fact_id = "TEST.bar.1".into();
    r.fact = Payload::MarketBar(Bar {
        security_id: "TEST.security".into(),
        exchange: "TEST.exchange".into(),
        session_date: "2026-01-05".parse().unwrap(),
        interval_kind: IntervalKind::Daily,
        interval_start: "2026-01-05T01:30:00Z".parse().unwrap(),
        interval_end: "2026-01-05T07:00:00Z".parse().unwrap(),
        price_basis: PriceBasis::Raw,
        open: Exact::parse("0.1").unwrap(),
        high: Exact::parse("0.3").unwrap(),
        low: Exact::parse("0.1").unwrap(),
        close: Exact::parse("0.2").unwrap(),
        volume: Exact::parse("999999999999999999.1234567890").unwrap(),
        volume_unit: VolumeUnit::Share,
        amount: Exact::parse("1.2300").unwrap(),
        amount_unit: MoneyUnit {
            currency: "CNY".into(),
            multiplier: Exact::parse("1").unwrap(),
        },
    });
    r
}
#[sqlx::test]
async fn numeric_round_trip_and_invalid_bars(pool: PgPool) {
    let store = PgStore::for_fixtures(pool.clone());
    let result = ingest_one(&store, bar()).await.unwrap();
    let values: (String, String, String) = sqlx::query_as(
        "SELECT open::text,volume::text,amount::text FROM market_bar_version WHERE revision_id=$1",
    )
    .bind(result.revision_id)
    .fetch_one(&pool)
    .await
    .unwrap();
    assert_eq!(
        values,
        (
            "0.1".into(),
            "999999999999999999.1234567890".into(),
            "1.2300".into()
        )
    );
    let mut invalid = bar();
    if let Payload::MarketBar(v) = &mut invalid.fact {
        v.close = Exact::parse("1").unwrap();
    }
    assert_eq!(
        ingest_one(&store, invalid).await.unwrap_err().code(),
        "invalid_schema"
    );
    let mut invalid = bar();
    if let Payload::MarketBar(v) = &mut invalid.fact {
        v.interval_end = v.interval_start;
    }
    assert_eq!(
        ingest_one(&store, invalid).await.unwrap_err().code(),
        "invalid_timestamp"
    );
    for invalid in [
        "NaN",
        "Infinity",
        "0.00000000001",
        "10000000000000000000000000000",
    ] {
        assert!(
            !sqlx::query_scalar::<_, bool>("SELECT exact_m0($1::text::numeric)")
                .bind(invalid)
                .fetch_one(&pool)
                .await
                .unwrap()
        );
    }
}
