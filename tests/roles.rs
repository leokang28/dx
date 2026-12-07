#[path = "common/roles.rs"]
mod fixture;
use dx::application::roles::{RoleRepository, query_roles};
use dx::domain::{
    member_result::MemberWindowContext, member_window::align_window, policy::content_hash,
};
use sqlx::PgPool;
#[sqlx::test]
async fn sealed_roles_are_complete_repeatable_source_independent_and_readonly(pool: PgPool) {
    let (store, r) = fixture::fixture(&pool).await;
    let before = fixture::base::snapshot(&pool).await;
    let result = query_roles(&store, &r).await.unwrap();
    assert_eq!(result.counts.members, 3);
    assert_eq!(result.counts.evidence, 18);
    assert!(result.members.iter().all(|m| m.evidence.len() == 6));
    assert!(
        result
            .members
            .iter()
            .all(|m| m.evidence[5].status == "unknown")
    );
    sqlx::raw_sql("UPDATE stock_daily SET close=999; DELETE FROM news_article")
        .execute(&pool)
        .await
        .unwrap();
    assert_eq!(
        result.content_hash,
        query_roles(&store, &r).await.unwrap().content_hash
    );
    assert_eq!(fixture::base::snapshot(&pool).await, before);
    let mut wrong = r.clone();
    wrong.context.as_of += chrono::Duration::seconds(1);
    assert_eq!(
        store.role_inputs(&wrong).await.unwrap_err().code(),
        "context_conflict"
    );
    // Deliberate corruption of a synthetic fixture, only in sqlx's disposable database.
    sqlx::raw_sql("UPDATE theme_member_result SET content_hash=repeat('0',64)")
        .execute(&pool)
        .await
        .unwrap();
    assert_eq!(
        store.role_inputs(&r).await.unwrap_err().code(),
        "context_conflict"
    );
}

#[sqlx::test]
async fn role_reader_crosses_batches_accepts_1024_and_rejects_1025_without_truncation(
    pool: PgPool,
) {
    let (store, r) = fixture::fixture(&pool).await;
    let mut input = store.role_inputs(&r).await.unwrap();
    // Synthetic storage boundary fixture. No real data or production constraints are changed.
    let mut tx = pool.begin().await.unwrap();
    sqlx::raw_sql("ALTER TABLE theme_member_run DISABLE TRIGGER theme_member_run_sealed")
        .execute(&mut *tx)
        .await
        .unwrap();
    for n in 3..1024 {
        let mut row = input.members[0].clone();
        let code = format!("{:06}.SZ", n + 100);
        row.frozen.security_id = code.clone();
        row.member.security_id = code.clone();
        row.frozen.formal_rank = None;
        row.frozen.response_rank = None;
        row.frozen.freeze_feature_hash = None;
        row.frozen.evaluation_feature_hash = None;
        row.freeze_feature = None;
        row.evaluation_feature = None;
        sqlx::query("INSERT INTO theme_member_result(run_id,security_id,membership,discovered,valid_from,content,content_hash) VALUES($1,$2,'candidate',true,NULL,$3,$4)")
            .bind(r.member_run_id).bind(&code).bind(serde_json::to_value(&row.member).unwrap()).bind(content_hash(&row.member).unwrap()).execute(&mut *tx).await.unwrap();
        input.members.push(row);
    }
    let now = chrono::Utc::now();
    let frozen_rows: Vec<_> = input
        .members
        .iter()
        .map(|m| {
            serde_json::json!({
                "security_id": m.frozen.security_id,
                "content": m.frozen,
                "content_hash": content_hash(&m.frozen).unwrap(),
                "recorded_at": now,
            })
        })
        .collect();
    let codes = input
        .members
        .iter()
        .map(|m| m.frozen.security_id.clone())
        .collect::<Vec<_>>();
    let features = input
        .members
        .iter()
        .filter_map(|m| m.evaluation_feature.clone())
        .collect::<Vec<_>>();
    let window = align_window(
        &input.member_request,
        &input.freeze,
        &input.evaluation,
        &input.freeze_market,
        &input.evaluation_market,
        &features,
        &codes,
    )
    .unwrap();
    input.run.frozen_context.window = MemberWindowContext::new(&window).unwrap();
    sqlx::query("UPDATE theme_member_run SET expected_members=1024,frozen_context=$2,frozen_securities=$3 WHERE id=$1")
        .bind(r.member_run_id)
        .bind(serde_json::to_value(&input.run.frozen_context).unwrap())
        .bind(serde_json::to_value(&frozen_rows).unwrap())
        .execute(&mut *tx)
        .await
        .unwrap();
    sqlx::raw_sql("ALTER TABLE theme_member_run ENABLE TRIGGER theme_member_run_sealed")
        .execute(&mut *tx)
        .await
        .unwrap();
    tx.commit().await.unwrap();
    let result = query_roles(&store, &r).await.unwrap();
    assert_eq!(result.counts.members, 1024);
    assert_eq!(result.counts.evidence, 6144);
    assert_eq!(result.members.last().unwrap().security_id, "001123.SZ");
    // The deployed primary key supports the page predicate; no unbounded full-table sort is needed.
    let mut tx = pool.begin().await.unwrap();
    sqlx::query("SET LOCAL enable_seqscan=off")
        .execute(&mut *tx)
        .await
        .unwrap();
    let plan: serde_json::Value = sqlx::query_scalar("EXPLAIN (FORMAT JSON) SELECT security_id FROM theme_member_result WHERE run_id=$1 AND security_id>$2 ORDER BY security_id LIMIT 128")
        .bind(r.member_run_id).bind("000001.SZ").fetch_one(&mut *tx).await.unwrap();
    assert!(plan.to_string().contains("theme_member_result_pkey"));
    tx.rollback().await.unwrap();
    sqlx::raw_sql("ALTER TABLE theme_member_run DISABLE TRIGGER theme_member_run_sealed; UPDATE theme_member_run SET expected_members=1025; ALTER TABLE theme_member_run ENABLE TRIGGER theme_member_run_sealed;").execute(&pool).await.unwrap();
    assert_eq!(
        query_roles(&store, &r).await.unwrap_err().code(),
        "capacity_exceeded"
    );
}
