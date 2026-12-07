//! Execute the real CLI against isolated PostgreSQL, without upstream credentials.
use super::*;
use dx::application::{
    research_pages::*, research_persistence::ResearchPersistenceRepository, research_queries::*,
    research_runs::ResearchRepository,
};
use sqlx::ConnectOptions;
use std::{
    path::{Path, PathBuf},
    process::{Command, Output},
};

async fn cli(pool: &PgPool, args: &[&str]) -> Output {
    let url = pool.connect_options().to_url_lossy().to_string();
    let args = args.iter().map(|s| s.to_string()).collect::<Vec<_>>();
    tokio::task::spawn_blocking(move || {
        Command::new("timeout")
            .args(["120s", env!("CARGO_BIN_EXE_dx")])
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
fn offline(args: &[&str]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_dx"))
        .args(args)
        .env_remove("DATABASE_URL")
        .env_remove("DX_SOURCE_DATABASE_URL")
        .current_dir(std::env::temp_dir())
        .output()
        .unwrap()
}
fn successful(output: Output) -> serde_json::Value {
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    serde_json::from_slice(&output.stdout).unwrap()
}
fn write(path: &Path, value: &impl serde::Serialize) {
    std::fs::write(path, serde_json::to_vec(value).unwrap()).unwrap();
}
fn directory() -> PathBuf {
    let path = std::env::temp_dir().join(format!("dx-research-cli-{}", Uuid::new_v4()));
    std::fs::create_dir(&path).unwrap();
    path
}
async fn fixture(
    pool: &PgPool,
) -> (
    PgStore,
    dx::domain::research_request::ResearchRunRequest,
    Uuid,
) {
    let pool = pool.clone();
    tokio::spawn(async move {
        let (store, history, parent) = super::research_sources::setup(&pool).await;
        super::research_sources::drive_to(&store, parent, 2).await;
        let view = super::research_sources::view(&store, parent, 1, history.sources[1].as_of).await;
        let request = super::research_sources::request(&[view]);
        (store, request, parent)
    })
    .await
    .unwrap()
}

#[sqlx::test(migrations = "./migrations")]
async fn research_cli_registers_runs_and_reads_exact_fixed_result_sample_and_exclusion_contracts(
    pool: PgPool,
) {
    let (store, request, _) = fixture(&pool).await;
    let dir = directory();
    let path = dir.join("request.json");
    write(&path, &request);
    let file = path.to_str().unwrap();
    let rules = successful(offline(&["research-rules"]));
    assert_eq!(rules["rules"]["version"], request.rules.version);
    assert_eq!(rules["rule_hash"], request.rules.content_hash().unwrap());
    assert_eq!(
        successful(offline(&["research-request", "--file", file])),
        serde_json::to_value(&request).unwrap()
    );
    let old = super::research_registration::old_products(&pool).await;
    let queued = successful(cli(&pool, &["research", "--file", file]).await);
    assert_eq!(queued["job"]["state"], "queued");
    assert!(queued["result"].is_null());
    let id: Uuid = serde_json::from_value(queued["job"]["id"].clone()).unwrap();
    let registered = store.research_registration(id).await.unwrap();
    assert_eq!(
        successful(cli(&pool, &["research-status", "--id", &id.to_string()]).await),
        queued["job"]
    );
    let done = successful(cli(&pool, &["research", "--file", file, "--run"]).await);
    assert_eq!(done["job"]["state"], "succeeded");
    assert!(done["error"].is_null());
    assert_eq!(done["result"]["status"], "insufficient_data");
    assert_eq!(done["result"]["model_fitted"], false);
    assert_eq!(done["result"]["research_eligible"], false);
    assert_eq!(
        successful(cli(&pool, &["research", "--file", file, "--run"]).await),
        done
    );
    let query = ResearchViewRequest {
        job_id: id,
        read_as_of: registered.registered_at + chrono::Duration::days(1),
        through_batches: None,
        include_result: true,
    };
    let query_path = dir.join("view.json");
    write(&query_path, &query);
    let body = successful(
        cli(
            &pool,
            &["research-view", "--file", query_path.to_str().unwrap()],
        )
        .await,
    );
    let view: ResearchView = serde_json::from_value(body).unwrap();
    assert_eq!(view, store.research_view(&query).await.unwrap());
    assert_eq!(
        serde_json::to_value(&view.result.as_ref().unwrap().content).unwrap(),
        done["result"]
    );
    let context_path = dir.join("context.json");
    write(&context_path, &view.context);
    assert_eq!(
        successful(
            cli(
                &pool,
                &["research-result", "--file", context_path.to_str().unwrap()]
            )
            .await
        ),
        serde_json::to_value(&view.result).unwrap()
    );
    let mut complete = ResearchPageProgress::new(&view).unwrap();
    let page_path = dir.join("page.json");
    for batch in 0..view.batches.len() {
        write(
            &page_path,
            &ResearchPageRequest {
                context: view.context.clone(),
                batch,
            },
        );
        let page: ResearchSamplePage = serde_json::from_value(successful(
            cli(
                &pool,
                &["research-page", "--file", page_path.to_str().unwrap()],
            )
            .await,
        ))
        .unwrap();
        let exclusions: ResearchExclusionPage = serde_json::from_value(successful(
            cli(
                &pool,
                &["research-exclusions", "--file", page_path.to_str().unwrap()],
            )
            .await,
        ))
        .unwrap();
        complete.accept_with_exclusions(&page, &exclusions).unwrap();
    }
    assert_eq!(complete.finish().unwrap(), view.counts);
    assert_eq!(old, super::research_registration::old_products(&pool).await);
    let mut invalid = serde_json::to_value(&request).unwrap();
    invalid["invented_field"] = serde_json::json!(true);
    write(&path, &invalid);
    assert!(
        !offline(&["research-request", "--file", file])
            .status
            .success()
    );
    assert!(
        !offline(&["research-rules", "--invented-option"])
            .status
            .success()
    );
    std::fs::remove_dir_all(dir).unwrap();
}

#[sqlx::test(migrations = "./migrations")]
async fn research_cli_reports_partial_retry_resumes_prefix_and_cancels_only_research_jobs(
    pool: PgPool,
) {
    let (store, mut request, parent) = fixture(&pool).await;
    request.retry.unit_timeout_seconds = 1;
    let dir = directory();
    let path = dir.join("request.json");
    write(&path, &request);
    let file = path.to_str().unwrap();
    let queued = successful(cli(&pool, &["research", "--file", file]).await);
    let id: Uuid = serde_json::from_value(queued["job"]["id"].clone()).unwrap();
    let reg = store.research_registration(id).await.unwrap();
    let frozen = serde_json::to_vec(&reg).unwrap();
    let mut lock = pool.begin().await.unwrap();
    sqlx::query("LOCK TABLE research_intent IN ACCESS EXCLUSIVE MODE")
        .execute(&mut *lock)
        .await
        .unwrap();
    let output = cli(&pool, &["research", "--file", file, "--run"]).await;
    assert!(!output.status.success());
    let partial: serde_json::Value = serde_json::from_slice(&output.stdout).unwrap();
    assert_eq!(partial["job"]["state"], "retry_wait");
    assert_eq!(partial["job"]["last_error"], "work_timeout");
    assert!(partial["result"].is_null());
    lock.rollback().await.unwrap();
    sqlx::query("UPDATE m1_job SET next_run_at=clock_timestamp() WHERE id=$1")
        .bind(id)
        .execute(&pool)
        .await
        .unwrap();
    let mut lease = store.claim_m1(Some(id)).await.unwrap().unwrap();
    let batch = reg.prepared.batch(0, &reg.request.rules).unwrap();
    lease.job = store.commit_research_batch(&lease, &batch).await.unwrap();
    store.end_m1(&lease, None).await.unwrap();
    let done = successful(cli(&pool, &["research", "--file", file, "--run"]).await);
    assert_eq!(done["job"]["state"], "succeeded");
    assert_eq!(done["job"]["attempt_count"], 3);
    assert_eq!(
        frozen,
        serde_json::to_vec(&store.research_registration(id).await.unwrap()).unwrap()
    );
    assert_eq!(
        serde_json::to_vec(&batch).unwrap(),
        serde_json::to_vec(&store.research_batch(id, 0).await.unwrap()).unwrap()
    );
    request.intent_key = "synthetic-research-cli-cancel".into();
    write(&path, &request);
    let queued = successful(cli(&pool, &["research", "--file", file]).await);
    let cancelled_id: Uuid = serde_json::from_value(queued["job"]["id"].clone()).unwrap();
    let before =
        serde_json::to_vec(&store.research_registration(cancelled_id).await.unwrap()).unwrap();
    let cancelled = successful(
        cli(
            &pool,
            &["research-cancel", "--id", &cancelled_id.to_string()],
        )
        .await,
    );
    assert_eq!(cancelled["state"], "cancelled");
    let stopped = cli(&pool, &["research", "--file", file, "--run"]).await;
    assert!(!stopped.status.success());
    assert_eq!(
        serde_json::from_slice::<serde_json::Value>(&stopped.stdout).unwrap()["job"],
        cancelled
    );
    assert_eq!(
        before,
        serde_json::to_vec(&store.research_registration(cancelled_id).await.unwrap()).unwrap()
    );
    let old_parent = serde_json::to_vec(&store.m1_job(parent).await.unwrap()).unwrap();
    assert!(
        !cli(&pool, &["research-cancel", "--id", &parent.to_string()])
            .await
            .status
            .success()
    );
    assert!(
        !cli(&pool, &["research-status", "--id", &parent.to_string()])
            .await
            .status
            .success()
    );
    assert_eq!(
        old_parent,
        serde_json::to_vec(&store.m1_job(parent).await.unwrap()).unwrap()
    );
    std::fs::remove_dir_all(dir).unwrap();
}
