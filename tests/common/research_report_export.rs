//! Real TCP + curl script + offline Rust validation over SQLx-owned PostgreSQL.
use super::*;
use dx::application::{
    research_pages::RESEARCH_PAGE_BYTES, research_persistence::ResearchPersistenceRepository,
    research_queries::*, research_runs::ResearchRepository,
};
use std::{
    collections::BTreeMap,
    path::{Path, PathBuf},
    process::{Command, Output},
    sync::{
        Arc,
        atomic::{AtomicUsize, Ordering},
    },
    time::{Duration, Instant},
};
pub(super) struct TcpApp {
    pub(super) url: String,
    task: tokio::task::JoinHandle<()>,
}
impl TcpApp {
    pub(super) async fn start(app: axum::Router) -> Self {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let url = format!("http://{}", listener.local_addr().unwrap());
        let task = tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
        Self { url, task }
    }
}
impl Drop for TcpApp {
    fn drop(&mut self) {
        self.task.abort();
    }
}
fn directory() -> PathBuf {
    let p = std::env::temp_dir().join(format!("dx-research-export-{}", Uuid::new_v4()));
    std::fs::create_dir(&p).unwrap();
    p
}
pub(super) fn write(path: &Path, value: &impl serde::Serialize) {
    std::fs::write(path, serde_json::to_vec(value).unwrap()).unwrap();
}
async fn export(input: &Path, output: &Path, url: &str, deadline: Instant) -> Output {
    let seconds = deadline
        .saturating_duration_since(Instant::now())
        .as_secs()
        .min(90);
    assert!(seconds > 0);
    let (input, output, url) = (input.to_owned(), output.to_owned(), url.to_owned());
    tokio::task::spawn_blocking(move || {
        Command::new("timeout")
            .args([
                "--kill-after=2s",
                &format!("{seconds}s"),
                "bash",
                "scripts/research-report.sh",
            ])
            .arg(input)
            .arg(output)
            .env("DX_API_URL", url)
            .env("DX_BIN", env!("CARGO_BIN_EXE_dx"))
            .env_remove("DATABASE_URL")
            .env_remove("DX_SOURCE_DATABASE_URL")
            .current_dir(env!("CARGO_MANIFEST_DIR"))
            .output()
            .unwrap()
    })
    .await
    .unwrap()
}
fn success(result: Output) {
    assert!(
        result.status.success(),
        "{}",
        String::from_utf8_lossy(&result.stderr)
    );
}
pub(super) fn artifacts(dir: &Path) -> BTreeMap<PathBuf, Vec<u8>> {
    fn visit(root: &Path, dir: &Path, files: &mut BTreeMap<PathBuf, Vec<u8>>) {
        for entry in std::fs::read_dir(dir).unwrap() {
            let entry = entry.unwrap();
            let p = entry.path();
            if entry.file_type().unwrap().is_dir() {
                visit(root, &p, files);
            } else if !entry.file_name().to_string_lossy().ends_with(".lock") {
                files.insert(
                    p.strip_prefix(root).unwrap().to_owned(),
                    std::fs::read(p).unwrap(),
                );
            }
        }
    }
    let mut files = BTreeMap::new();
    visit(dir, dir, &mut files);
    files
}
pub(super) fn unchanged(dir: &Path, old: &BTreeMap<PathBuf, Vec<u8>>) {
    assert_eq!(artifacts(dir), *old);
}
#[derive(Clone, Copy, Debug)]
enum Fault {
    MissingSample,
    MixedContext,
    OmittedExclusion,
    NetworkFailure,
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
    let selected = if matches!(state.kind, Fault::OmittedExclusion) {
        request.uri().path().ends_with("/exclusions")
    } else {
        request.uri().path().ends_with("/pages")
    };
    let response = next.run(request).await;
    if !selected || !response.status().is_success() {
        return response;
    }
    state.hits.fetch_add(1, Ordering::SeqCst);
    if matches!(state.kind, Fault::Stall) {
        tokio::time::sleep(Duration::from_secs(120)).await;
        return response;
    }
    if matches!(state.kind, Fault::NetworkFailure) {
        return axum::http::StatusCode::SERVICE_UNAVAILABLE.into_response();
    }
    let body = axum::body::to_bytes(response.into_body(), RESEARCH_PAGE_BYTES)
        .await
        .unwrap();
    let mut body: serde_json::Value = serde_json::from_slice(&body).unwrap();
    match state.kind {
        Fault::MissingSample => {
            assert!(
                body["batch"]["samples"]
                    .as_array_mut()
                    .unwrap()
                    .pop()
                    .is_some()
            );
        }
        Fault::MixedContext => body["context"]["target_hash"] = "f".repeat(64).into(),
        Fault::OmittedExclusion => {
            assert!(body["excluded"].as_array_mut().unwrap().pop().is_some());
        }
        Fault::NetworkFailure | Fault::Stall => unreachable!(),
    }
    axum::Json(body).into_response()
}

pub(super) async fn assert_empty(store: &PgStore, view: &ResearchView) {
    let root = directory();
    let input = root.join("read.json");
    write(&input, &view.context.request().unwrap());
    let output = root.join("report");
    let server = TcpApp::start(dx::api::router(store.clone())).await;
    success(
        export(
            &input,
            &output,
            &server.url,
            Instant::now() + Duration::from_secs(30),
        )
        .await,
    );
    let text = std::fs::read_to_string(output.join("summary.md")).unwrap();
    assert!(text.contains("0 / 0 批、0 / 0 样本") && text.contains("insufficient_data"));
    assert!(!output.join("pages").exists());
    std::fs::remove_dir_all(root).unwrap();
}

#[sqlx::test(migrations = "./migrations")]
async fn research_report_export_freezes_partial_prefix_publishes_complete_and_preserves_old_on_faults(
    pool: PgPool,
) {
    tokio::time::timeout(Duration::from_secs(240), async {
        let deadline = Instant::now() + Duration::from_secs(230);
        let owned = pool.clone();
        let (store, _, id) =
            tokio::spawn(async move { super::research_registration::registered(&owned).await })
                .await
                .unwrap();
        let input = store.research_registration(id).await.unwrap();
        let old = super::research_registration::old_products(&pool).await;
        let mut lease = store.claim_m1(Some(id)).await.unwrap().unwrap();
        lease.job = store
            .commit_research_batch(
                &lease,
                &input.prepared.batch(0, &input.request.rules).unwrap(),
            )
            .await
            .unwrap();
        store.end_m1(&lease, None).await.unwrap();
        let query = ResearchViewRequest {
            job_id: id,
            read_as_of: chrono::DateTime::from_timestamp(
                (input.registered_at + chrono::Duration::days(1)).timestamp(),
                120_000_000,
            )
            .unwrap(),
            through_batches: None,
            include_result: true,
        };
        let partial = store.research_view(&query).await.unwrap();
        assert!(partial.partial);
        assert_eq!(partial.batches.len(), 1);
        let root = directory();
        let path = root.join("read.json");
        write(&path, &query);
        let partial_dir = root.join("partial");
        let full_dir = root.join("complete");
        let server = TcpApp::start(dx::api::router(store.clone())).await;
        success(export(&path, &partial_dir, &server.url, deadline).await);
        let partial_files = artifacts(&partial_dir);
        assert!(
            std::str::from_utf8(&partial_files[Path::new("summary.md")])
                .unwrap()
                .contains("本报告是已冻结的部分视图")
        );
        let (_sender, stop) = watch::channel(false);
        run_m1_worker(&store, &FrozenEvidenceOnly, stop, true, Some(id))
            .await
            .unwrap();
        success(export(&path, &partial_dir, &server.url, deadline).await);
        unchanged(&partial_dir, &partial_files);
        let view = store.research_view(&query).await.unwrap();
        assert!(!view.partial);
        success(export(&path, &full_dir, &server.url, deadline).await);
        let full_files = artifacts(&full_dir);
        let rendered: ResearchView =
            serde_json::from_slice(&full_files[Path::new("view.json")]).unwrap();
        assert_eq!(rendered, view);
        let text = std::str::from_utf8(&full_files[Path::new("summary.md")]).unwrap();
        assert!(text.contains("实验准备已完整封存") && text.contains("insufficient_data"));
        assert_eq!(
            text.matches("[样本](pages/").count(),
            view.counts.registered
        );
        assert_eq!(full_files.len(), 5 + view.batches.len() * 2);
        success(export(&path, &full_dir, &server.url, deadline).await);
        unchanged(&full_dir, &full_files);
        for kind in [
            Fault::MissingSample,
            Fault::MixedContext,
            Fault::OmittedExclusion,
            Fault::NetworkFailure,
        ] {
            let hits = Arc::new(AtomicUsize::new(0));
            let app = dx::api::router(store.clone()).layer(axum::middleware::from_fn_with_state(
                Corrupt {
                    kind,
                    hits: hits.clone(),
                },
                corrupt,
            ));
            let broken = TcpApp::start(app).await;
            let result = export(&path, &full_dir, &broken.url, deadline).await;
            assert!(!result.status.success(), "accepted {kind:?}");
            assert!(
                !matches!(result.status.code(), Some(124 | 137)),
                "timed out: {kind:?}"
            );
            assert!(hits.load(Ordering::SeqCst) > 0);
            unchanged(&full_dir, &full_files);
        }
        // Interrupt our own process group after the real first page was read but
        // before the TCP response is returned. Existing published files must survive.
        use std::os::unix::process::CommandExt;
        let hits = Arc::new(AtomicUsize::new(0));
        let app = dx::api::router(store.clone()).layer(axum::middleware::from_fn_with_state(
            Corrupt {
                kind: Fault::Stall,
                hits: hits.clone(),
            },
            corrupt,
        ));
        let stalled = TcpApp::start(app).await;
        let mut child = Command::new("bash")
            .arg("scripts/research-report.sh")
            .arg(&path)
            .arg(&full_dir)
            .env("DX_API_URL", &stalled.url)
            .env("DX_BIN", env!("CARGO_BIN_EXE_dx"))
            .env_remove("DATABASE_URL")
            .env_remove("DX_SOURCE_DATABASE_URL")
            .current_dir(env!("CARGO_MANIFEST_DIR"))
            .stdout(std::process::Stdio::piped())
            .stderr(std::process::Stdio::piped())
            .process_group(0)
            .spawn()
            .unwrap();
        tokio::time::timeout(Duration::from_secs(20), async {
            while hits.load(Ordering::SeqCst) == 0 {
                assert!(
                    child.try_wait().unwrap().is_none(),
                    "export exited before interruption boundary"
                );
                tokio::time::sleep(Duration::from_millis(10)).await;
            }
        })
        .await
        .expect("actual sample response reached");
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
        unchanged(&full_dir, &full_files);
        drop(stalled);
        let bad = root.join("bad.json");
        let mut different = query.clone();
        different.include_result = false;
        write(&bad, &different);
        assert!(
            !export(&bad, &full_dir, &server.url, deadline)
                .await
                .status
                .success()
        );
        unchanged(&full_dir, &full_files);
        assert_eq!(old, super::research_registration::old_products(&pool).await);
        std::fs::remove_dir_all(root).unwrap();
    })
    .await
    .expect("complete export integration remains bounded");
}
