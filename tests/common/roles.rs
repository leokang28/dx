#![allow(dead_code)]
#[path = "explanations.rs"]
pub mod base;
use dx::{
    application::explanations::ExplanationRepository,
    domain::role_request::{ROLE_VERSION, RoleRequest},
    infrastructure::facts::PgStore,
};
use sqlx::PgPool;
pub async fn fixture(pool: &PgPool) -> (PgStore, RoleRequest) {
    let (store, mut r) = base::fixture(
        pool,
        Some("000001.SZ签订订单；000002.SZ签订订单；000003.SZ签订订单"),
    )
    .await;
    let input = store.explanation_inputs(&r).await.unwrap();
    let theme = input.sources[0].links[0].theme_id.clone();
    base::with_member(&store, &mut r, &theme).await;
    (
        store,
        RoleRequest {
            member_run_id: r.member_run_ids[0],
            context: r.context,
            rule_version: ROLE_VERSION.into(),
        },
    )
}
