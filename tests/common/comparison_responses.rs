//! Public projections of actual synthetic publications; no decoded execution proofs.
use super::comparison_body_queries::{readonly, ready, view};
use super::*;
use dx::application::{
    comparison_body_queries::{
        ComparisonModelView, ComparisonSummaryView, read_comparison_model, read_comparison_summary,
    },
    comparison_page_queries::ComparisonPageReader,
    comparison_pages::{
        ComparisonExclusionAxis, ComparisonExclusionFilter, ComparisonPredictionPage,
    },
    comparison_queries::{ComparisonQueryRepository, ComparisonView},
    comparison_responses::*,
    comparison_runs::ComparisonRepository,
    error::AppError,
};
use dx::domain::{
    comparison_rules::ComparisonRules, policy::content_hash,
    research_capabilities::ResearchBaseline,
};
use serde_json::{Value, json};
use std::sync::atomic::{AtomicUsize, Ordering};

fn value(v: &impl serde::Serialize) -> Value {
    serde_json::to_value(v).unwrap()
}
fn renamed(v: &mut Value) {
    let m = v.as_object_mut().unwrap();
    let hash = m.remove("content_hash").unwrap();
    assert!(m.insert("source_content_hash".into(), hash).is_none());
}
// Independent test oracle: preserve every field except the explicitly documented
// ownership coordinates and root names. New/drop fields must fail whole-body equality.
fn projected(v: &mut Value, secrets: &mut Vec<String>) {
    if let Value::Object(m) = v {
        if m.contains_key("owner_token") {
            assert_eq!(m.len(), 9);
            let hash = content_hash(&("comparison-publication-reference-v1", &m)).unwrap();
            secrets.push(
                m.remove("owner_token")
                    .unwrap()
                    .as_str()
                    .unwrap()
                    .to_owned(),
            );
            assert!(m.remove("generation").is_some());
            m.insert("publication_id".into(), json!(hash));
            return;
        }
        for child in m.values_mut() {
            projected(child, secrets);
        }
    } else if let Value::Array(rows) = v {
        for row in rows {
            projected(row, secrets);
        }
    }
}
fn envelope<T: serde::Serialize>(
    response: &ComparisonResponse<T>,
    mut expected: Value,
    kind: &str,
) -> Value {
    let mut secrets = Vec::new();
    projected(&mut expected, &mut secrets);
    let actual = value(response);
    assert_eq!(actual["version"], COMPARISON_RESPONSE_VERSION);
    assert_eq!(actual["kind"], kind);
    assert_eq!(actual["payload"], expected);
    let root = content_hash(&(COMPARISON_RESPONSE_VERSION, kind, &expected)).unwrap();
    assert_eq!(actual["response_hash"], root);
    assert_eq!(response.response_hash(), root);
    assert_eq!(
        serde_json::to_vec(response).unwrap().len(),
        response.encoded_bytes()
    );
    let bytes = serde_json::to_string(response).unwrap();
    assert!(!bytes.contains("\"owner_token\"") && !bytes.contains("\"generation\""));
    for secret in secrets {
        assert!(!bytes.contains(&secret));
    }
    assert!(response.required_bytes() <= ComparisonRules::baseline().maximum_frozen_bytes);
    actual
}
pub(super) fn assert_model(source: &ComparisonModelView) -> Value {
    let before = serde_json::to_vec(source).unwrap();
    let mut expected = value(source);
    renamed(&mut expected["model"]);
    if expected["model"]["model"]["kind"] == "linear" {
        renamed(&mut expected["model"]["model"]["candidates"]);
    }
    let actual = envelope(
        &model_response(source, 0, &|| Ok(())).unwrap(),
        expected,
        "model",
    );
    assert_eq!(before, serde_json::to_vec(source).unwrap());
    assert_eq!(
        actual,
        value(&model_response(source, 0, &|| Ok(())).unwrap())
    );
    actual
}
pub(super) fn assert_summary(source: &ComparisonSummaryView) -> Value {
    let before = serde_json::to_vec(source).unwrap();
    let mut expected = value(source);
    renamed(&mut expected["summary"]);
    let actual = envelope(
        &summary_response(source, 0, &|| Ok(())).unwrap(),
        expected,
        "summary",
    );
    assert_eq!(before, serde_json::to_vec(source).unwrap());
    actual
}
pub(super) fn assert_prediction(
    view: &ComparisonView,
    source: &ComparisonPredictionPage,
    reserved: usize,
) -> Value {
    let before = serde_json::to_vec(source).unwrap();
    let mut expected = value(source);
    expected["index"] = value(
        view.units
            .iter()
            .find(|u| u.content_hash == source.prediction.content_hash())
            .unwrap(),
    );
    renamed(&mut expected["prediction"]);
    let actual = envelope(
        &prediction_response(view, source, reserved, &|| Ok(())).unwrap(),
        expected,
        "prediction",
    );
    assert_eq!(before, serde_json::to_vec(source).unwrap());
    actual
}

#[sqlx::test(migrations = "./migrations")]
async fn comparison_response_complete_seven_models_summary_and_original_sources(pool: PgPool) {
    let (_, reg, full) = ready(&pool).await;
    let before = super::comparison_worker::facts(&pool, reg.job_id()).await;
    let old = super::research_registration::old_products(&pool).await;
    sqlx::query("DROP TABLE stock_daily,news_article")
        .execute(&pool)
        .await
        .unwrap();
    let single = readonly(&pool).await;
    let store = PgStore::new(single.clone());
    envelope(
        &directory_response(&full, 0, &|| Ok(())).unwrap(),
        json!({"view": full}),
        "view",
    );
    for baseline in ResearchBaseline::ALL {
        let source = read_comparison_model(&store, &full.context, baseline, &|| Ok(()))
            .await
            .unwrap();
        let response = assert_model(&source);
        assert_eq!(response["payload"]["context"], value(&full.context));
        assert_eq!(
            response["payload"]["model"]["source_content_hash"],
            source.index.content_hash
        );
        assert_ne!(response["response_hash"], source.index.content_hash);
    }
    let source = read_comparison_summary(&store, &full.context, &|| Ok(()))
        .await
        .unwrap();
    let response = assert_summary(&source);
    assert_eq!(
        response["payload"]["summary"]["detection"]["research_eligible"],
        false
    );
    assert_eq!(
        source.summary.detection().declared_sample_count(),
        full.original.counts.registered
    );
    assert_eq!(
        super::comparison_worker::facts(&pool, reg.job_id()).await,
        before
    );
    assert_eq!(super::research_registration::old_products(&pool).await, old);
    single.close().await;
}

#[sqlx::test(migrations = "./migrations")]
async fn comparison_response_prediction_all_exclusion_axes_and_baselines(pool: PgPool) {
    let (_, reg, full) = ready(&pool).await;
    let before = super::comparison_worker::facts(&pool, reg.job_id()).await;
    let single = readonly(&pool).await;
    let store = PgStore::new(single.clone());
    let reader = ComparisonPageReader::open(&store, &full.context, &|| Ok(()))
        .await
        .unwrap();
    let held = reader.retained_bytes().unwrap();
    let page = reader.prediction_page(0, 0, &|| Ok(())).await.unwrap();
    assert_prediction(reader.view(), &page, held);
    drop(page);
    for axis in [
        None,
        Some(ComparisonExclusionAxis::PredictionInput),
        Some(ComparisonExclusionAxis::LabelUse),
        Some(ComparisonExclusionAxis::PredictionOutput),
        Some(ComparisonExclusionAxis::OutcomeEvaluation),
    ] {
        for baseline in [None, Some(ResearchBaseline::B0), Some(ResearchBaseline::B6)] {
            let source = reader
                .exclusions(0, ComparisonExclusionFilter { baseline, axis }, 0, &|| {
                    Ok(())
                })
                .await
                .unwrap();
            let mut expected = value(&source);
            expected["index"] = value(
                full.units
                    .iter()
                    .find(|u| u.content_hash == source.source_content_hash)
                    .unwrap(),
            );
            envelope(
                &exclusion_response(reader.view(), &source, held, &|| Ok(())).unwrap(),
                expected,
                "exclusions",
            );
            assert_eq!(source.scanned_samples, full.original.counts.registered);
        }
    }
    assert_eq!(
        super::comparison_worker::facts(&pool, reg.job_id()).await,
        before
    );
    drop(reader);
    single.close().await;
}

#[sqlx::test(migrations = "./migrations")]
async fn comparison_response_shared_budget_and_cancellation_leave_sources_intact(pool: PgPool) {
    let (store, _, full) = ready(&pool).await;
    let model = read_comparison_model(&store, &full.context, ResearchBaseline::B1, &|| Ok(()))
        .await
        .unwrap();
    let summary = read_comparison_summary(&store, &full.context, &|| Ok(()))
        .await
        .unwrap();
    let before = serde_json::to_vec(&(&full, &model, &summary)).unwrap();
    let maximum = ComparisonRules::baseline().maximum_frozen_bytes;
    macro_rules! boundary {
        ($make:ident, $source:expr) => {{
            let used = $make($source, 0, &|| Ok(())).unwrap().required_bytes();
            assert_eq!(
                $make($source, maximum - used, &|| Ok(()))
                    .unwrap()
                    .required_bytes(),
                maximum
            );
            assert_eq!(
                $make($source, maximum - used + 1, &|| Ok(()))
                    .unwrap_err()
                    .code(),
                "capacity_exceeded"
            );
            assert_eq!(
                $make($source, usize::MAX, &|| Ok(())).unwrap_err().code(),
                "capacity_exceeded"
            );
            let calls = AtomicUsize::new(0);
            $make($source, 0, &|| {
                calls.fetch_add(1, Ordering::SeqCst);
                Ok(())
            })
            .unwrap();
            for at in [0, 1, calls.load(Ordering::SeqCst) - 1] {
                let seen = AtomicUsize::new(0);
                let check = || {
                    if seen.fetch_add(1, Ordering::SeqCst) == at {
                        Err(AppError::WorkTimeout)
                    } else {
                        Ok(())
                    }
                };
                assert_eq!(
                    $make($source, 0, &check).unwrap_err().code(),
                    AppError::WorkTimeout.code()
                );
            }
        }};
    }
    boundary!(directory_response, &full);
    boundary!(model_response, &model);
    boundary!(summary_response, &summary);
    let reader = ComparisonPageReader::open(&store, &full.context, &|| Ok(()))
        .await
        .unwrap();
    let page = reader.prediction_page(0, 0, &|| Ok(())).await.unwrap();
    assert_eq!(
        prediction_response(&full, &page, usize::MAX, &|| Ok(()))
            .unwrap_err()
            .code(),
        "capacity_exceeded"
    );
    assert_eq!(
        prediction_response(&full, &page, 0, &|| Err(AppError::WorkTimeout))
            .unwrap_err()
            .code(),
        AppError::WorkTimeout.code()
    );
    assert_eq!(
        before,
        serde_json::to_vec(&(&full, &model, &summary)).unwrap()
    );
}

#[sqlx::test(migrations = "./migrations")]
async fn comparison_response_context_or_index_conflicts_never_get_an_envelope(pool: PgPool) {
    let (store, _, full) = ready(&pool).await;
    let mut model = read_comparison_model(&store, &full.context, ResearchBaseline::B1, &|| Ok(()))
        .await
        .unwrap();
    model.index.content_hash = "f".repeat(64);
    assert_eq!(
        model_response(&model, 0, &|| Ok(())).unwrap_err().code(),
        "context_conflict"
    );
    let mut summary = read_comparison_summary(&store, &full.context, &|| Ok(()))
        .await
        .unwrap();
    summary.index.available_at = summary.context.read_as_of + chrono::Duration::microseconds(1);
    assert_eq!(
        summary_response(&summary, 0, &|| Ok(()))
            .unwrap_err()
            .code(),
        "context_conflict"
    );
    let reader = ComparisonPageReader::open(&store, &full.context, &|| Ok(()))
        .await
        .unwrap();
    let mut page = reader.prediction_page(0, 0, &|| Ok(())).await.unwrap();
    page.context.header_hash = "f".repeat(64);
    assert_eq!(
        prediction_response(&full, &page, 0, &|| Ok(()))
            .unwrap_err()
            .code(),
        "context_conflict"
    );
    let mut exclusion = reader
        .exclusions(0, ComparisonExclusionFilter::default(), 0, &|| Ok(()))
        .await
        .unwrap();
    exclusion.scanned_samples += 1;
    assert_eq!(
        exclusion_response(&full, &exclusion, 0, &|| Ok(()))
            .unwrap_err()
            .code(),
        "context_conflict"
    );
}

#[sqlx::test(migrations = "./migrations")]
async fn comparison_response_empty_is_full_zero_and_unselected_not_missing(pool: PgPool) {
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
    assert_eq!(full.original.counts.registered, 0);
    assert!(!full.partial);
    envelope(
        &directory_response(&full, 0, &|| Ok(())).unwrap(),
        json!({"view": full}),
        "view",
    );
    for baseline in ResearchBaseline::ALL {
        assert_model(
            &read_comparison_model(&store, &full.context, baseline, &|| Ok(()))
                .await
                .unwrap(),
        );
    }
    let summary = read_comparison_summary(&store, &full.context, &|| Ok(()))
        .await
        .unwrap();
    assert_summary(&summary);
    assert_eq!(summary.summary.detection().declared_sample_count(), 0);
    assert_eq!(summary.summary.detection().detectors().len(), 8);
}

#[sqlx::test(migrations = "./migrations")]
async fn comparison_response_cancelled_prefix_keeps_original_fixed_publication(pool: PgPool) {
    let p = pool.clone();
    let (store, reg, models, prepared) =
        tokio::spawn(async move { super::comparison_prediction_publication::published(&p).await })
            .await
            .unwrap();
    drop((models, prepared));
    let full = view(&store, reg.job_id()).await;
    assert!(full.partial);
    let model = read_comparison_model(&store, &full.context, ResearchBaseline::B0, &|| Ok(()))
        .await
        .unwrap();
    let original = assert_model(&model);
    store.cancel_m1(reg.job_id()).await.unwrap();
    let fixed = store.comparison_fixed_view(&full.context).await.unwrap();
    assert_eq!(fixed, full);
    let again = read_comparison_model(&store, &full.context, ResearchBaseline::B0, &|| Ok(()))
        .await
        .unwrap();
    assert_eq!(assert_model(&again), original);
    let reader = ComparisonPageReader::open(&store, &full.context, &|| Ok(()))
        .await
        .unwrap();
    let page = reader.prediction_page(0, 0, &|| Ok(())).await.unwrap();
    assert_prediction(&full, &page, reader.retained_bytes().unwrap());
    assert_eq!(
        read_comparison_summary(&store, &full.context, &|| Ok(()))
            .await
            .unwrap_err()
            .code(),
        "not_found"
    );
}
