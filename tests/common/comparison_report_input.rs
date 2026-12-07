//! Actual synthetic public exports; offline validation never reconnects to sources.
use super::comparison_body_queries::{ready, view};
use super::*;
use dx::application::{
    comparison_body_queries::{read_comparison_model, read_comparison_summary},
    comparison_page_queries::ComparisonPageReader,
    comparison_pages::ComparisonExclusionFilter,
    comparison_queries::{ComparisonQueryRepository, ComparisonView},
    comparison_responses::{
        directory_response, exclusion_response, model_response, prediction_response,
        summary_response,
    },
    comparison_runs::ComparisonRepository,
    comparison_work_plan::ComparisonWorkKind,
};
use dx::domain::policy::content_hash;
use serde_json::{Value, json};
use std::path::{Path, PathBuf};

pub(super) struct Export(pub(super) PathBuf);
impl Export {
    pub(super) fn new() -> Self {
        let path =
            std::env::temp_dir().join(format!("dx-comparison-report-export-{}", Uuid::new_v4()));
        std::fs::create_dir(&path).unwrap();
        Self(path)
    }
    fn write(&self, name: &str, value: &impl serde::Serialize) {
        let path = self.0.join(name);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, serde_json::to_vec(value).unwrap()).unwrap();
    }
}
impl Drop for Export {
    fn drop(&mut self) {
        std::fs::remove_dir_all(&self.0).unwrap();
    }
}
pub(super) async fn export(store: &PgStore, fixed: &ComparisonView) -> Export {
    let directory = Export::new();
    directory.write(
        "view.json",
        &directory_response(fixed, 0, &|| Ok(())).unwrap(),
    );
    for index in &fixed.units {
        if let ComparisonWorkKind::Model { baseline, .. } = index.unit.work {
            let model = read_comparison_model(store, &fixed.context, baseline, &|| Ok(()))
                .await
                .unwrap();
            directory.write(
                &format!("models/{baseline:?}.json"),
                &model_response(&model, 0, &|| Ok(())).unwrap(),
            );
        }
    }
    if !fixed.partial {
        let summary = read_comparison_summary(store, &fixed.context, &|| Ok(()))
            .await
            .unwrap();
        directory.write(
            "summary.json",
            &summary_response(&summary, 0, &|| Ok(())).unwrap(),
        );
    }
    let reader = if fixed
        .units
        .iter()
        .any(|u| matches!(u.unit.work, ComparisonWorkKind::Prediction { .. }))
    {
        Some(
            ComparisonPageReader::open(store, &fixed.context, &|| Ok(()))
                .await
                .unwrap(),
        )
    } else {
        None
    };
    for index in &fixed.units {
        if let ComparisonWorkKind::Prediction { input_page, .. } = index.unit.work {
            let page = reader
                .as_ref()
                .unwrap()
                .prediction_page(input_page, 0, &|| Ok(()))
                .await
                .unwrap();
            let excluded =
                dx::application::comparison_pages::ComparisonExclusionPage::from_predictions(
                    fixed,
                    &page,
                    ComparisonExclusionFilter::default(),
                    0,
                    &|| Ok(()),
                )
                .unwrap();
            directory.write(
                &format!("pages/{input_page:03}/prediction.json"),
                &prediction_response(fixed, &page, 0, &|| Ok(())).unwrap(),
            );
            directory.write(
                &format!("pages/{input_page:03}/exclusions.json"),
                &exclusion_response(fixed, &excluded, 0, &|| Ok(())).unwrap(),
            );
        }
    }
    directory
}
fn check(directory: &Path) -> Value {
    serde_json::to_value(dx::cli::comparison_report::verify(directory).unwrap()).unwrap()
}
fn rehash(value: &mut Value) {
    value["response_hash"] =
        json!(content_hash(&(&value["version"], &value["kind"], &value["payload"])).unwrap());
}
fn changed(directory: &Export, name: &str, change: impl FnOnce(&mut Value)) {
    let path = directory.0.join(name);
    let original = std::fs::read(&path).unwrap();
    let mut value: Value = serde_json::from_slice(&original).unwrap();
    change(&mut value);
    rehash(&mut value);
    std::fs::write(&path, serde_json::to_vec(&value).unwrap()).unwrap();
    assert!(
        dx::cli::comparison_report::verify(&directory.0).is_err(),
        "changed {name} was accepted"
    );
    std::fs::write(path, original).unwrap();
}
#[sqlx::test(migrations = "./migrations")]
async fn comparison_report_input_complete_repeat_all_fields_and_original_rows(pool: PgPool) {
    let (store, reg, full) = ready(&pool).await;
    let before = super::comparison_worker::facts(&pool, reg.job_id()).await;
    let old = super::research_registration::old_products(&pool).await;
    let directory = export(&store, &full).await;
    sqlx::query("DROP TABLE stock_daily,news_article")
        .execute(&pool)
        .await
        .unwrap();
    let result = check(&directory.0);
    assert_eq!(result, check(&directory.0));
    let n = full.original.counts.registered;
    assert_eq!(result["samples"], n);
    assert_eq!(result["model_rows"], n * 7);
    assert_eq!(result["components"], n * 8);
    assert_eq!(result["models"], 7);
    assert_eq!(result["partial"], false);
    assert_eq!(
        dx::cli::comparison_report::read_view(&directory.0.join("view.json")).unwrap(),
        full
    );
    assert_eq!(
        before,
        super::comparison_worker::facts(&pool, reg.job_id()).await
    );
    assert_eq!(old, super::research_registration::old_products(&pool).await);
}
#[sqlx::test(migrations = "./migrations")]
async fn comparison_report_input_rejects_rehashed_binding_body_and_page_damage(pool: PgPool) {
    let (store, reg, full) = ready(&pool).await;
    let directory = export(&store, &full).await;
    let original = check(&directory.0);
    changed(&directory, "models/B0.json", |v| {
        v["payload"]["context"]["job_id"] = json!(Uuid::new_v4())
    });
    changed(&directory, "models/B0.json", |v| {
        v["payload"]["model"]["model"]["prepared"]["model"]["random_seed"] = json!("changed")
    });
    changed(&directory, "models/B1.json", |v| {
        v["payload"]["model"]["publication"]["publication_id"] = json!("a".repeat(64))
    });
    changed(&directory, "models/B1.json", |v| {
        v["payload"]["training"]["publication"]["content_hash"] = json!("b".repeat(64))
    });
    changed(&directory, "summary.json", |v| {
        v["payload"]["summary"]["detection"]["detectors"][0]["total"]["all"]["registered"] =
            json!(0)
    });
    changed(&directory, "summary.json", |v| {
        v["payload"]["summary"]["delay"]["event_lead_lag"] = json!("0")
    });
    changed(&directory, "pages/000/prediction.json", |v| {
        v["payload"]["prediction"]["input_page_hash"] = json!("c".repeat(64))
    });
    changed(&directory, "pages/000/prediction.json", |v| {
        v["payload"]["prediction"]["samples"][0]["triggers"][0]["components"][0]["score"] =
            json!("0")
    });
    changed(&directory, "pages/000/prediction.json", |v| {
        v["payload"]["next_input_page"] = json!(1)
    });
    changed(&directory, "pages/000/exclusions.json", |v| {
        v["payload"]["filter"]["baseline"] = json!("B0")
    });
    changed(&directory, "pages/000/exclusions.json", |v| {
        v["payload"]["samples"] = json!([])
    });
    let path = directory.0.join("pages/000/exclusions.json");
    let bytes = std::fs::read(&path).unwrap();
    std::fs::remove_file(&path).unwrap();
    assert!(dx::cli::comparison_report::verify(&directory.0).is_err());
    std::fs::write(path, bytes).unwrap();
    std::fs::create_dir(directory.0.join("pages/999")).unwrap();
    assert!(dx::cli::comparison_report::verify(&directory.0).is_err());
    std::fs::remove_dir(directory.0.join("pages/999")).unwrap();
    assert_eq!(original, check(&directory.0));
    assert_eq!(store.m1_job(reg.job_id()).await.unwrap().state, "succeeded");
}
#[sqlx::test(migrations = "./migrations")]
async fn comparison_report_input_empty_and_fixed_partial_prefix_keep_unpublished_distinct(
    pool: PgPool,
) {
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
    let directory = export(&store, &full).await;
    let result = check(&directory.0);
    assert_eq!(result["models"], 7);
    assert_eq!(result["samples"], 0);
    assert_eq!(result["pages"], 0);
    assert_eq!(result["partial"], false);
    for n in [0, 1, 7] {
        let mut request = full.context.request().unwrap();
        request.through_units = Some(n);
        let partial = store.comparison_view(&request).await.unwrap();
        let partial_dir = export(&store, &partial).await;
        let actual = check(&partial_dir.0);
        assert_eq!(actual["partial"], true);
        assert_eq!(actual["models"], n);
        assert_eq!(actual["samples"], 0);
        std::fs::copy(
            directory.0.join("summary.json"),
            partial_dir.0.join("summary.json"),
        )
        .unwrap();
        assert!(dx::cli::comparison_report::verify(&partial_dir.0).is_err());
    }
}

#[sqlx::test(migrations = "./migrations")]
async fn comparison_report_input_cancelled_prefix_remains_complete_for_visible_pages(pool: PgPool) {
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
    let result = check(&directory.0);
    assert_eq!(result["partial"], true);
    assert_eq!(result["models"], 7);
    assert_eq!(result["pages"], 1);
    assert_eq!(result["samples"], fixed.published_prediction_samples);
    assert!(!directory.0.join("summary.json").exists());
    assert_eq!(
        before,
        super::comparison_worker::facts(&pool, reg.job_id()).await
    );
    assert_eq!(store.m1_job(reg.job_id()).await.unwrap().state, "cancelled");
}
#[sqlx::test(migrations = "./migrations")]
async fn comparison_report_input_cross_128_keeps_tail_and_rejects_same_context_page_mix(
    pool: PgPool,
) {
    let p = pool.clone();
    let (store, id) = tokio::spawn(async move {
        let (store, original) =
            super::comparison_prediction_persistence::full_page_source(&p).await;
        let mut request = super::comparison_samples::request(&original);
        request.retry.lease_seconds = 300;
        let id = store.create_comparison_job(&request).await.unwrap().id;
        let (_sender, stop) = watch::channel(false);
        run_m1_worker(&store, &FrozenEvidenceOnly, stop, true, Some(id))
            .await
            .unwrap();
        assert_eq!(store.m1_job(id).await.unwrap().state, "succeeded");
        (store, id)
    })
    .await
    .unwrap();
    let fixed = view(&store, id).await;
    assert_eq!(fixed.plan.input_pages().len(), 2);
    let before = super::comparison_worker::facts(&pool, id).await;
    let directory = export(&store, &fixed).await;
    let result = check(&directory.0);
    assert_eq!(result["samples"], 132);
    assert_eq!(result["pages"], 2);
    assert_eq!(result, check(&directory.0));
    let first = directory.0.join("pages/000/prediction.json");
    let tail = directory.0.join("pages/001/prediction.json");
    let original = std::fs::read(&tail).unwrap();
    std::fs::copy(first, &tail).unwrap();
    assert!(dx::cli::comparison_report::verify(&directory.0).is_err());
    std::fs::write(&tail, &original).unwrap();
    std::fs::remove_file(&tail).unwrap();
    assert!(dx::cli::comparison_report::verify(&directory.0).is_err());
    std::fs::write(tail, original).unwrap();
    changed(&directory, "pages/001/exclusions.json", |v| {
        v["payload"]["scanned_samples"] = json!(128)
    });
    let first_prediction = fixed
        .units
        .iter()
        .find(|u| {
            matches!(
                u.unit.work,
                ComparisonWorkKind::Prediction { input_page: 0, .. }
            )
        })
        .unwrap();
    let mut request = fixed.context.request().unwrap();
    request.through_units = Some(first_prediction.unit.ordinal + 1);
    let partial = store.comparison_view(&request).await.unwrap();
    let partial_dir = export(&store, &partial).await;
    let prefix = check(&partial_dir.0);
    assert_eq!(prefix["samples"], 128);
    assert_eq!(prefix["pages"], 1);
    assert_eq!(prefix["partial"], true);
    std::fs::copy(
        directory.0.join("pages/000/exclusions.json"),
        partial_dir.0.join("pages/000/exclusions.json"),
    )
    .unwrap();
    assert!(
        dx::cli::comparison_report::verify(&partial_dir.0).is_err(),
        "same job but different fixed prefix"
    );
    assert_eq!(before, super::comparison_worker::facts(&pool, id).await);
}
