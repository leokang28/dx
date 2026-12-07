//! Synthetic sealed sources, real PostgreSQL, TCP HTTP and the actual export script.
use super::*;
use dx::application::{
    history_driver::drive_history,
    history_queries::{HistoryDayDetail, HistoryQueryRepository, HistoryView, HistoryViewRequest},
    history_runs::HistoryRepository,
};
use std::{
    collections::{BTreeMap, BTreeSet},
    path::{Path, PathBuf},
    process::{Command, Output},
    sync::{
        Arc,
        atomic::{AtomicUsize, Ordering},
    },
    time::{Duration, Instant},
};

struct TcpApp {
    url: String,
    task: tokio::task::JoinHandle<()>,
}
impl TcpApp {
    async fn start(app: axum::Router) -> Self {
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

async fn export(request: &Path, dir: &Path, url: &str, deadline: Instant) -> Output {
    let seconds = deadline.saturating_duration_since(Instant::now()).as_secs();
    assert!(
        seconds > 0,
        "history report test exhausted its total budget"
    );
    let timeout = format!("{}s", seconds.min(60));
    let (request, dir, url) = (request.to_owned(), dir.to_owned(), url.to_owned());
    tokio::task::spawn_blocking(move || {
        Command::new("timeout")
            .args([
                "--kill-after=1s",
                &timeout,
                "bash",
                "scripts/history-report.sh",
            ])
            .arg(request)
            .arg(dir)
            .env("DX_API_URL", url)
            .current_dir(env!("CARGO_MANIFEST_DIR"))
            .output()
            .unwrap()
    })
    .await
    .unwrap()
}

fn success(output: Output, phase: &str) {
    assert!(
        output.status.success(),
        "{phase}: status={} stderr={}",
        output.status,
        String::from_utf8_lossy(&output.stderr)
    );
}

fn artifacts(root: &Path) -> BTreeMap<PathBuf, Vec<u8>> {
    fn visit(root: &Path, dir: &Path, files: &mut BTreeMap<PathBuf, Vec<u8>>) {
        for entry in std::fs::read_dir(dir).unwrap() {
            let entry = entry.unwrap();
            let path = entry.path();
            let kind = entry.file_type().unwrap();
            if kind.is_dir() {
                visit(root, &path, files);
            } else {
                assert!(kind.is_file(), "unexpected report artifact: {path:?}");
                if !entry.file_name().to_string_lossy().ends_with(".lock") {
                    files.insert(
                        path.strip_prefix(root).unwrap().to_owned(),
                        std::fs::read(path).unwrap(),
                    );
                }
            }
        }
    }
    let mut files = BTreeMap::new();
    visit(root, root, &mut files);
    files
}

fn unchanged(dir: &Path, before: &BTreeMap<PathBuf, Vec<u8>>, phase: &str) {
    let after = artifacts(dir);
    assert_eq!(
        after.keys().collect::<Vec<_>>(),
        before.keys().collect::<Vec<_>>(),
        "{phase}: artifact inventory changed"
    );
    for (name, bytes) in before {
        assert!(after[name] == *bytes, "{phase}: {name:?} bytes changed");
    }
}

fn json_lines(bytes: &[u8]) -> Vec<serde_json::Value> {
    std::str::from_utf8(bytes)
        .unwrap()
        .lines()
        .map(|line| serde_json::from_str(line).unwrap())
        .collect()
}

fn complete_inventory(dir: &Path, expected: &HistoryView) -> BTreeMap<PathBuf, Vec<u8>> {
    let files = artifacts(dir);
    let mut names: BTreeSet<PathBuf> = [
        "request.json",
        "query.json",
        "context.json",
        "view.json",
        "days.jsonl",
        "summary.md",
    ]
    .into_iter()
    .map(PathBuf::from)
    .collect();
    let view: HistoryView = serde_json::from_slice(&files[Path::new("view.json")]).unwrap();
    view.validate().unwrap();
    assert_eq!(
        serde_json::to_value(&view).unwrap(),
        serde_json::to_value(expected).unwrap()
    );
    let days = json_lines(&files[Path::new("days.jsonl")]);
    assert_eq!(days.len(), expected.days.len());
    for index in &expected.days {
        assert_eq!(days[index.day_index]["kind"], "day");
        assert_eq!(
            days[index.day_index]["index"],
            serde_json::to_value(index).unwrap()
        );
        let prefix = format!("days/{:02}", index.day_index);
        let detail_name = PathBuf::from(format!("{prefix}/detail.json"));
        let states_name = PathBuf::from(format!("{prefix}/states.jsonl"));
        let outcomes_name = PathBuf::from(format!("{prefix}/outcomes.jsonl"));
        let detail: HistoryDayDetail = serde_json::from_slice(&files[&detail_name]).unwrap();
        detail.validate().unwrap();
        assert_eq!(detail.context, expected.context);
        assert_eq!(detail.result.content_hash, index.content_hash);
        let states = json_lines(&files[&states_name]);
        let outcomes = json_lines(&files[&outcomes_name]);
        assert_eq!(states.len(), index.states);
        assert_eq!(outcomes.len(), index.outcomes);
        for (item, reference) in states.iter().zip(&detail.result.states) {
            assert_eq!(item["kind"], "state");
            assert_eq!(item["reference"], serde_json::to_value(reference).unwrap());
        }
        for (item, reference) in outcomes.iter().zip(&detail.result.outcomes) {
            assert_eq!(item["kind"], "outcome");
            assert_eq!(item["reference"], serde_json::to_value(reference).unwrap());
            let windows = item["windows"].as_array().unwrap();
            assert_eq!(windows.len(), 4);
            for (window, horizon) in windows.iter().zip([1, 3, 5, 10]) {
                assert_eq!(window["window"]["clock"]["horizon"], horizon);
                let eligibility = window["eligibility"].as_object().unwrap();
                assert_eq!(eligibility.len(), 10);
                assert!(
                    eligibility
                        .values()
                        .all(|v| v["research_eligible"] == false)
                );
            }
        }
        names.extend([detail_name, states_name, outcomes_name]);
    }
    assert_eq!(files.keys().cloned().collect::<BTreeSet<_>>(), names);
    files
}

#[derive(Clone, Copy, Debug)]
enum Corruption {
    MissingItem,
    MissingEligibility,
    MixedContext,
}
#[derive(Clone)]
struct CorruptPage {
    kind: Corruption,
    hits: Arc<AtomicUsize>,
}
async fn corrupt_pages(
    axum::extract::State(state): axum::extract::State<CorruptPage>,
    request: axum::extract::Request,
    next: axum::middleware::Next,
) -> axum::response::Response {
    use axum::response::IntoResponse;
    let selected = request.uri().path().ends_with("/pages");
    let response = next.run(request).await;
    if !selected || !response.status().is_success() {
        return response;
    }
    let bytes = axum::body::to_bytes(response.into_body(), 128 * 1024 * 1024)
        .await
        .unwrap();
    let mut page: serde_json::Value = serde_json::from_slice(&bytes).unwrap();
    // Alter only a real, nonempty outcome page after valid day/state exports.
    // All source rows and the other HTTP handlers still come from the real router.
    if page["collection"] == "outcomes" && !page["items"].as_array().unwrap().is_empty() {
        match state.kind {
            Corruption::MissingItem => {
                page["items"].as_array_mut().unwrap().pop();
            }
            Corruption::MissingEligibility => {
                assert!(
                    page["items"][0]["windows"][0]
                        .as_object_mut()
                        .unwrap()
                        .remove("eligibility")
                        .is_some()
                );
            }
            Corruption::MixedContext => {
                let other = Uuid::from_u128(999);
                assert_ne!(page["context"]["parent_id"], other.to_string());
                page["context"]["parent_id"] = serde_json::json!(other);
            }
        }
        state.hits.fetch_add(1, Ordering::SeqCst);
    }
    axum::Json(page).into_response()
}

#[sqlx::test]
async fn history_reports_tcp_exports_complete_fixed_prefix_and_preserves_old_artifacts(
    pool: PgPool,
) {
    tokio::time::timeout(Duration::from_secs(200), async {
        // Reserve ten seconds for process termination/diagnostics at the outer bound.
        let deadline = Instant::now() + Duration::from_secs(190);
        let (store, request, job) = tokio::time::timeout(Duration::from_secs(60), async {
            let (store, _, request) = history_sources::fixture(&pool).await;
            assert_eq!(request.sources.len(), 2);
            let job = store.create_history_job(&request).await.unwrap();
            let (_stop, receive) = watch::channel(false);
            let job = drive_history(&store, &FrozenEvidenceOnly, job.id, receive)
                .await
                .unwrap();
            assert_eq!(job.state, "succeeded", "history error: {:?}", job.last_error);
            assert_eq!(job.checkpoint, 2);
            (store, request, job)
        })
        .await
        .expect("real two-day history fixture and driver finish within 60s");
        let query = HistoryViewRequest {
            parent_id: job.id,
            through_day: None,
            // Chrono writes .120Z, while the shell canonical request is .12Z.
            // They must remain the same immutable clock across repeat exports.
            as_of: request.sources[1].as_of + chrono::Duration::milliseconds(120),
        };
        let expected = store.history_view(&query).await.unwrap();
        assert!(!expected.partial);
        assert!(expected.days.iter().all(|day| day.states > 0 && day.outcomes > 0));
        let dir = std::env::temp_dir().join(format!("dx-history-reports-{}", Uuid::new_v4()));
        std::fs::create_dir(&dir).unwrap();
        let input = dir.join("read.json");
        std::fs::write(&input, serde_json::to_vec(&query).unwrap()).unwrap();
        let output = dir.join("complete");
        let server = TcpApp::start(dx::api::router(store.clone())).await;
        success(export(&input, &output, &server.url, deadline).await, "initial full export");
        let before = complete_inventory(&output, &expected);
        let summary = std::str::from_utf8(&before[Path::new("summary.md")]).unwrap();
        assert!(summary.contains("partial=false"));
        assert!(summary.contains("research_eligible=false"));
        success(export(&input, &output, &server.url, deadline).await, "repeated full export");
        unchanged(&output, &before, "repeated full export");

        for kind in [Corruption::MissingItem, Corruption::MissingEligibility, Corruption::MixedContext] {
            let hits = Arc::new(AtomicUsize::new(0));
            let app = dx::api::router(store.clone()).layer(axum::middleware::from_fn_with_state(
                CorruptPage { kind, hits: hits.clone() }, corrupt_pages,
            ));
            let damaged = TcpApp::start(app).await;
            let result = export(&input, &output, &damaged.url, deadline).await;
            assert!(!result.status.success(), "accepted damaged page: {kind:?}");
            assert!(
                !matches!(result.status.code(), Some(124 | 137)),
                "{kind:?}: export timed out instead of rejecting content"
            );
            assert!(hits.load(Ordering::SeqCst) > 0, "{kind:?}: corruption was not exercised");
            unchanged(&output, &before, &format!("rejected {kind:?}"));
        }

        let partial_query = HistoryViewRequest { through_day: Some(0), ..query };
        let partial_view = store.history_view(&partial_query).await.unwrap();
        assert!(partial_view.partial);
        assert_eq!(partial_view.days.len(), 1);
        let partial_input = dir.join("partial-read.json");
        std::fs::write(&partial_input, serde_json::to_vec(&partial_query).unwrap()).unwrap();
        let partial_output = dir.join("partial");
        success(export(&partial_input, &partial_output, &server.url, deadline).await, "partial prefix export");
        let partial = complete_inventory(&partial_output, &partial_view);
        let summary = std::str::from_utf8(&partial[Path::new("summary.md")]).unwrap();
        assert!(summary.contains("partial=true"));
        assert!(summary.contains("部分封存前缀，不能称为完整区间成功"));
        assert!(!summary.contains("partial=false"));
        unchanged(&output, &before, "separate partial export");
        eprintln!("history TCP report: 2 complete days, 3 corruptions rejected, every artifact unchanged, 1 partial day");
        std::fs::remove_dir_all(dir).unwrap();
    })
    .await
    .expect("history report integration stays within its 200s total budget");
}
