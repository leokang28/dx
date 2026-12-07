//! Real CLI task control against private PostgreSQL, including stdout failure.
use super::*;
use dx::application::{
    comparison_request::ComparisonRequest, comparison_runs::ComparisonRepository,
};
use serde_json::{Value, json};
use sqlx::ConnectOptions;
use std::{
    path::{Path, PathBuf},
    process::{Command, Output, Stdio},
};

fn directory() -> PathBuf {
    let dir = std::env::temp_dir().join(format!("dx-comparison-cli-{}", Uuid::new_v4()));
    std::fs::create_dir(&dir).unwrap();
    dir
}
fn write(path: &Path, value: &impl serde::Serialize) {
    std::fs::write(path, serde_json::to_vec(value).unwrap()).unwrap();
}
fn offline(args: &[&str]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_dx"))
        .args(args)
        .env_remove("DATABASE_URL")
        .env_remove("DX_SOURCE_DATABASE_URL")
        .current_dir(std::env::temp_dir())
        .output()
        .unwrap()
}
async fn cli(pool: &PgPool, args: &[&str]) -> Output {
    let url = pool.connect_options().to_url_lossy().to_string();
    let args = args.iter().map(|s| s.to_string()).collect::<Vec<_>>();
    tokio::task::spawn_blocking(move || {
        Command::new("timeout")
            .args(["180s", env!("CARGO_BIN_EXE_dx")])
            .args(args)
            .env("DATABASE_URL", url)
            .env_remove("DX_SOURCE_DATABASE_URL")
            .current_dir(std::env::temp_dir())
            .output()
            .unwrap()
    })
    .await
    .unwrap()
}
fn successful(output: Output) -> Value {
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    serde_json::from_slice(&output.stdout).unwrap()
}
fn incomplete(output: Output) -> Value {
    assert_eq!(
        output.status.code(),
        Some(1),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    assert!(String::from_utf8_lossy(&output.stderr).contains("comparison_not_complete"));
    serde_json::from_slice(&output.stdout).unwrap()
}
fn id(output: &Value) -> Uuid {
    serde_json::from_value(output["job"]["id"].clone()).unwrap()
}
async fn fixture(pool: &PgPool) -> (PgStore, ComparisonRequest) {
    let pool = pool.clone();
    tokio::spawn(async move { super::comparison_registration::ready(&pool).await })
        .await
        .unwrap()
}
async fn prefix(pool: &PgPool, id: Uuid) -> Vec<String> {
    sqlx::query_scalar("SELECT 'train|'||to_jsonb(x)::text FROM comparison_training x WHERE job_id=$1 UNION ALL SELECT 'stats|'||to_jsonb(x)::text FROM comparison_statistics_batch x WHERE job_id=$1 UNION ALL SELECT 'receipt|'||to_jsonb(x)::text FROM m1_committed_unit x WHERE job_id=$1 AND ordinal=0 ORDER BY 1")
        .bind(id).fetch_all(pool).await.unwrap()
}

#[sqlx::test(migrations = "./migrations")]
async fn comparison_cli_rules_normalization_register_run_and_repeat_preserve_frozen_input(
    pool: PgPool,
) {
    let (store, mut request) = fixture(&pool).await;
    request.score_threshold.threshold = "0.5000".into();
    let dir = directory();
    let path = dir.join("request.json");
    write(&path, &request);
    let file = path.to_str().unwrap();
    let rules = successful(offline(&["comparison-rules"]));
    assert_eq!(
        rules["rules"],
        serde_json::to_value(&request.rules).unwrap()
    );
    assert_eq!(rules["rule_hash"], request.rules.content_hash().unwrap());
    assert_eq!(rules["build_fingerprint"], dx::BUILD_FINGERPRINT);
    let normalized = successful(offline(&["comparison-request", "--file", file]));
    assert_eq!(
        normalized,
        serde_json::to_value(request.normalized().unwrap()).unwrap()
    );
    assert_eq!(normalized["score_threshold"]["threshold"], "0.5");
    let old = super::research_registration::old_products(&pool).await;
    let queued = successful(cli(&pool, &["comparison", "--file", file]).await);
    let id = id(&queued);
    assert_eq!(queued["job"]["state"], "queued");
    assert!(queued["error"].is_null());
    assert_eq!(
        successful(cli(&pool, &["comparison-status", "--id", &id.to_string()]).await),
        queued["job"]
    );
    assert_eq!(
        successful(cli(&pool, &["comparison", "--file", file]).await),
        queued
    );
    let frozen = serde_json::to_vec(&store.comparison_registration(id).await.unwrap()).unwrap();
    sqlx::query("DROP TABLE stock_daily,news_article")
        .execute(&pool)
        .await
        .unwrap();
    let done = successful(cli(&pool, &["comparison", "--file", file, "--run"]).await);
    assert_eq!(done["job"]["state"], "succeeded");
    assert_eq!(done["job"]["checkpoint"], done["job"]["total_units"]);
    assert!(done.get("model_fitted").is_none() && done.get("research_eligible").is_none());
    let result: Value = sqlx::query_scalar("SELECT content FROM comparison_result WHERE job_id=$1")
        .bind(id)
        .fetch_one(&pool)
        .await
        .unwrap();
    assert_eq!(result["detection"]["research_eligible"], false);
    let facts = super::comparison_worker::facts(&pool, id).await;
    assert_eq!(
        successful(cli(&pool, &["comparison", "--file", file, "--run"]).await),
        done
    );
    assert_eq!(super::comparison_worker::facts(&pool, id).await, facts);
    assert_eq!(
        serde_json::to_vec(&store.comparison_registration(id).await.unwrap()).unwrap(),
        frozen
    );
    assert_eq!(super::research_registration::old_products(&pool).await, old);
    std::fs::remove_dir_all(dir).unwrap();
}

#[sqlx::test(migrations = "./migrations")]
async fn comparison_cli_retry_wait_preserves_prefix_and_terminal_failure_does_not_restart(
    pool: PgPool,
) {
    let (store, mut request) = fixture(&pool).await;
    request.retry.backoff_seconds = 300;
    request.retry.max_backoff_seconds = 300;
    let dir = directory();
    let path = dir.join("request.json");
    write(&path, &request);
    let file = path.to_str().unwrap();
    let queued = successful(cli(&pool, &["comparison", "--file", file]).await);
    let id = id(&queued);
    let frozen = serde_json::to_vec(&store.comparison_registration(id).await.unwrap()).unwrap();
    sqlx::raw_sql("CREATE FUNCTION comparison_cli_retry() RETURNS trigger LANGUAGE plpgsql AS $$ BEGIN RAISE EXCEPTION 'synthetic retryable publication failure' USING ERRCODE='40001'; END; $$; CREATE TRIGGER comparison_cli_retry BEFORE INSERT ON comparison_model FOR EACH ROW EXECUTE FUNCTION comparison_cli_retry();").execute(&pool).await.unwrap();
    let failed = incomplete(cli(&pool, &["comparison", "--file", file, "--run"]).await);
    assert_eq!(failed["job"]["state"], "retry_wait");
    assert_eq!(failed["job"]["checkpoint"], 1);
    assert_eq!(failed["job"]["last_error"], "storage_unavailable");
    let saved = prefix(&pool, id).await;
    assert_eq!(saved.len(), 3);
    let waiting: bool = sqlx::query_scalar(
        "SELECT next_run_at>clock_timestamp()+interval '30 seconds' FROM m1_job WHERE id=$1",
    )
    .bind(id)
    .fetch_one(&pool)
    .await
    .unwrap();
    assert!(waiting);
    let no_claim = incomplete(cli(&pool, &["comparison", "--file", file, "--run"]).await);
    assert_eq!(no_claim["job"], failed["job"]);
    sqlx::query("DROP TRIGGER comparison_cli_retry ON comparison_model")
        .execute(&pool)
        .await
        .unwrap();
    sqlx::query("UPDATE m1_job SET next_run_at=clock_timestamp() WHERE id=$1")
        .bind(id)
        .execute(&pool)
        .await
        .unwrap();
    let done = successful(cli(&pool, &["comparison", "--file", file, "--run"]).await);
    assert_eq!(done["job"]["state"], "succeeded");
    assert_eq!(done["job"]["attempt_count"], 2);
    assert_eq!(done["job"]["deadline_at"], queued["job"]["deadline_at"]);
    assert_eq!(prefix(&pool, id).await, saved);
    assert_eq!(
        serde_json::to_vec(&store.comparison_registration(id).await.unwrap()).unwrap(),
        frozen
    );
    request.intent_key = "synthetic-cli-terminal-failure".into();
    request.retry.max_attempts = 1;
    write(&path, &request);
    sqlx::query("CREATE TRIGGER comparison_cli_retry BEFORE INSERT ON comparison_model FOR EACH ROW EXECUTE FUNCTION comparison_cli_retry()").execute(&pool).await.unwrap();
    let terminal = incomplete(cli(&pool, &["comparison", "--file", file, "--run"]).await);
    let failed_id = serde_json::from_value(terminal["job"]["id"].clone()).unwrap();
    assert_eq!(terminal["job"]["state"], "failed");
    assert_eq!(terminal["job"]["attempt_count"], 1);
    let facts = super::comparison_worker::facts(&pool, failed_id).await;
    assert_eq!(
        incomplete(cli(&pool, &["comparison", "--file", file, "--run"]).await),
        terminal
    );
    assert_eq!(
        super::comparison_worker::facts(&pool, failed_id).await,
        facts
    );
    let count: i64 = sqlx::query_scalar("SELECT count(*) FROM comparison_result WHERE job_id=$1")
        .bind(failed_id)
        .fetch_one(&pool)
        .await
        .unwrap();
    assert_eq!(count, 0);
    std::fs::remove_dir_all(dir).unwrap();
}

#[sqlx::test(migrations = "./migrations")]
async fn comparison_cli_busy_owner_cancel_and_wrong_kind_preserve_original_facts(pool: PgPool) {
    let (store, mut request) = fixture(&pool).await;
    request.retry.lease_seconds = 300;
    let dir = directory();
    let path = dir.join("request.json");
    write(&path, &request);
    let file = path.to_str().unwrap();
    let queued = successful(cli(&pool, &["comparison", "--file", file]).await);
    let id = id(&queued);
    let frozen = serde_json::to_vec(&store.comparison_registration(id).await.unwrap()).unwrap();
    let lease = store.claim_m1(Some(id)).await.unwrap().unwrap();
    let before = super::comparison_worker::facts(&pool, id).await;
    let busy = incomplete(cli(&pool, &["comparison", "--file", file, "--run"]).await);
    assert_eq!(busy["job"]["state"], "running");
    assert_eq!(busy["job"]["generation"], lease.job.generation);
    assert_eq!(super::comparison_worker::facts(&pool, id).await, before);
    let original = request.original.job_id;
    let original_job = serde_json::to_vec(&store.m1_job(original).await.unwrap()).unwrap();
    for command in ["comparison-status", "comparison-cancel"] {
        let out = cli(&pool, &[command, "--id", &original.to_string()]).await;
        assert!(!out.status.success());
        assert!(out.stdout.is_empty());
        assert!(String::from_utf8_lossy(&out.stderr).contains("comparison_job"));
    }
    assert_eq!(
        serde_json::to_vec(&store.m1_job(original).await.unwrap()).unwrap(),
        original_job
    );
    let cancelled = successful(cli(&pool, &["comparison-cancel", "--id", &id.to_string()]).await);
    assert_eq!(cancelled["state"], "cancelled");
    assert_eq!(
        incomplete(cli(&pool, &["comparison", "--file", file, "--run"]).await)["job"],
        cancelled
    );
    assert_eq!(
        successful(cli(&pool, &["comparison-cancel", "--id", &id.to_string()]).await),
        cancelled
    );
    assert_eq!(
        serde_json::to_vec(&store.comparison_registration(id).await.unwrap()).unwrap(),
        frozen
    );
    std::fs::remove_dir_all(dir).unwrap();
}

#[sqlx::test(migrations = "./migrations")]
async fn comparison_cli_delivery_failure_keeps_registered_intent_and_input_errors_are_bounded(
    pool: PgPool,
) {
    let (store, request) = fixture(&pool).await;
    let dir = directory();
    let path = dir.join("request.json");
    write(&path, &request);
    let url = pool.connect_options().to_url_lossy().to_string();
    let child_path = path.clone();
    let output = tokio::task::spawn_blocking(move || {
        let mut child = Command::new("timeout")
            .args(["180s", env!("CARGO_BIN_EXE_dx"), "comparison", "--file"])
            .arg(child_path)
            .env("DATABASE_URL", url)
            .env_remove("DX_SOURCE_DATABASE_URL")
            .current_dir(std::env::temp_dir())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .unwrap();
        drop(child.stdout.take());
        child.wait_with_output().unwrap()
    })
    .await
    .unwrap();
    assert_eq!(output.status.code(), Some(1));
    let id: Uuid = sqlx::query_scalar("SELECT id FROM m1_job WHERE intent_key=$1")
        .bind(&request.intent_key)
        .fetch_one(&pool)
        .await
        .unwrap();
    let before = super::comparison_worker::facts(&pool, id).await;
    let frozen = serde_json::to_vec(&store.comparison_registration(id).await.unwrap()).unwrap();
    let repeated = successful(cli(&pool, &["comparison", "--file", path.to_str().unwrap()]).await);
    assert_eq!(repeated["job"]["id"], id.to_string());
    assert_eq!(repeated["job"]["state"], "queued");
    assert_eq!(super::comparison_worker::facts(&pool, id).await, before);
    assert_eq!(
        serde_json::to_vec(&store.comparison_registration(id).await.unwrap()).unwrap(),
        frozen
    );
    let mut invalid = serde_json::to_value(&request).unwrap();
    invalid["invented_field"] = json!("SYNTHETIC_SECRET_MUST_NOT_PRINT");
    write(&path, &invalid);
    let error = offline(&["comparison-request", "--file", path.to_str().unwrap()]);
    assert!(!error.status.success());
    assert!(error.stdout.is_empty());
    assert!(!String::from_utf8_lossy(&error.stderr).contains("SYNTHETIC_SECRET_MUST_NOT_PRINT"));
    std::fs::File::create(&path)
        .unwrap()
        .set_len(8 * 1024 * 1024 + 1)
        .unwrap();
    assert!(
        !offline(&["comparison-request", "--file", path.to_str().unwrap()])
            .status
            .success()
    );
    assert!(
        !offline(&["comparison-request", "--file", dir.to_str().unwrap()])
            .status
            .success()
    );
    assert!(
        !offline(&["comparison-rules", "--invented-option"])
            .status
            .success()
    );
    assert_eq!(super::comparison_worker::facts(&pool, id).await, before);
    std::fs::remove_dir_all(dir).unwrap();
}

#[sqlx::test(migrations = "./migrations")]
async fn comparison_cli_zero_population_is_complete_engineering_not_fitted_research(pool: PgPool) {
    let p = pool.clone();
    let (store, original) =
        tokio::spawn(async move { super::comparison_model_persistence::empty_source(&p).await })
            .await
            .unwrap();
    let request = super::comparison_samples::request(&original);
    let dir = directory();
    let path = dir.join("request.json");
    write(&path, &request);
    let done = successful(
        cli(
            &pool,
            &["comparison", "--file", path.to_str().unwrap(), "--run"],
        )
        .await,
    );
    let id = id(&done);
    assert_eq!(done["job"]["state"], "succeeded");
    assert_eq!(done["job"]["checkpoint"], 8);
    let reg = store.comparison_registration(id).await.unwrap();
    assert_eq!(reg.header().original().counts.registered, 0);
    let count: i64 = sqlx::query_scalar("SELECT count(*) FROM comparison_model WHERE job_id=$1")
        .bind(id)
        .fetch_one(&pool)
        .await
        .unwrap();
    assert_eq!(count, 7);
    let count: i64 =
        sqlx::query_scalar("SELECT count(*) FROM comparison_prediction_batch WHERE job_id=$1")
            .bind(id)
            .fetch_one(&pool)
            .await
            .unwrap();
    assert_eq!(count, 0);
    let result: Value = sqlx::query_scalar("SELECT content FROM comparison_result WHERE job_id=$1")
        .bind(id)
        .fetch_one(&pool)
        .await
        .unwrap();
    assert_eq!(result["detection"]["research_eligible"], false);
    std::fs::remove_dir_all(dir).unwrap();
}
