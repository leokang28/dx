//! Actual frozen pages and model publications; synthetic data, SQLx-owned PostgreSQL.
use super::comparison_model_persistence::{empty_source, ready};
use super::comparison_model_restoration::{Counting, facts, publish};
use super::*;
use dx::{
    application::{
        comparison_detection::ComparisonBoundTriggerSample,
        comparison_linear_preparation::ComparisonCandidateResult,
        comparison_model::ComparisonModelInput,
        comparison_model_restoration::{RestoredComparisonModels, restore_comparison_models},
        comparison_prediction_preparation::prepare_comparison_prediction,
        comparison_runs::{ComparisonRegistration, ComparisonRepository},
        comparison_samples::ComparisonSampleFeatures,
        comparison_statistics_persistence::ComparisonStatisticsRepository,
        comparison_statistics_preparation::prepare_comparison_statistics,
        comparison_training::prepare_comparison_training,
        comparison_tuning_preparation::ComparisonTuningResult,
        comparison_work_plan::ComparisonWorkKind,
        error::AppError,
        research_runs::ResearchRepository,
    },
    domain::{
        comparison_cohorts::ComparisonCohortInput,
        comparison_models::comparison_model_schema,
        comparison_trigger::{ComparisonTriggerModel, ComparisonTriggerPolicy, evaluate_trigger},
        policy::content_hash,
        research_capabilities::ResearchBaseline,
        research_request::ResearchTrack,
    },
};
use serde_json::Value;
use std::sync::atomic::{AtomicUsize, Ordering};
fn value(v: &impl serde::Serialize) -> Value {
    serde_json::to_value(v).unwrap()
}
fn units(reg: &ComparisonRegistration) -> Vec<usize> {
    reg.header()
        .plan()
        .units()
        .iter()
        .filter(|u| matches!(u.work, ComparisonWorkKind::Prediction { .. }))
        .map(|u| u.ordinal)
        .collect()
}
async fn reference(
    store: &PgStore,
    reg: &ComparisonRegistration,
    models: &RestoredComparisonModels,
    index: usize,
) -> Vec<ComparisonBoundTriggerSample> {
    let ComparisonWorkKind::Prediction { input_page, .. } = reg.header().plan().units()[index].work
    else {
        panic!("prediction unit")
    };
    let page = store.comparison_input_page(reg, input_page).await.unwrap();
    let schema =
        comparison_model_schema(&reg.header().original().capabilities, &reg.request().rules)
            .unwrap();
    let policy = ComparisonTriggerPolicy::new(
        &reg.header().original().configuration.target,
        &reg.request().score_threshold,
        reg.request().outcome_event.as_ref(),
        &reg.request().rules,
    )
    .unwrap();
    let sources = serde_json::from_value(value(reg.header())["sources"].clone()).unwrap();
    let rows: Vec<ComparisonSampleFeatures> =
        serde_json::from_value(value(page.frozen())["features"].clone()).unwrap();
    rows.iter()
        .map(|f| {
            let triggers = ResearchBaseline::ALL
                .into_iter()
                .map(|b| {
                    let model = match models.models()[&b].model() {
                        ComparisonModelInput::B0 { prepared } => {
                            ComparisonTriggerModel::B0(prepared.model())
                        }
                        ComparisonModelInput::Linear { candidates, tuning } => {
                            let ComparisonCandidateResult::Calculated { candidates, .. } =
                                candidates.result()
                            else {
                                panic!("fixture calculated")
                            };
                            let ComparisonTuningResult::Calculated { selection } = tuning.result()
                            else {
                                panic!("fixture tuning")
                            };
                            ComparisonTriggerModel::Linear {
                                model: candidates,
                                selection,
                            }
                        }
                    };
                    evaluate_trigger(
                        &policy,
                        model,
                        &schema,
                        ComparisonCohortInput {
                            context: &f.original.context,
                            cells: &f.cells,
                            isolation: &f.original.isolation,
                            label: f.original.outcome.label.as_ref(),
                        },
                        &sources,
                        &reg.request().rules,
                    )
                    .unwrap()
                })
                .collect();
            ComparisonBoundTriggerSample {
                ordinal: f.original.ordinal,
                original_sample_hash: f.original.original_sample_hash.clone(),
                feature_row_hash: f.content_hash.clone(),
                snapshot_id: f.original.snapshot_id.clone(),
                episode_id: f.original.episode_id.clone(),
                triggers,
            }
        })
        .collect()
}

#[sqlx::test(migrations = "./migrations")]
async fn comparison_prediction_actual_seven_models_original_rows_both_tracks_and_readonly_repeat(
    pool: PgPool,
) {
    let (store, common, train) = ready(&pool).await;
    publish(&store, &common, &train, true).await;
    let mut request = store
        .research_registration(common.request().original.job_id)
        .await
        .unwrap()
        .request;
    request.intent_key = "synthetic-prediction-detector".into();
    request.track = ResearchTrack::Detector;
    let id = store.create_research_job(&request).await.unwrap().id;
    let view = super::comparison_samples::finish(&store, id).await;
    let mut request = super::comparison_samples::request(&view);
    request.intent_key = "synthetic-prediction-detector-comparison".into();
    request.retry.lease_seconds = 300;
    let id = store.create_comparison_job(&request).await.unwrap().id;
    let detector = store.comparison_registration(id).await.unwrap();
    let train = prepare_comparison_training(&store, &detector, &|| Ok(()))
        .await
        .unwrap();
    for u in detector
        .header()
        .plan()
        .units()
        .iter()
        .filter(|u| matches!(u.work, ComparisonWorkKind::Statistics { .. }))
    {
        let batch = prepare_comparison_statistics(&store, &detector, &train, u.ordinal, &|| Ok(()))
            .await
            .unwrap();
        let lease = store
            .claim_comparison_statistics(id)
            .await
            .unwrap()
            .unwrap();
        store
            .commit_comparison_statistics(&lease, &detector, &train, &batch)
            .await
            .unwrap();
        store.end_m1(&lease, None).await.unwrap();
    }
    publish(&store, &detector, &train, true).await;
    let old = super::research_registration::old_products(&pool).await;
    let one = sqlx::postgres::PgPoolOptions::new()
        .max_connections(1)
        .connect_with(
            (*pool.connect_options())
                .clone()
                .options([("default_transaction_read_only", "on")]),
        )
        .await
        .unwrap();
    let reader = Counting::new(PgStore::new(one.clone()));
    for reg in [&common, &detector] {
        let models = restore_comparison_models(&reader, reg, 0, &|| Ok(()))
            .await
            .unwrap();
        let before = facts(&pool, reg.job_id()).await;
        let start = reader.page_count();
        let mut count = 0;
        for unit in units(reg) {
            let actual =
                prepare_comparison_prediction(&reader, reg, &models, unit, 4096, &|| Ok(()))
                    .await
                    .unwrap();
            actual.validate_context(reg, &models).unwrap();
            assert_eq!(
                actual.samples(),
                reference(&store, reg, &models, unit).await
            );
            let mut body = value(&actual);
            body["content_hash"] = Value::String(String::new());
            assert_eq!(actual.content_hash(), content_hash(&body).unwrap());
            assert_eq!(actual.model_publications().len(), 7);
            for (&b, m) in models.models() {
                assert_eq!(&actual.model_publications()[&b], m.publication());
            }
            for row in actual.samples() {
                assert_eq!(row.triggers.len(), 7);
                assert_eq!(
                    row.triggers
                        .iter()
                        .map(|r| r.components().len())
                        .sum::<usize>(),
                    8
                );
                assert_eq!(row.ordinal, count);
                count += 1;
            }
            let again = prepare_comparison_prediction(&reader, reg, &models, unit, 0, &|| Ok(()))
                .await
                .unwrap();
            assert_eq!(value(&actual), value(&again));
        }
        assert_eq!(count, reg.header().plan().registered_samples());
        assert_eq!(reader.page_count() - start, 2 * units(reg).len());
        assert_eq!(facts(&pool, reg.job_id()).await, before);
    }
    one.close().await;
    assert_eq!(super::research_registration::old_products(&pool).await, old);
}
#[sqlx::test(migrations = "./migrations")]
async fn comparison_prediction_rejects_units_foreign_context_cancel_and_shared_budget(
    pool: PgPool,
) {
    let (store, reg, train) = ready(&pool).await;
    publish(&store, &reg, &train, true).await;
    let models = restore_comparison_models(&store, &reg, 0, &|| Ok(()))
        .await
        .unwrap();
    let unit = units(&reg)[0];
    let reader = Counting::new(store.clone());
    let before = facts(&pool, reg.job_id()).await;
    for unit in [0, 1, reg.header().plan().units().len() - 1, usize::MAX] {
        assert_eq!(
            prepare_comparison_prediction(&reader, &reg, &models, unit, 0, &|| Ok(()))
                .await
                .unwrap_err()
                .code(),
            "context_conflict"
        );
    }
    for reserve in [usize::MAX, reg.request().rules.maximum_frozen_bytes - 1] {
        assert_eq!(
            prepare_comparison_prediction(&reader, &reg, &models, unit, reserve, &|| Ok(()))
                .await
                .unwrap_err()
                .code(),
            "capacity_exceeded"
        );
    }
    assert_eq!(
        prepare_comparison_prediction(&reader, &reg, &models, unit, 0, &|| Err(
            AppError::WorkTimeout
        ))
        .await
        .unwrap_err()
        .code(),
        "work_timeout"
    );
    assert_eq!(reader.page_count(), 0);
    let calls = AtomicUsize::new(0);
    assert_eq!(
        prepare_comparison_prediction(&reader, &reg, &models, unit, 0, &|| {
            if calls.fetch_add(1, Ordering::SeqCst) > 4 {
                Err(AppError::WorkTimeout)
            } else {
                Ok(())
            }
        })
        .await
        .unwrap_err()
        .code(),
        "work_timeout"
    );
    assert_eq!(reader.page_count(), 1);
    let mut request = reg.request().clone();
    request.intent_key = "synthetic-foreign-prediction".into();
    let id = store.create_comparison_job(&request).await.unwrap().id;
    let foreign = store.comparison_registration(id).await.unwrap();
    assert_eq!(
        prepare_comparison_prediction(&reader, &foreign, &models, unit, 0, &|| Ok(()))
            .await
            .unwrap_err()
            .code(),
        "context_conflict"
    );
    assert_eq!(reader.page_count(), 1);
    assert_eq!(facts(&pool, reg.job_id()).await, before);
    let good = prepare_comparison_prediction(&store, &reg, &models, unit, 0, &|| Ok(()))
        .await
        .unwrap();
    assert!(good.validate_context(&foreign, &models).is_err());
    store.cancel_m1(reg.job_id()).await.unwrap();
    let before = facts(&pool, reg.job_id()).await;
    assert_eq!(
        value(&good),
        value(
            &prepare_comparison_prediction(&store, &reg, &models, unit, 0, &|| Ok(()))
                .await
                .unwrap()
        )
    );
    assert_eq!(facts(&pool, reg.job_id()).await, before);
}
#[sqlx::test(migrations = "./migrations")]
async fn comparison_prediction_rejects_original_page_corruption_after_model_restore(pool: PgPool) {
    let (store, reg, train) = ready(&pool).await;
    publish(&store, &reg, &train, true).await;
    let models = restore_comparison_models(&store, &reg, 0, &|| Ok(()))
        .await
        .unwrap();
    sqlx::query("ALTER TABLE comparison_input DISABLE TRIGGER USER")
        .execute(&pool)
        .await
        .unwrap();
    sqlx::query("UPDATE comparison_input SET content=jsonb_set(content,'{features,0,original,member_count}','999') WHERE job_id=$1 AND ordinal=0").bind(reg.job_id()).execute(&pool).await.unwrap();
    let before = facts(&pool, reg.job_id()).await;
    assert_eq!(
        prepare_comparison_prediction(&store, &reg, &models, units(&reg)[0], 0, &|| Ok(()))
            .await
            .unwrap_err()
            .code(),
        "context_conflict"
    );
    assert_eq!(facts(&pool, reg.job_id()).await, before);
}
#[sqlx::test(migrations = "./migrations")]
async fn comparison_prediction_rejects_original_publication_corruption(pool: PgPool) {
    let (store, reg, train) = ready(&pool).await;
    publish(&store, &reg, &train, true).await;
    let models = restore_comparison_models(&store, &reg, 0, &|| Ok(()))
        .await
        .unwrap();
    sqlx::query("ALTER TABLE research_sample DISABLE TRIGGER USER")
        .execute(&pool)
        .await
        .unwrap();
    sqlx::query("UPDATE research_sample SET partition_eligible=false,content=jsonb_set(content,'{isolation,partition_eligible}','false') WHERE job_id=$1 AND partition_eligible").bind(reg.request().original.job_id).execute(&pool).await.unwrap();
    assert!(
        prepare_comparison_prediction(&store, &reg, &models, units(&reg)[0], 0, &|| Ok(()))
            .await
            .is_err()
    );
}
#[sqlx::test(migrations = "./migrations")]
async fn comparison_prediction_zero_input_has_no_fabricated_page_or_receipt(pool: PgPool) {
    let (store, view) = empty_source(&pool).await;
    let mut request = super::comparison_samples::request(&view);
    request.intent_key = "synthetic-zero-prediction".into();
    request.retry.lease_seconds = 300;
    let id = store.create_comparison_job(&request).await.unwrap().id;
    let reg = store.comparison_registration(id).await.unwrap();
    let train = prepare_comparison_training(&store, &reg, &|| Ok(()))
        .await
        .unwrap();
    publish(&store, &reg, &train, true).await;
    let models = restore_comparison_models(&store, &reg, 0, &|| Ok(()))
        .await
        .unwrap();
    assert!(units(&reg).is_empty());
    let before = facts(&pool, id).await;
    let reader = Counting::new(store);
    for unit in [0, 7, 8] {
        assert_eq!(
            prepare_comparison_prediction(&reader, &reg, &models, unit, 0, &|| Ok(()))
                .await
                .unwrap_err()
                .code(),
            "context_conflict"
        );
    }
    assert_eq!(reader.page_count(), 0);
    assert_eq!(facts(&pool, id).await, before);
}
