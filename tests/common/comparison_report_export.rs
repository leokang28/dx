//! Actual curl/TCP, PostgreSQL publications and atomic filesystem delivery.
use super::{
    comparison_body_queries::{ready, view},
    comparison_report_input::Export,
    research_report_export::{TcpApp, artifacts, unchanged, write},
    *,
};
use dx::application::{
    comparison_queries::{ComparisonQueryRepository, ComparisonViewRequest},
    comparison_runs::ComparisonRepository,
};
use serde_json::{Value, json};
use std::{
    path::Path,
    process::{Command, Output, Stdio},
    sync::{
        Arc,
        atomic::{AtomicUsize, Ordering},
    },
    time::Duration,
};

fn command(input: &Path, output: &Path, url: &str) -> Command {
    let mut command = Command::new("bash");
    command
        .arg("scripts/comparison-report.sh")
        .arg(input)
        .arg(output)
        .env("DX_API_URL", url)
        .env("DX_BIN", env!("CARGO_BIN_EXE_dx"))
        .env_remove("DATABASE_URL")
        .env_remove("DX_SOURCE_DATABASE_URL")
        .current_dir(env!("CARGO_MANIFEST_DIR"));
    command
}
async fn export(input: &Path, output: &Path, url: &str) -> Output {
    let args = command(input, output, url);
    tokio::task::spawn_blocking(move || {
        let mut bounded = Command::new("timeout");
        bounded.args(["--kill-after=2s", "90s"]);
        bounded.arg(args.get_program()).args(args.get_args());
        for (key, value) in args.get_envs() {
            if let Some(value) = value {
                bounded.env(key, value);
            } else {
                bounded.env_remove(key);
            }
        }
        bounded
            .current_dir(args.get_current_dir().unwrap())
            .output()
            .unwrap()
    })
    .await
    .unwrap()
}
fn success(output: Output) {
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
}
fn rejected(output: Output) {
    assert!(!output.status.success());
    assert!(
        !matches!(output.status.code(), Some(124 | 137)),
        "test timeout instead of rejection"
    );
}
#[derive(Clone, Copy, Debug)]
enum Fault {
    MissingSample,
    MixedContext,
    OmittedExclusion,
    NetworkFailure,
    OversizedResponse,
    Stall,
}
#[derive(Clone)]
struct Corrupt {
    kind: Fault,
    hits: Arc<AtomicUsize>,
}
async fn corrupt(
    axum::extract::State(state): axum::extract::State<Corrupt>,
    request: axum::extract::Request,
    next: axum::middleware::Next,
) -> axum::response::Response {
    use axum::response::IntoResponse;
    let selected =
        request
            .uri()
            .path()
            .ends_with(if matches!(state.kind, Fault::OmittedExclusion) {
                "/exclusions"
            } else {
                "/pages"
            });
    let response = next.run(request).await;
    if !selected || !response.status().is_success() {
        return response;
    }
    state.hits.fetch_add(1, Ordering::SeqCst);
    match state.kind {
        Fault::Stall => {
            tokio::time::sleep(Duration::from_secs(120)).await;
            return response;
        }
        Fault::NetworkFailure => {
            return axum::http::StatusCode::SERVICE_UNAVAILABLE.into_response();
        }
        Fault::OversizedResponse => {
            // Use a real synthetic body: Hyper normalizes an empty body's length
            // to zero. Curl must reject this actual size before downloading it.
            return axum::response::Response::builder()
                .header("content-length", 134217729)
                .body(axum::body::Body::from(vec![0_u8; 134217729]))
                .unwrap();
        }
        _ => {}
    }
    let bytes = axum::body::to_bytes(response.into_body(), 128 * 1024 * 1024)
        .await
        .unwrap();
    let mut body: Value = serde_json::from_slice(&bytes).unwrap();
    match state.kind {
        Fault::MissingSample => {
            assert!(
                body["payload"]["prediction"]["samples"]
                    .as_array_mut()
                    .unwrap()
                    .pop()
                    .is_some()
            );
        }
        Fault::MixedContext => body["payload"]["context"]["job_id"] = json!(Uuid::new_v4()),
        Fault::OmittedExclusion => {
            assert!(
                body["payload"]["samples"]
                    .as_array_mut()
                    .unwrap()
                    .pop()
                    .is_some()
            );
        }
        _ => unreachable!(),
    }
    body["response_hash"] = json!(
        dx::domain::policy::content_hash(&(&body["version"], &body["kind"], &body["payload"]))
            .unwrap()
    );
    axum::Json(body).into_response()
}
async fn broken(store: &PgStore, kind: Fault) -> (TcpApp, Arc<AtomicUsize>) {
    let hits = Arc::new(AtomicUsize::new(0));
    let app = dx::api::router(store.clone()).layer(axum::middleware::from_fn_with_state(
        Corrupt {
            kind,
            hits: hits.clone(),
        },
        corrupt,
    ));
    (TcpApp::start(app).await, hits)
}

async fn interrupt(input: &Path, output: &Path, store: &PgStore) {
    use std::os::unix::process::CommandExt;
    let (server, hits) = broken(store, Fault::Stall).await;
    let mut child = command(input, output, &server.url)
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .process_group(0)
        .spawn()
        .unwrap();
    tokio::time::timeout(Duration::from_secs(30), async {
        while hits.load(Ordering::SeqCst) == 0 {
            assert!(
                child.try_wait().unwrap().is_none(),
                "export ended before actual page boundary"
            );
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    })
    .await
    .expect("actual page response reached");
    let before = artifacts(&output.join("report"));
    // Another process cannot alter this export's request/context or publication.
    rejected(export(input, output, &server.url).await);
    unchanged(&output.join("report"), &before);
    assert!(
        Command::new("kill")
            .args(["-TERM", "--", &format!("-{}", child.id())])
            .status()
            .unwrap()
            .success()
    );
    let result = tokio::time::timeout(
        Duration::from_secs(10),
        tokio::task::spawn_blocking(move || child.wait_with_output().unwrap()),
    )
    .await
    .unwrap()
    .unwrap();
    assert!(!result.status.success());
}

#[sqlx::test(migrations = "./migrations")]
async fn comparison_report_export_complete_repeat_and_corrupt_responses_keep_old(pool: PgPool) {
    tokio::time::timeout(Duration::from_secs(300), async {
        let (store, reg, full) = ready(&pool).await;
        let facts = super::comparison_worker::facts(&pool, reg.job_id()).await;
        let old = super::research_registration::old_products(&pool).await;
        let root = Export::new();
        let input = root.0.join("read.json");
        write(&input, &full.context.request().unwrap());
        let output = root.0.join("export");
        let server = TcpApp::start(dx::api::router(store.clone())).await;
        success(export(&input, &output, &server.url).await);
        let before = artifacts(&output);
        let directory = output.join("report");
        assert_eq!(
            dx::cli::comparison_report::read_view(&directory.join("view.json")).unwrap(),
            full
        );
        let scan = dx::cli::comparison_report::verify(&directory).unwrap();
        assert_eq!(scan.samples, full.original.counts.registered);
        let report = std::fs::read_to_string(directory.join("report.md")).unwrap();
        assert_eq!(report.matches("### 样本序号 ").count(), scan.samples);
        assert_eq!(report.matches("#### B").count(), scan.samples * 7);
        assert!(report.contains("全部输入核验通过"));
        success(export(&input, &output, &server.url).await);
        unchanged(&output, &before);
        for kind in [
            Fault::MissingSample,
            Fault::MixedContext,
            Fault::OmittedExclusion,
        ] {
            let (bad, hits) = broken(&store, kind).await;
            let result = export(&input, &output, &bad.url).await;
            rejected(result);
            assert!(hits.load(Ordering::SeqCst) > 0, "{kind:?}");
            unchanged(&output, &before);
        }
        let mut wrong = full.context.request().unwrap();
        wrong.through_units = Some(0);
        write(&input, &wrong);
        rejected(export(&input, &output, &server.url).await);
        unchanged(&output, &before);
        assert_eq!(
            super::comparison_worker::facts(&pool, reg.job_id()).await,
            facts
        );
        assert_eq!(super::research_registration::old_products(&pool).await, old);
    })
    .await
    .expect("bounded complete export and integrity integration");
}

#[sqlx::test(migrations = "./migrations")]
async fn comparison_report_export_network_limits_and_first_failure_recovery(pool: PgPool) {
    tokio::time::timeout(Duration::from_secs(300), async {
        let (store, reg, full) = ready(&pool).await;
        let facts = super::comparison_worker::facts(&pool, reg.job_id()).await;
        let old = super::research_registration::old_products(&pool).await;
        let root = Export::new();
        let input = root.0.join("read.json");
        write(&input, &full.context.request().unwrap());
        let output = root.0.join("export");
        let server = TcpApp::start(dx::api::router(store.clone())).await;
        let reference = root.0.join("uninterrupted");
        success(export(&input, &reference, &server.url).await);
        let original = artifacts(&reference);
        let (bad, hits) = broken(&store, Fault::NetworkFailure).await;
        rejected(export(&input, &output, &bad.url).await);
        assert!(hits.load(Ordering::SeqCst) > 0);
        assert!(!output.join("report").exists());
        let context = std::fs::read(output.join("context.json")).unwrap();
        success(export(&input, &output, &server.url).await);
        assert_eq!(std::fs::read(output.join("context.json")).unwrap(), context);
        assert_eq!(
            dx::cli::comparison_report::read_view(&output.join("report/view.json")).unwrap(),
            full
        );
        unchanged(&output, &original);
        let before = artifacts(&output);
        for kind in [Fault::NetworkFailure, Fault::OversizedResponse] {
            let (bad, hits) = broken(&store, kind).await;
            let result = export(&input, &output, &bad.url).await;
            if matches!(kind, Fault::OversizedResponse) {
                assert!(
                    String::from_utf8_lossy(&result.stderr).contains("curl: (63)"),
                    "{}",
                    String::from_utf8_lossy(&result.stderr)
                );
            }
            rejected(result);
            assert!(hits.load(Ordering::SeqCst) > 0, "{kind:?}");
            unchanged(&output, &before);
        }
        assert_eq!(
            super::comparison_worker::facts(&pool, reg.job_id()).await,
            facts
        );
        assert_eq!(super::research_registration::old_products(&pool).await, old);
    })
    .await
    .expect("bounded network failure and recovery integration");
}

#[sqlx::test(migrations = "./migrations")]
async fn comparison_report_export_interrupt_and_concurrent_process_keep_old(pool: PgPool) {
    tokio::time::timeout(Duration::from_secs(300), async {
        let (store, reg, full) = ready(&pool).await;
        let facts = super::comparison_worker::facts(&pool, reg.job_id()).await;
        let old = super::research_registration::old_products(&pool).await;
        let root = Export::new();
        let input = root.0.join("read.json");
        write(&input, &full.context.request().unwrap());
        let output = root.0.join("export");
        let server = TcpApp::start(dx::api::router(store.clone())).await;
        success(export(&input, &output, &server.url).await);
        let before = artifacts(&output);
        interrupt(&input, &output, &store).await;
        unchanged(&output, &before);
        assert_eq!(
            super::comparison_worker::facts(&pool, reg.job_id()).await,
            facts
        );
        assert_eq!(super::research_registration::old_products(&pool).await, old);
    })
    .await
    .expect("bounded process interruption and lock integration");
}

#[sqlx::test(migrations = "./migrations")]
async fn comparison_report_export_partial_never_expands_after_later_publication(pool: PgPool) {
    let owned = pool.clone();
    let (store, reg, models, page) =
        tokio::spawn(
            async move { super::comparison_prediction_publication::published(&owned).await },
        )
        .await
        .unwrap();
    drop((models, page));
    let query = ComparisonViewRequest {
        job_id: reg.job_id(),
        read_as_of: chrono::DateTime::from_timestamp(
            (chrono::Utc::now() + chrono::Duration::days(1)).timestamp(),
            120_000_000,
        )
        .unwrap(),
        through_units: None,
    };
    let partial = store.comparison_view(&query).await.unwrap();
    assert!(partial.partial && partial.published_prediction_samples > 0);
    let root = Export::new();
    let input = root.0.join("read.json");
    write(&input, &query);
    let output = root.0.join("export");
    let server = TcpApp::start(dx::api::router(store.clone())).await;
    success(export(&input, &output, &server.url).await);
    let original = artifacts(&output);
    assert!(!output.join("report/summary.json").exists());
    assert_eq!(
        dx::cli::comparison_report::read_view(&output.join("report/view.json")).unwrap(),
        partial
    );
    let (_sender, stop) = watch::channel(false);
    run_m1_worker(&store, &FrozenEvidenceOnly, stop, true, Some(reg.job_id()))
        .await
        .unwrap();
    assert!(!store.comparison_view(&query).await.unwrap().partial);
    let facts = super::comparison_worker::facts(&pool, reg.job_id()).await;
    success(export(&input, &output, &server.url).await);
    unchanged(&output, &original);
    assert_eq!(
        super::comparison_worker::facts(&pool, reg.job_id()).await,
        facts
    );
}

#[sqlx::test(migrations = "./migrations")]
async fn comparison_report_export_zero_unpublished_cancelled_and_request_bounds(pool: PgPool) {
    let owned = pool.clone();
    let (store, id) = tokio::spawn(async move {
        let (store, original) = super::comparison_model_persistence::empty_source(&owned).await;
        let id = store
            .create_comparison_job(&super::comparison_samples::request(&original))
            .await
            .unwrap()
            .id;
        (store, id)
    })
    .await
    .unwrap();
    let root = Export::new();
    let input = root.0.join("read.json");
    let server = TcpApp::start(dx::api::router(store.clone())).await;
    let empty = view(&store, id).await;
    write(&input, &empty.context.request().unwrap());
    let output = root.0.join("cancelled");
    success(export(&input, &output, &server.url).await);
    let before = artifacts(&output);
    assert!(!output.join("report/models").exists());
    assert!(!output.join("report/pages").exists());
    store.cancel_m1(id).await.unwrap();
    let cancelled = super::comparison_worker::facts(&pool, id).await;
    success(export(&input, &output, &server.url).await);
    unchanged(&output, &before);
    assert_eq!(super::comparison_worker::facts(&pool, id).await, cancelled);

    let original = store.comparison_registration(id).await.unwrap();
    let mut request = original.request().clone();
    request.intent_key = format!("synthetic-empty-export-{}", Uuid::new_v4());
    let complete_id = store.create_comparison_job(&request).await.unwrap().id;
    let (_sender, stop) = watch::channel(false);
    run_m1_worker(&store, &FrozenEvidenceOnly, stop, true, Some(complete_id))
        .await
        .unwrap();
    let full = view(&store, complete_id).await;
    assert!(!full.partial && full.original.counts.registered == 0);
    write(&input, &full.context.request().unwrap());
    let complete = root.0.join("complete");
    success(export(&input, &complete, &server.url).await);
    assert!(complete.join("report/summary.json").is_file());
    assert!(!complete.join("report/pages").exists());
    let scan = dx::cli::comparison_report::verify(&complete.join("report")).unwrap();
    assert_eq!((scan.samples, scan.pages, scan.models), (0, 0, 7));
    let original = artifacts(&complete);
    // Preserve a user's local alteration instead of overwriting it on repetition.
    let report_path = complete.join("report/report.md");
    let report_bytes = std::fs::read(&report_path).unwrap();
    std::fs::write(&report_path, b"synthetic local edit\n").unwrap();
    let edited = artifacts(&complete);
    rejected(export(&input, &complete, &server.url).await);
    unchanged(&complete, &edited);
    std::fs::write(report_path, report_bytes).unwrap();
    for change in [
        json!({"through_units":777}),
        json!({"read_as_of":"2026-12-01"}),
        json!({"filter":{}}),
        json!({"through_units":false}),
    ] {
        let mut value = serde_json::to_value(full.context.request().unwrap()).unwrap();
        value
            .as_object_mut()
            .unwrap()
            .extend(change.as_object().unwrap().clone());
        write(&input, &value);
        rejected(export(&input, &complete, &server.url).await);
        unchanged(&complete, &original);
    }
}
