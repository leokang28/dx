//! Actual CLI read commands against SQLx-owned synthetic publications.
use super::comparison_body_queries::{damage, ready, repair, view};
use super::*;
use dx::application::{
    comparison_body_queries::{read_comparison_model, read_comparison_summary},
    comparison_page_queries::ComparisonPageReader,
    comparison_pages::ComparisonExclusionFilter,
    comparison_queries::{ComparisonQueryRepository, ComparisonViewRequest},
    comparison_responses::{directory_response, exclusion_response},
    comparison_runs::ComparisonRepository,
};
use dx::domain::research_capabilities::ResearchBaseline;
use serde_json::{Value, json};
use sqlx::ConnectOptions;
use std::{
    path::{Path, PathBuf},
    process::{Command, Output, Stdio},
};
fn directory() -> PathBuf {
    let p = std::env::temp_dir().join(format!("dx-cli-read-{}", Uuid::new_v4()));
    std::fs::create_dir(&p).unwrap();
    p
}
fn write(path: &Path, value: &impl serde::Serialize) {
    std::fs::write(path, serde_json::to_vec(value).unwrap()).unwrap();
}
fn url(pool: &PgPool) -> String {
    // SQLx's lossy URL conversion omits application_name; set the wire option
    // explicitly so the lock observer can identify the actual child connection.
    let mut url = pool.connect_options().to_url_lossy();
    url.query_pairs_mut()
        .append_pair("application_name", "dx-comparison-cli-read-test");
    let parsed: sqlx::postgres::PgConnectOptions = url.as_str().parse().unwrap();
    assert_eq!(
        parsed.get_application_name(),
        Some("dx-comparison-cli-read-test")
    );
    url.to_string()
}
async fn command(pool: &PgPool, command: &str, path: &Path) -> Output {
    let (url, command, path) = (url(pool), command.to_owned(), path.to_owned());
    tokio::task::spawn_blocking(move || {
        Command::new("timeout")
            .args(["330s", env!("CARGO_BIN_EXE_dx"), &command, "--file"])
            .arg(path)
            .env("DATABASE_URL", url)
            .env_remove("DX_SOURCE_DATABASE_URL")
            .current_dir(std::env::temp_dir())
            .output()
            .unwrap()
    })
    .await
    .unwrap()
}
fn ok(output: Output) -> Value {
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    let text = std::str::from_utf8(&output.stdout).unwrap();
    assert!(!text.contains("\"owner_token\"") && !text.contains("\"generation\""));
    serde_json::from_slice(&output.stdout).unwrap()
}
fn rejected(output: Output, code: &str) {
    assert_eq!(output.status.code(), Some(1));
    assert!(output.stdout.is_empty());
    assert!(
        String::from_utf8_lossy(&output.stderr).contains(code),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
}

#[sqlx::test(migrations = "./migrations")]
async fn comparison_cli_read_all_commands_keep_full_fixed_bodies_and_repeat(pool: PgPool) {
    let (store, reg, full) = ready(&pool).await;
    let facts = super::comparison_worker::facts(&pool, reg.job_id()).await;
    let old = super::research_registration::old_products(&pool).await;
    sqlx::query("DROP TABLE stock_daily,news_article")
        .execute(&pool)
        .await
        .unwrap();
    let dir = directory();
    let path = dir.join("read.json");
    write(
        &path,
        &ComparisonViewRequest {
            job_id: reg.job_id(),
            read_as_of: full.context.read_as_of,
            through_units: None,
        },
    );
    let expected = serde_json::to_value(directory_response(&full, 0, &|| Ok(())).unwrap()).unwrap();
    assert_eq!(ok(command(&pool, "comparison-view", &path).await), expected);
    write(&path, &full.context);
    assert_eq!(
        ok(command(&pool, "comparison-fixed-view", &path).await),
        expected
    );
    for baseline in ResearchBaseline::ALL {
        write(&path, &json!({"context":full.context,"baseline":baseline}));
        let source = read_comparison_model(&store, &full.context, baseline, &|| Ok(()))
            .await
            .unwrap();
        assert_eq!(
            ok(command(&pool, "comparison-model", &path).await),
            super::comparison_responses::assert_model(&source)
        );
    }
    write(&path, &full.context);
    let source = read_comparison_summary(&store, &full.context, &|| Ok(()))
        .await
        .unwrap();
    assert_eq!(
        ok(command(&pool, "comparison-summary", &path).await),
        super::comparison_responses::assert_summary(&source)
    );
    drop(source);
    let reader = ComparisonPageReader::open(&store, &full.context, &|| Ok(()))
        .await
        .unwrap();
    let page = reader.prediction_page(0, 0, &|| Ok(())).await.unwrap();
    let expected = super::comparison_responses::assert_prediction(
        reader.view(),
        &page,
        reader.retained_bytes().unwrap(),
    );
    drop(page);
    write(&path, &json!({"context":full.context,"input_page":0}));
    assert_eq!(
        ok(command(&pool, "comparison-prediction", &path).await),
        expected
    );
    assert_eq!(
        ok(command(&pool, "comparison-prediction", &path).await),
        expected
    );
    let exclusion = reader
        .exclusions(0, ComparisonExclusionFilter::default(), 0, &|| Ok(()))
        .await
        .unwrap();
    let expected = serde_json::to_value(
        exclusion_response(
            reader.view(),
            &exclusion,
            reader.retained_bytes().unwrap(),
            &|| Ok(()),
        )
        .unwrap(),
    )
    .unwrap();
    assert_eq!(
        ok(command(&pool, "comparison-exclusions", &path).await),
        expected
    );
    for axis in [
        "prediction_input",
        "label_use",
        "prediction_output",
        "outcome_evaluation",
    ] {
        let filter_json = json!({"baseline":"B0", "axis":axis});
        let filter: ComparisonExclusionFilter =
            serde_json::from_value(filter_json.clone()).unwrap();
        let source = reader.exclusions(0, filter, 0, &|| Ok(())).await.unwrap();
        let expected = serde_json::to_value(
            exclusion_response(
                reader.view(),
                &source,
                reader.retained_bytes().unwrap(),
                &|| Ok(()),
            )
            .unwrap(),
        )
        .unwrap();
        write(
            &path,
            &json!({"context":full.context, "input_page":0, "filter":filter_json}),
        );
        assert_eq!(
            ok(command(&pool, "comparison-exclusions", &path).await),
            expected
        );
    }

    assert_eq!(
        super::comparison_worker::facts(&pool, reg.job_id()).await,
        facts
    );
    assert_eq!(super::research_registration::old_products(&pool).await, old);
    std::fs::remove_dir_all(dir).unwrap();
}

#[sqlx::test(migrations = "./migrations")]
async fn comparison_cli_read_fixed_prefix_and_cancelled_task_do_not_expose_later_results(
    pool: PgPool,
) {
    let p = pool.clone();
    let (store, reg, models, prepared) =
        tokio::spawn(async move { super::comparison_prediction_publication::published(&p).await })
            .await
            .unwrap();
    drop((models, prepared));
    let full = view(&store, reg.job_id()).await;
    assert!(full.partial);
    let first = full
        .units
        .iter()
        .find(|u| {
            matches!(
                u.unit.work,
                dx::application::comparison_work_plan::ComparisonWorkKind::Prediction { .. }
            )
        })
        .unwrap();
    let prefix = store
        .comparison_view(&ComparisonViewRequest {
            job_id: reg.job_id(),
            read_as_of: full.context.read_as_of,
            through_units: Some(first.unit.ordinal),
        })
        .await
        .unwrap();
    let dir = directory();
    let path = dir.join("read.json");
    write(&path, &json!({"context":prefix.context,"input_page":0}));
    rejected(
        command(&pool, "comparison-prediction", &path).await,
        "resource not found",
    );
    write(&path, &prefix.context);
    rejected(
        command(&pool, "comparison-summary", &path).await,
        "resource not found",
    );
    store.cancel_m1(reg.job_id()).await.unwrap();
    let before = super::comparison_worker::facts(&pool, reg.job_id()).await;
    write(&path, &full.context);
    let response = ok(command(&pool, "comparison-fixed-view", &path).await);
    assert_eq!(response["payload"]["view"]["partial"], true);
    write(&path, &json!({"context":full.context,"input_page":0}));
    let first = ok(command(&pool, "comparison-prediction", &path).await);
    assert_eq!(
        ok(command(&pool, "comparison-prediction", &path).await),
        first
    );
    write(&path, &json!({"context":full.context,"baseline":"B0"}));
    ok(command(&pool, "comparison-model", &path).await);
    assert_eq!(
        super::comparison_worker::facts(&pool, reg.job_id()).await,
        before
    );
    std::fs::remove_dir_all(dir).unwrap();
}

#[sqlx::test(migrations = "./migrations")]
async fn comparison_cli_read_corrupt_source_and_output_failure_preserve_facts(pool: PgPool) {
    let (store, reg, full) = ready(&pool).await;
    let dir = directory();
    let path = dir.join("read.json");
    write(&path, &json!({"context":full.context,"baseline":"B0"}));
    let before = super::comparison_worker::facts(&pool, reg.job_id()).await;
    let original = damage(
        &pool,
        reg.job_id(),
        "comparison_model",
        "AND baseline='B0'",
        "content=jsonb_set(content,'{model,prepared,model,random_seed}',to_jsonb('ffffffffffffffff'::text))",
    )
    .await;
    rejected(
        command(&pool, "comparison-model", &path).await,
        "context_conflict",
    );
    repair(
        &pool,
        reg.job_id(),
        "comparison_model",
        "AND baseline='B0'",
        original,
    )
    .await;
    ok(command(&pool, "comparison-model", &path).await);
    write(&path, &full.context);
    let url = url(&pool);
    let p = path.clone();
    let status = tokio::task::spawn_blocking(move || {
        Command::new("timeout")
            .args([
                "330s",
                env!("CARGO_BIN_EXE_dx"),
                "comparison-fixed-view",
                "--file",
            ])
            .arg(p)
            .env("DATABASE_URL", url)
            .env_remove("DX_SOURCE_DATABASE_URL")
            .current_dir(std::env::temp_dir())
            .stdout(Stdio::from(
                std::fs::OpenOptions::new()
                    .write(true)
                    .open("/dev/full")
                    .unwrap(),
            ))
            .stderr(Stdio::null())
            .status()
            .unwrap()
    })
    .await
    .unwrap();
    assert_eq!(status.code(), Some(1));
    assert_eq!(
        super::comparison_worker::facts(&pool, reg.job_id()).await,
        before
    );
    assert_eq!(store.m1_job(reg.job_id()).await.unwrap().state, "succeeded");
    std::fs::remove_dir_all(dir).unwrap();
}

#[sqlx::test(migrations = "./migrations")]
async fn comparison_cli_read_empty_population_keeps_zero_and_missing_page_distinct(pool: PgPool) {
    let p = pool.clone();
    let (store, id) = tokio::spawn(async move {
        let (store, original) = super::comparison_model_persistence::empty_source(&p).await;
        let id = store
            .create_comparison_job(&super::comparison_samples::request(&original))
            .await
            .unwrap()
            .id;
        let (_send, stop) = watch::channel(false);
        run_m1_worker(&store, &FrozenEvidenceOnly, stop, true, Some(id))
            .await
            .unwrap();
        (store, id)
    })
    .await
    .unwrap();
    let full = view(&store, id).await;
    let dir = directory();
    let path = dir.join("read.json");
    write(&path, &full.context);
    let summary = ok(command(&pool, "comparison-summary", &path).await);
    assert_eq!(
        summary["payload"]["summary"]["original_counts"]["registered"],
        0
    );
    assert_eq!(
        summary["payload"]["summary"]["detection"]["research_eligible"],
        false
    );
    write(&path, &json!({"context":full.context,"input_page":0}));
    for name in ["comparison-prediction", "comparison-exclusions"] {
        rejected(command(&pool, name, &path).await, "resource not found");
    }
    write(&path, &json!({"context":full.context,"baseline":"B6"}));
    let source = read_comparison_model(&store, &full.context, ResearchBaseline::B6, &|| Ok(()))
        .await
        .unwrap();
    assert_eq!(
        ok(command(&pool, "comparison-model", &path).await),
        super::comparison_responses::assert_model(&source)
    );
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn comparison_cli_read_rejects_bad_contract_and_oversized_files_before_connection() {
    let dir = directory();
    let path = dir.join("read.json");
    let context = json!({"job_id":Uuid::new_v4(),"read_as_of":"2026-11-30T12:00:00Z","registered_at":"2026-11-30T11:00:00Z","build_fingerprint":"1".repeat(64),"business_hash":"2".repeat(64),"header_hash":"3".repeat(64),"rule_hash":"4".repeat(64),"through_units":28,"view_hash":"5".repeat(64)});
    let rules = dx::domain::comparison_rules::ComparisonRules::baseline();
    let max = rules.maximum_samples.div_ceil(rules.batch_size);
    for (name, body, code) in [
        (
            "comparison-model",
            json!({"context":context,"baseline":"B7"}),
            "invalid_schema",
        ),
        (
            "comparison-model",
            json!({"context":context,"baseline":"B0","owner_token":"should-not-be-logged"}),
            "invalid_schema",
        ),
        (
            "comparison-summary",
            json!({"context":context}),
            "invalid_schema",
        ),
        (
            "comparison-prediction",
            json!({"context":context,"input_page":-1}),
            "invalid_schema",
        ),
        (
            "comparison-prediction",
            json!({"context":context,"input_page":max}),
            "context_conflict",
        ),
        (
            "comparison-exclusions",
            json!({"context":context,"input_page":0,"filter":null}),
            "invalid_schema",
        ),
        (
            "comparison-exclusions",
            json!({"context":context,"input_page":0,"filter":{"axis":"made_up","baseline":null}}),
            "invalid_schema",
        ),
        (
            "comparison-fixed-view",
            json!({"unknown":true}),
            "invalid_schema",
        ),
        (
            "comparison-view",
            json!({"job_id":Uuid::nil(),"read_as_of":"2026-11-30T12:00:00Z","through_units":null}),
            "context_conflict",
        ),
    ] {
        write(&path, &body);
        let output = Command::new(env!("CARGO_BIN_EXE_dx"))
            .args([name, "--file"])
            .arg(&path)
            .env_remove("DATABASE_URL")
            .env_remove("DX_SOURCE_DATABASE_URL")
            .current_dir(std::env::temp_dir())
            .output()
            .unwrap();
        assert!(!String::from_utf8_lossy(&output.stderr).contains("should-not-be-logged"));
        rejected(output, code);
    }
    std::fs::File::create(&path)
        .unwrap()
        .set_len(8 * 1024 * 1024 + 1)
        .unwrap();
    let output = Command::new(env!("CARGO_BIN_EXE_dx"))
        .args(["comparison-view", "--file"])
        .arg(&path)
        .env_remove("DATABASE_URL")
        .current_dir(std::env::temp_dir())
        .output()
        .unwrap();
    rejected(output, "invalid_schema");
    let fifo = dir.join("input.fifo");
    assert!(
        Command::new("mkfifo")
            .arg(&fifo)
            .status()
            .unwrap()
            .success()
    );
    for name in ["comparison-view", "comparison-request", "research-request"] {
        let output = Command::new("timeout")
            .args(["5s", env!("CARGO_BIN_EXE_dx"), name, "--file"])
            .arg(&fifo)
            .env_remove("DATABASE_URL")
            .env_remove("DX_SOURCE_DATABASE_URL")
            .current_dir(std::env::temp_dir())
            .output()
            .unwrap();
        rejected(output, "invalid_schema");
    }
    std::fs::remove_dir_all(dir).unwrap();
}

#[sqlx::test(migrations = "./migrations")]
async fn comparison_cli_read_sigterm_cancels_blocked_read_without_task_mutation(pool: PgPool) {
    let (_store, reg, full) = ready(&pool).await;
    let before = super::comparison_worker::facts(&pool, reg.job_id()).await;
    let dir = directory();
    let path = dir.join("read.json");
    write(&path, &full.context);
    let mut tx = pool.begin().await.unwrap();
    sqlx::query("LOCK TABLE comparison_intent IN ACCESS EXCLUSIVE MODE")
        .execute(&mut *tx)
        .await
        .unwrap();
    let mut child = Command::new(env!("CARGO_BIN_EXE_dx"))
        .args(["comparison-fixed-view", "--file"])
        .arg(&path)
        .env("DATABASE_URL", url(&pool))
        .env_remove("DX_SOURCE_DATABASE_URL")
        .current_dir(std::env::temp_dir())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    let pid = child.id();
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(10);
    let blocked = loop {
        let count:i64=sqlx::query_scalar("SELECT count(*) FROM pg_stat_activity WHERE application_name='dx-comparison-cli-read-test' AND datname=current_database() AND wait_event_type='Lock'").fetch_one(&pool).await.unwrap();
        if count > 0 {
            break true;
        }
        if std::time::Instant::now() >= deadline || child.try_wait().unwrap().is_some() {
            break false;
        }
        tokio::time::sleep(std::time::Duration::from_millis(20)).await;
    };
    if !blocked {
        let _ = child.kill();
        let _ = child.wait();
        panic!("CLI must reach actual blocked publication read before signal");
    }
    assert!(
        Command::new("kill")
            .args(["-TERM", &pid.to_string()])
            .status()
            .unwrap()
            .success()
    );
    let mut wait = tokio::task::spawn_blocking(move || child.wait_with_output().unwrap());
    let output = match tokio::time::timeout(std::time::Duration::from_secs(10), &mut wait).await {
        Ok(output) => output.unwrap(),
        Err(_) => {
            let _ = Command::new("kill")
                .args(["-KILL", &pid.to_string()])
                .status();
            let _ = wait.await;
            panic!("interrupted CLI did not terminate");
        }
    };
    rejected(output, "cancelled");
    tx.rollback().await.unwrap();
    assert_eq!(
        super::comparison_worker::facts(&pool, reg.job_id()).await,
        before
    );
    std::fs::remove_dir_all(dir).unwrap();
}
