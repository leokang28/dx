//! Offline CLI output from actual stored pages; no database is available to the renderer.
use super::*;
use dx::application::{research_pages::*, research_queries::*, research_runs::ResearchRepository};
use std::{
    path::{Path, PathBuf},
    process::{Command, Output},
};

fn directory() -> PathBuf {
    let dir = std::env::temp_dir().join(format!("dx-research-render-{}", Uuid::new_v4()));
    std::fs::create_dir(&dir).unwrap();
    dir
}
fn write(path: &Path, value: &impl serde::Serialize) {
    std::fs::write(path, serde_json::to_vec(value).unwrap()).unwrap();
}
async fn cli(dir: &Path, check_view: bool) -> Output {
    let dir = dir.to_owned();
    tokio::task::spawn_blocking(move || {
        let mut command = Command::new("timeout");
        command.args(["30s", env!("CARGO_BIN_EXE_dx")]);
        if check_view {
            command
                .args(["research-check-view", "--file"])
                .arg(dir.join("view.json"));
        } else {
            command.args(["research-render", "--directory"]).arg(dir);
        }
        command
            .env_remove("DATABASE_URL")
            .env_remove("DX_SOURCE_DATABASE_URL")
            .current_dir(std::env::temp_dir())
            .output()
            .unwrap()
    })
    .await
    .unwrap()
}
fn successful(output: Output) -> Vec<u8> {
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    output.stdout
}
async fn fixture(pool: &PgPool) -> (PgStore, Uuid) {
    let pool = pool.clone();
    let (store, _, id) =
        tokio::spawn(async move { super::research_registration::registered(&pool).await })
            .await
            .unwrap();
    let (_sender, stop) = watch::channel(false);
    run_m1_worker(&store, &FrozenEvidenceOnly, stop, true, Some(id))
        .await
        .unwrap();
    (store, id)
}
async fn view(
    store: &PgStore,
    id: Uuid,
    through_batches: Option<usize>,
    include_result: bool,
) -> ResearchView {
    let registered = store.research_registration(id).await.unwrap();
    store
        .research_view(&ResearchViewRequest {
            job_id: id,
            read_as_of: registered.registered_at + chrono::Duration::days(1),
            through_batches,
            include_result,
        })
        .await
        .unwrap()
}
async fn save(store: &PgStore, view: &ResearchView, dir: &Path) {
    write(&dir.join("view.json"), view);
    for batch in 0..view.batches.len() {
        let sub = dir.join(format!("pages/{batch:03}"));
        std::fs::create_dir_all(&sub).unwrap();
        let request = ResearchPageRequest {
            context: view.context.clone(),
            batch,
        };
        write(
            &sub.join("samples.json"),
            &store.research_sample_page(&request).await.unwrap(),
        );
        write(
            &sub.join("exclusions.json"),
            &store.research_exclusion_page(&request).await.unwrap(),
        );
    }
}

pub(super) async fn assert_empty(view: &ResearchView) {
    let dir = directory();
    write(&dir.join("view.json"), view);
    let text = String::from_utf8(successful(cli(&dir, false).await)).unwrap();
    assert!(text.contains("实验准备已完整封存") && text.contains("insufficient_data"));
    assert!(text.contains("0 / 0 批、0 / 0 样本") && text.contains("本固定前缀核验完成：0 样本"));
    assert!(!text.contains("本报告是已冻结的部分视图"));
    std::fs::remove_dir_all(dir).unwrap();
}

#[sqlx::test(migrations = "./migrations")]
async fn research_report_render_keeps_full_denominator_exact_labels_all_rows_and_partial_meaning(
    pool: PgPool,
) {
    let (store, id) = fixture(&pool).await;
    let view = view(&store, id, None, true).await;
    let dir = directory();
    save(&store, &view, &dir).await;
    let canonical = successful(cli(&dir, true).await);
    assert_eq!(
        serde_json::from_slice::<serde_json::Value>(&canonical).unwrap(),
        serde_json::to_value(&view).unwrap()
    );
    let first = successful(cli(&dir, false).await);
    let text = std::str::from_utf8(&first).unwrap();
    assert!(text.contains("实验准备已完整封存") && text.contains("insufficient_data"));
    assert!(text.contains("事后历史模拟") && text.contains("模型未拟合"));
    assert!(text.contains(&format!("来源入册 {}", view.counts.registered)));
    assert!(text.contains(&format!(
        "本固定前缀核验完成：{} 样本",
        view.committed_samples
    )));
    assert_eq!(
        text.matches("[样本](pages/").count(),
        view.committed_samples
    );
    for batch in 0..view.batches.len() {
        let page: ResearchSamplePage = serde_json::from_slice(
            &std::fs::read(dir.join(format!("pages/{batch:03}/samples.json"))).unwrap(),
        )
        .unwrap();
        for row in &page.batch.samples {
            assert!(text.contains(&row.candidate.sample_id));
            if let Some(label) = &row.outcome.label {
                use dx::domain::research_labels::ResearchLabelValue;
                let exact = match &label.value {
                    Some(ResearchLabelValue::Continuous { value }) => Some(value),
                    Some(ResearchLabelValue::Binary { measurement, .. }) => Some(measurement),
                    None => None,
                };
                if let Some(exact) = exact {
                    assert!(text.contains(exact));
                }
            }
        }
    }
    assert_eq!(first, successful(cli(&dir, false).await));
    let partial = store
        .research_view(&ResearchViewRequest {
            job_id: id,
            read_as_of: view.context.read_as_of,
            through_batches: Some(1),
            include_result: false,
        })
        .await
        .unwrap();
    let partial_dir = directory();
    save(&store, &partial, &partial_dir).await;
    let text = String::from_utf8(successful(cli(&partial_dir, false).await)).unwrap();
    assert!(text.contains("本报告是已冻结的部分视图"));
    assert!(!text.contains("实验准备已完整封存"));
    assert!(text.contains(&format!("来源入册 {}", view.counts.registered)));
    assert_eq!(
        text.matches("[样本](pages/").count(),
        partial.committed_samples
    );
    let empty = store
        .research_view(&ResearchViewRequest {
            job_id: id,
            read_as_of: view.context.read_as_of,
            through_batches: Some(0),
            include_result: false,
        })
        .await
        .unwrap();
    write(&partial_dir.join("view.json"), &empty);
    let text = String::from_utf8(successful(cli(&partial_dir, false).await)).unwrap();
    assert!(text.contains("本报告是已冻结的部分视图"));
    assert!(text.contains("本固定前缀核验完成：0 样本"));
    assert_eq!(text.matches("[样本](pages/").count(), 0);
    // Synthetic presentation evidence only, never written back as database provenance.
    use dx::domain::research_capabilities::{
        ResearchCapabilityEvidence, ResearchFeatureFamily, derive_capabilities,
    };
    let mut display = empty;
    let mut sources = display.capabilities.sources.clone();
    let ResearchCapabilityEvidence::Available { limitations, .. } = sources[0]
        .families
        .get_mut(&ResearchFeatureFamily::PriceHistory)
        .unwrap()
    else {
        panic!("fixture price evidence is required")
    };
    limitations.push("synthetic_<tag>|[link](x)\n".into());
    display.capabilities = derive_capabilities(
        sources,
        &display.configuration.target.response,
        &display.configuration.random_seed,
        &display.configuration.rules,
    )
    .unwrap();
    display.context.view_hash = display.fingerprint().unwrap();
    write(&partial_dir.join("view.json"), &display);
    let text = String::from_utf8(successful(cli(&partial_dir, false).await)).unwrap();
    assert!(text.contains("&lt;tag&gt;&#124;&#91;link&#93;"));
    assert!(!text.contains("<tag>") && !text.contains("[link](x)"));
    std::fs::remove_dir_all(dir).unwrap();
    std::fs::remove_dir_all(partial_dir).unwrap();
}

#[sqlx::test(migrations = "./migrations")]
async fn research_report_render_rejects_missing_mixed_rehashed_and_omitted_local_pages(
    pool: PgPool,
) {
    let (store, id) = fixture(&pool).await;
    let view = view(&store, id, None, true).await;
    let dir = directory();
    save(&store, &view, &dir).await;
    let samples = dir.join("pages/000/samples.json");
    let exclusions = dir.join("pages/000/exclusions.json");
    let original = std::fs::read(&samples).unwrap();
    let original_exclusions = std::fs::read(&exclusions).unwrap();
    std::fs::remove_file(&samples).unwrap();
    assert!(!cli(&dir, false).await.status.success());
    std::fs::write(&samples, &original).unwrap();
    let mut page: ResearchSamplePage = serde_json::from_slice(&original).unwrap();
    page.context.target_hash = "f".repeat(64);
    write(&samples, &page);
    assert!(!cli(&dir, false).await.status.success());
    page = serde_json::from_slice(&original).unwrap();
    page.batch.samples[0].dependency.combined_group_id = "f".repeat(64);
    page.batch.samples[0].content_hash = page.batch.samples[0]
        .fingerprint(&view.configuration.rules)
        .unwrap();
    page.batch.content_hash = page.batch.fingerprint(&view.configuration.rules).unwrap();
    write(&samples, &page);
    assert!(!cli(&dir, false).await.status.success());
    std::fs::write(&samples, &original).unwrap();
    let mut excluded: ResearchExclusionPage = serde_json::from_slice(&original_exclusions).unwrap();
    assert!(excluded.excluded.pop().is_some());
    write(&exclusions, &excluded);
    assert!(!cli(&dir, false).await.status.success());
    std::fs::write(&exclusions, &original_exclusions).unwrap();
    assert!(cli(&dir, false).await.status.success());
    let file = std::fs::File::create(&samples).unwrap();
    file.set_len(RESEARCH_PAGE_BYTES as u64 + 1).unwrap();
    assert!(!cli(&dir, false).await.status.success());
    let mut changed = serde_json::to_value(&view).unwrap();
    changed["counts"]["registered"] = 0.into();
    write(&dir.join("view.json"), &changed);
    assert!(!cli(&dir, true).await.status.success());
    let view_path = dir.join("view.json");
    std::fs::remove_file(&view_path).unwrap();
    assert!(
        Command::new("mkfifo")
            .arg(&view_path)
            .status()
            .unwrap()
            .success()
    );
    let rejected = cli(&dir, true).await;
    assert!(!rejected.status.success());
    assert_ne!(
        rejected.status.code(),
        Some(124),
        "FIFO must be rejected before opening"
    );
    assert!(String::from_utf8_lossy(&rejected.stderr).contains("regular file required"));
    std::fs::remove_dir_all(dir).unwrap();
}
