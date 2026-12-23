mod seed;
mod verify_core;
mod verify_gateway_ai;

use axum::body::to_bytes;
use chrono::NaiveDate;
use dx::{api::router, infrastructure::store::PgStore};
use serde_json::Value;
use sqlx::PgPool;

pub(crate) async fn body_json(resp: axum::response::Response) -> Value {
    let bytes = to_bytes(resp.into_body(), 4 * 1024 * 1024).await.unwrap();
    serde_json::from_slice(&bytes).unwrap()
}

fn sample_open_days() -> Vec<NaiveDate> {
    let mut out = Vec::new();
    let mut d = NaiveDate::from_ymd_opt(2026, 11, 16).unwrap();
    while out.len() < 16 {
        use chrono::Datelike;
        if d.weekday() != chrono::Weekday::Sat && d.weekday() != chrono::Weekday::Sun {
            out.push(d);
        }
        d = d.succ_opt().unwrap();
    }
    out
}

#[sqlx::test(migrations = "./migrations")]
async fn end_to_end_daily_brief_rotation_xray_and_enrichment(pool: PgPool) {
    let store = PgStore::new(pool.clone());
    let days = sample_open_days();
    let day1 = days[days.len() - 2];
    let day2 = days[days.len() - 1];

    let weekend_date = seed::seed_workbench_fixture(&store, &days, day1, day2).await;

    let app = router(store.clone());
    verify_core::verify_core_routes(&app, &store, day1, day2, weekend_date).await;
    verify_gateway_ai::verify_gateway_and_ai_routes(app, &store, day2).await;
}
