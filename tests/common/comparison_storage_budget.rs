//! Storage CHECK boundary only; these synthetic envelopes are not research inputs.
use super::*;
use dx::{
    application::comparison_frozen_inputs::ComparisonFrozenPage,
    domain::comparison_rules::ComparisonRules,
};

fn envelope(padding: usize) -> serde_json::Value {
    serde_json::json!({
        "version":"m4-comparison-frozen-input-v1","header_hash":"a".repeat(64),
        "ordinal":0,"original_page_hash":"b".repeat(64),"content_hash":"c".repeat(64),
        "features":[{}],"cohorts":[{}],"synthetic_storage_boundary_only":"x".repeat(padding)
    })
}
async fn insert(
    pool: &PgPool,
    canonical: usize,
    body: &serde_json::Value,
) -> Result<(), sqlx::Error> {
    sqlx::query("INSERT INTO comparison_input_boundary(job_id,ordinal,original_job_id,first_sample,sample_count,original_page_hash,content_hash,canonical_bytes,content) VALUES($1,0,$2,0,1,$3,$4,$5,$6)")
        .bind(Uuid::new_v4()).bind(Uuid::new_v4()).bind("b".repeat(64)).bind("c".repeat(64))
        .bind(canonical as i32).bind(body).execute(pool).await.map(|_|())
}

#[sqlx::test(migrations = "./migrations")]
async fn comparison_input_storage_budget_matches_registered_batch_not_request_limit(pool: PgPool) {
    // Copy the real table's CHECK/NOT NULL constraints into an isolated boundary
    // table. Foreign-key/publication behavior is covered by registration tests.
    sqlx::query(
        "CREATE TABLE comparison_input_boundary (LIKE comparison_input INCLUDING CONSTRAINTS)",
    )
    .execute(&pool)
    .await
    .unwrap();
    let rules = ComparisonRules::baseline();
    let body = envelope(rules.maximum_request_bytes * 2 + 1024);
    let bytes = serde_json::to_vec(&body).unwrap().len();
    assert!(bytes > rules.maximum_request_bytes * 2 && bytes < rules.maximum_batch_bytes);
    assert!(
        serde_json::from_value::<ComparisonFrozenPage>(body.clone()).is_err(),
        "storage-only fixture cannot gain source authority"
    );
    insert(&pool, bytes, &body)
        .await
        .expect("registered single-batch budget must not be reduced to the request budget");
    let actual: usize = sqlx::query_scalar::<_, i64>(
        "SELECT octet_length(content::text)::bigint FROM comparison_input_boundary",
    )
    .fetch_one(&pool)
    .await
    .unwrap() as usize;
    assert!(actual > rules.maximum_request_bytes * 2 && actual <= rules.maximum_batch_bytes * 2);
    let small = envelope(0);
    // Independent column-boundary checks deliberately use a small body, avoiding
    // a hundreds-of-MiB allocation unrelated to the repaired 8/16 MiB regression.
    insert(&pool, rules.maximum_batch_bytes, &small)
        .await
        .unwrap();
    for canonical in [0, rules.maximum_batch_bytes + 1] {
        let error = insert(&pool, canonical, &small).await.unwrap_err();
        assert_eq!(
            error.as_database_error().unwrap().code().as_deref(),
            Some("23514")
        );
    }
    let mut wrong = small.clone();
    wrong["features"] = serde_json::json!([]);
    assert!(insert(&pool, 1024, &wrong).await.is_err());
    assert_eq!(
        sqlx::query_scalar::<_, i64>("SELECT count(*) FROM comparison_input_boundary")
            .fetch_one(&pool)
            .await
            .unwrap(),
        2
    );
}

#[sqlx::test(migrations = "./migrations")]
async fn comparison_input_storage_json_budget_does_not_use_request_limit(pool: PgPool) {
    sqlx::query(
        "CREATE TABLE comparison_input_boundary (LIKE comparison_input INCLUDING CONSTRAINTS)",
    )
    .execute(&pool)
    .await
    .unwrap();
    let rules = ComparisonRules::baseline();
    // Isolate the JSONB CHECK from the canonical-bytes CHECK. This deliberately
    // inconsistent storage-only envelope cannot pass real input restoration.
    let body = envelope(rules.maximum_request_bytes * 2 + 1024);
    insert(&pool, 1024, &body)
        .await
        .expect("JSONB storage allowance must follow the registered batch budget");
}
