//! Actual public exports and offline CLI, with synthetic source provenance retained.
use super::{
    comparison_body_queries::{ready, view},
    comparison_report_input::export,
    *,
};
use dx::application::{
    comparison_queries::ComparisonQueryRepository, comparison_runs::ComparisonRepository,
};
use std::{
    io::{self, Write},
    path::Path,
    process::{Command, Output, Stdio},
};

async fn cli(directory: &Path, check_view: bool, broken_stdout: bool) -> Output {
    let directory = directory.to_owned();
    tokio::task::spawn_blocking(move || {
        let mut command = Command::new("timeout");
        command.args(["30s", env!("CARGO_BIN_EXE_dx")]);
        if check_view {
            command
                .args(["comparison-check-view", "--file"])
                .arg(directory.join("view.json"));
        } else {
            command
                .args(["comparison-render", "--directory"])
                .arg(directory);
        }
        command
            .env_remove("DATABASE_URL")
            .env_remove("DX_SOURCE_DATABASE_URL")
            .current_dir(std::env::temp_dir());
        if broken_stdout {
            command.stdout(Stdio::from(
                std::fs::OpenOptions::new()
                    .write(true)
                    .open("/dev/full")
                    .unwrap(),
            ));
        }
        command.output().unwrap()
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
#[derive(Default)]
struct FlushFailure {
    written: usize,
}
impl Write for FlushFailure {
    fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
        self.written += bytes.len();
        Ok(bytes.len())
    }
    fn flush(&mut self) -> io::Result<()> {
        Err(io::Error::other("synthetic_flush_failure"))
    }
}

#[sqlx::test(migrations = "./migrations")]
async fn comparison_report_render_actual_cli_complete_repeat_and_delivery_failures(pool: PgPool) {
    let (store, reg, full) = ready(&pool).await;
    let before = super::comparison_worker::facts(&pool, reg.job_id()).await;
    let old = super::research_registration::old_products(&pool).await;
    let directory = export(&store, &full).await;
    sqlx::query("DROP TABLE stock_daily,news_article")
        .execute(&pool)
        .await
        .unwrap();
    let checked: dx::application::comparison_queries::ComparisonView =
        serde_json::from_slice(&successful(cli(&directory.0, true, false).await)).unwrap();
    assert_eq!(checked, full);
    let first = successful(cli(&directory.0, false, false).await);
    assert_eq!(first, successful(cli(&directory.0, false, false).await));
    let text = std::str::from_utf8(&first).unwrap();
    assert_eq!(
        text.matches("### 样本序号 ").count(),
        full.original.counts.registered
    );
    assert_eq!(
        text.matches("#### B").count(),
        full.original.counts.registered * 7
    );
    assert_eq!(
        text.matches("## 预测原页 ").count(),
        full.plan.input_pages().len()
    );
    assert!((0..7).all(|i| text.contains(&format!("## B{i}："))));
    for required in [
        "研究资格未通过",
        "未知标签不补零",
        "延迟上界",
        "训练段",
        "最终测试段",
        "synthetic",
        "全部输入核验通过",
        "未校准",
        "四段区间外",
    ] {
        assert!(text.contains(required), "missing {required}");
    }
    assert!(!text.contains("owner_token") && !text.contains("已验证的上涨概率"));
    let mut library = Vec::new();
    let scan = dx::cli::comparison_report::render(&directory.0, &mut library).unwrap();
    assert_eq!(first, library);
    assert_eq!(
        serde_json::to_value(scan).unwrap(),
        serde_json::to_value(dx::cli::comparison_report::verify(&directory.0).unwrap()).unwrap()
    );
    assert!(!cli(&directory.0, false, true).await.status.success());
    assert!(!cli(&directory.0, true, true).await.status.success());
    let mut failed = FlushFailure::default();
    let error = dx::cli::comparison_report::render(&directory.0, &mut failed).unwrap_err();
    assert!(error.to_string().contains("synthetic_flush_failure"));
    assert!(failed.written > 0);
    let path = directory.0.join("pages/000/prediction.json");
    let saved = std::fs::read(&path).unwrap();
    std::fs::remove_file(&path).unwrap();
    let missing = cli(&directory.0, false, false).await;
    assert!(!missing.status.success());
    assert!(!String::from_utf8_lossy(&missing.stdout).contains("全部输入核验通过"));
    std::fs::write(path, saved).unwrap();
    assert_eq!(
        before,
        super::comparison_worker::facts(&pool, reg.job_id()).await
    );
    assert_eq!(old, super::research_registration::old_products(&pool).await);
}

#[sqlx::test(migrations = "./migrations")]
async fn comparison_report_render_empty_and_partial_keep_unpublished_distinct(pool: PgPool) {
    let p = pool.clone();
    let (store, id) = tokio::spawn(async move {
        let (store, original) = super::comparison_model_persistence::empty_source(&p).await;
        let id = store
            .create_comparison_job(&super::comparison_samples::request(&original))
            .await
            .unwrap()
            .id;
        let (_sender, stop) = watch::channel(false);
        run_m1_worker(&store, &FrozenEvidenceOnly, stop, true, Some(id))
            .await
            .unwrap();
        (store, id)
    })
    .await
    .unwrap();
    let full = view(&store, id).await;
    let before = super::comparison_worker::facts(&pool, id).await;
    let directory = export(&store, &full).await;
    let complete = String::from_utf8(successful(cli(&directory.0, false, false).await)).unwrap();
    assert!(complete.contains("原登记范围为零样本") && complete.contains("完整发布"));
    assert_eq!(
        complete
            .lines()
            .filter(|line| line.starts_with("## B"))
            .count(),
        7
    );
    assert_eq!(complete.matches("### 样本序号 ").count(), 0);
    for n in [0, 1, 7] {
        let mut request = full.context.request().unwrap();
        request.through_units = Some(n);
        let partial = store.comparison_view(&request).await.unwrap();
        let directory = export(&store, &partial).await;
        let text = String::from_utf8(successful(cli(&directory.0, false, false).await)).unwrap();
        assert!(
            text.contains("部分发布")
                && text.contains("尚未发布")
                && text.contains("全部输入核验通过")
        );
        assert_eq!(
            text.lines().filter(|line| line.starts_with("## B")).count(),
            n
        );
        assert!(!text.contains("## 检测结果与完整分母"));
    }
    assert_eq!(before, super::comparison_worker::facts(&pool, id).await);
}

#[sqlx::test(migrations = "./migrations")]
async fn comparison_report_render_cancelled_visible_prefix_and_original_results(pool: PgPool) {
    let p = pool.clone();
    let (store, reg, models, prepared) =
        tokio::spawn(async move { super::comparison_prediction_publication::published(&p).await })
            .await
            .unwrap();
    drop((models, prepared));
    let fixed = view(&store, reg.job_id()).await;
    store.cancel_m1(reg.job_id()).await.unwrap();
    let before = super::comparison_worker::facts(&pool, reg.job_id()).await;
    let directory = export(&store, &fixed).await;
    let first = successful(cli(&directory.0, false, false).await);
    assert_eq!(first, successful(cli(&directory.0, false, false).await));
    let text = String::from_utf8(first).unwrap();
    assert!(text.contains("部分发布") && text.contains("全部输入核验通过"));
    assert!(!text.contains("## 检测结果与完整分母"));
    assert_eq!(
        text.matches("### 样本序号 ").count(),
        fixed.published_prediction_samples
    );
    assert_eq!(
        before,
        super::comparison_worker::facts(&pool, reg.job_id()).await
    );
    assert_eq!(store.m1_job(reg.job_id()).await.unwrap().state, "cancelled");
}
