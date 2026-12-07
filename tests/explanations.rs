#[path = "common/explanations.rs"]
mod fixture;
use dx::application::explanations::{ExplanationRepository, explain_security};
use sqlx::PgPool;
#[sqlx::test]
async fn sealed_read_is_repeatable_source_independent_and_has_no_writes(pool: PgPool) {
    let (store, mut r) = fixture::fixture(
        &pool,
        Some("000001.SZ签订订单；000002.SZ签订订单；000003.SZ签订订单"),
    )
    .await;
    let input = store.explanation_inputs(&r).await.unwrap();
    let theme = input.sources[0].links[0].theme_id.clone();
    assert_eq!(input.sources[0].discovery[&theme].len(), 3);
    fixture::with_member(&store, &mut r, &theme).await;
    let before = fixture::snapshot(&pool).await;
    let result = explain_security(&store, &r).await.unwrap();
    assert_eq!(result.status, "single_candidate");
    assert_eq!(result.explanations[0].news.score, 2);
    assert_eq!(result.explanations[0].trading.score, 0);
    assert_eq!(result.causal_status, "unidentified");
    sqlx::raw_sql("UPDATE stock_daily SET close=999; DELETE FROM news_article")
        .execute(&pool)
        .await
        .unwrap();
    assert_eq!(
        result.content_hash,
        explain_security(&store, &r).await.unwrap().content_hash
    );
    let mut wrong = r.clone();
    wrong.context.as_of += chrono::Duration::seconds(1);
    assert_eq!(
        explain_security(&store, &wrong).await.unwrap_err().code(),
        "context_conflict"
    );
    wrong = r.clone();
    wrong.report_id = uuid::Uuid::new_v4();
    assert_eq!(
        explain_security(&store, &wrong).await.unwrap_err().code(),
        "not_found"
    );
    wrong = r.clone();
    wrong.security_id = "000020.SZ".into();
    let empty = explain_security(&store, &wrong).await.unwrap();
    assert_eq!(empty.status, "unknown");
    assert!(empty.explanations.is_empty());
    assert_eq!(empty.market.source_status, "accepted");
    wrong.security_id = "000099.SZ".into();
    assert_eq!(
        explain_security(&store, &wrong)
            .await
            .unwrap()
            .market
            .source_status,
        "missing"
    );
    assert_eq!(fixture::snapshot(&pool).await, before);
    // Corruption proof is confined to this disposable test DB; production immutability remains enabled.
    sqlx::raw_sql("ALTER TABLE theme_link DISABLE TRIGGER USER; UPDATE theme_link SET content_hash=repeat('0',64) WHERE security_id='000001.SZ'; ALTER TABLE theme_link ENABLE TRIGGER USER").execute(&pool).await.unwrap();
    assert_eq!(
        explain_security(&store, &r).await.unwrap_err().code(),
        "context_conflict"
    );
}
#[sqlx::test]
async fn projection_batches_keep_all_mentions_and_use_scoped_indexes(pool: PgPool) {
    let article = (0..140)
        .map(|i| format!("000001.SZ签订订单{i}万元。"))
        .collect::<String>();
    let (store, r) = fixture::fixture(&pool, Some(&article)).await;
    let input = store.explanation_inputs(&r).await.unwrap();
    let expected: i64 =
        sqlx::query_scalar("SELECT count(*) FROM theme_link WHERE run_id=$1 AND security_id=$2")
            .bind(r.evidence_run_ids[0])
            .bind(&r.security_id)
            .fetch_one(&pool)
            .await
            .unwrap();
    assert!(expected > 128, "fixture must cross a batch: {expected}");
    assert_eq!(input.sources[0].links.len(), expected as usize);
    let result = explain_security(&store, &r).await.unwrap();
    assert_eq!(result.explanations[0].news.score, 1);
    let mut tx = pool.begin().await.unwrap();
    sqlx::query("SET LOCAL enable_seqscan=off")
        .execute(&mut *tx)
        .await
        .unwrap();
    let plan:serde_json::Value=sqlx::query_scalar("EXPLAIN(FORMAT JSON) SELECT id,content FROM theme_link WHERE run_id=$1 AND security_id=$2 AND id>$3 ORDER BY id LIMIT 128").bind(r.evidence_run_ids[0]).bind(&r.security_id).bind("").fetch_one(&mut *tx).await.unwrap();
    assert!(
        plan.to_string().contains("theme_links_by_security"),
        "{plan}"
    );
    tx.rollback().await.unwrap();
    // Deliberately malformed oversized sealed fixture in a disposable DB: exercise the SQL
    // row budget before domain identity checks, with normal guards restored immediately.
    sqlx::raw_sql("ALTER TABLE theme_link DISABLE TRIGGER USER; INSERT INTO theme_link SELECT (jsonb_populate_record(NULL::theme_link,to_jsonb(l)||jsonb_build_object('id',md5(n::text)||md5(('probe-'||n)::text)))).* FROM (SELECT * FROM theme_link LIMIT 1) l CROSS JOIN generate_series(1,4097) n; ALTER TABLE theme_link ENABLE TRIGGER USER").execute(&pool).await.unwrap();
    assert_eq!(
        explain_security(&store, &r).await.unwrap_err().code(),
        "capacity_exceeded"
    );
}
