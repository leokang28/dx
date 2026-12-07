//! Complete synthetic M0-M4 publications; no authoritative rows fabricated by callers.
use super::*;
use dx::{
    application::{
        comparison_b0_preparation::{PreparedComparisonB0, prepare_comparison_b0},
        comparison_runs::{ComparisonRegistration, ComparisonRepository},
        comparison_work_plan::{ComparisonStatisticsDependency, ComparisonWorkKind},
        error::AppError,
        research_runs::ResearchRepository,
    },
    domain::{
        comparison_b0::{
            ComparisonB0Builder, ComparisonB0ControlStatus, ComparisonB0Input,
            ComparisonB0TrainingState,
        },
        comparison_cohorts::ComparisonCohortInput,
        research_capabilities::ResearchBaseline,
        research_partitions::ResearchStage,
        research_request::ResearchTrack,
    },
};
use std::sync::atomic::{AtomicUsize, Ordering};

async fn ready(pool: &PgPool) -> (PgStore, ComparisonRegistration) {
    let (store, req) = super::comparison_registration::ready(pool).await;
    let job = store.create_comparison_job(&req).await.unwrap();
    let reg = store.comparison_registration(job.id).await.unwrap();
    (store, reg)
}
fn bytes(value: &impl serde::Serialize) -> Vec<u8> {
    serde_json::to_vec(value).unwrap()
}
async fn facts(pool: &PgPool) -> Vec<String> {
    sqlx::query_scalar("SELECT v FROM (SELECT 'job|'||to_jsonb(j)::text AS v FROM m1_job j WHERE kind='research_comparison' UNION ALL SELECT 'input|'||to_jsonb(i)::text FROM comparison_input i UNION ALL SELECT 'intent|'||to_jsonb(i)::text FROM comparison_intent i UNION ALL SELECT 'train|'||to_jsonb(t)::text FROM comparison_training t UNION ALL SELECT 'stats|'||to_jsonb(b)::text FROM comparison_statistics_batch b UNION ALL SELECT 'receipt|'||to_jsonb(u)::text FROM m1_committed_unit u WHERE job_id IN (SELECT id FROM m1_job WHERE kind='research_comparison')) x ORDER BY v").fetch_all(pool).await.unwrap()
}

async fn check_complete(
    store: &PgStore,
    reg: &ComparisonRegistration,
    prepared: &PreparedComparisonB0,
) {
    prepared.validate_registration(reg).unwrap();
    assert!(matches!(
        prepared.unit().work,
        ComparisonWorkKind::Model {
            baseline: ResearchBaseline::B0,
            statistics: ComparisonStatisticsDependency::NotApplicable
        }
    ));
    let original = reg.header().original();
    let mut builder = ComparisonB0Builder::new(
        &original.capabilities,
        &original.configuration.target,
        original.configuration.track,
        original.counts.registered,
        &reg.request().rules,
    )
    .unwrap();
    let sources =
        serde_json::from_value(serde_json::to_value(reg.header()).unwrap()["sources"].clone())
            .unwrap();
    let checked = reg
        .header()
        .validate(
            reg.request(),
            original,
            reg.header().content_hash(),
            dx::BUILD_FINGERPRINT,
            &|| Ok(()),
        )
        .unwrap();
    let mut selected = std::collections::BTreeMap::new();
    let mut sum = rust_decimal::Decimal::ZERO;
    for plan in reg.header().plan().input_pages() {
        let page = store
            .comparison_input_page(reg, plan.ordinal)
            .await
            .unwrap();
        let frozen = checked
            .validate_page(page.frozen(), page.original(), &|| Ok(()))
            .unwrap();
        for (row, cohort) in frozen.features().iter().zip(frozen.cohorts()) {
            if row.original.isolation.stage == Some(ResearchStage::Train)
                && cohort.selection.models[&ResearchBaseline::B0].label_use_eligible
            {
                let label = row.original.outcome.label.as_ref().unwrap();
                selected.insert(row.original.sample_id.clone(), label.content_hash.clone());
                let dx::domain::research_labels::ResearchLabelValue::Continuous { value } =
                    label.value.as_ref().unwrap()
                else {
                    panic!("this actual fixture uses continuous original labels")
                };
                sum = sum.checked_add(value.parse().unwrap()).unwrap();
            }
        }
        let rows: Vec<_> = frozen
            .features()
            .iter()
            .map(|f| ComparisonB0Input {
                ordinal: f.original.ordinal,
                row: ComparisonCohortInput {
                    context: &f.original.context,
                    cells: &f.cells,
                    isolation: &f.original.isolation,
                    label: f.original.outcome.label.as_ref(),
                },
            })
            .collect();
        builder.accept(&rows, &sources).unwrap();
    }
    assert_eq!(bytes(prepared.model()), bytes(&builder.finish().unwrap()));
    assert_eq!(
        prepared.model().registered_samples(),
        original.counts.registered
    );
    assert_eq!(
        prepared
            .model()
            .training_pool()
            .iter()
            .map(|r| (r.sample_id.clone(), r.original_label_hash.clone()))
            .collect::<std::collections::BTreeMap<_, _>>(),
        selected
    );
    if !selected.is_empty() {
        let mean = sum
            .checked_div(rust_decimal::Decimal::from(selected.len()))
            .unwrap()
            .round_dp_with_strategy(12, rust_decimal::RoundingStrategy::MidpointNearestEven)
            .normalize()
            .to_string();
        assert_eq!(
            prepared.model().historical().value.as_deref(),
            Some(mean.as_str())
        );
    }
}

pub(super) async fn assert_empty(store: &PgStore, reg: &ComparisonRegistration) {
    let prepared = prepare_comparison_b0(store, reg, 0, &|| Ok(()))
        .await
        .unwrap();
    assert_eq!(prepared.unit().ordinal, 0);
    assert_eq!(prepared.model().registered_samples(), 0);
    assert_eq!(
        prepared.model().training_state(),
        ComparisonB0TrainingState::NoTrainingData
    );
    assert_eq!(
        prepared.model().historical().status,
        ComparisonB0ControlStatus::NoTrainingData
    );
    assert!(prepared.model().training_pool().is_empty());
    check_complete(store, reg, &prepared).await;
}

#[sqlx::test(migrations = "./migrations")]
async fn comparison_b0_preparation_reads_actual_complete_pages_without_statistics_or_write(
    pool: PgPool,
) {
    let (store, reg) = ready(&pool).await;
    let before = facts(&pool).await;
    let old = super::research_registration::old_products(&pool).await;
    let pool_one = sqlx::postgres::PgPoolOptions::new()
        .max_connections(1)
        .acquire_timeout(std::time::Duration::from_secs(3))
        .connect_with(
            (*pool.connect_options())
                .clone()
                .options([("default_transaction_read_only", "on")]),
        )
        .await
        .unwrap();
    let reader = PgStore::new(pool_one.clone());
    let prepared = prepare_comparison_b0(&reader, &reg, 0, &|| Ok(()))
        .await
        .unwrap();
    check_complete(&reader, &reg, &prepared).await;
    assert!(prepared.model().registered_samples() > 0);
    assert_eq!(prepared.model().training_samples(), 0);
    assert_eq!(facts(&pool).await, before);
    store.cancel_m1(reg.job_id()).await.unwrap();
    let cancelled = facts(&pool).await;
    assert_eq!(
        bytes(&prepared),
        bytes(
            &prepare_comparison_b0(&reader, &reg, 1024, &|| Ok(()))
                .await
                .unwrap()
        )
    );
    assert_eq!(facts(&pool).await, cancelled);
    assert_eq!(super::research_registration::old_products(&pool).await, old);
    pool_one.close().await;
    let mut other = reg.request().clone();
    other.intent_key = "synthetic-b0-other".into();
    let job = store.create_comparison_job(&other).await.unwrap();
    let other = store.comparison_registration(job.id).await.unwrap();
    assert_eq!(
        prepared.validate_registration(&other).unwrap_err().code(),
        "context_conflict"
    );
}

#[sqlx::test(migrations = "./migrations")]
async fn comparison_b0_preparation_actual_train_labels_keep_detector_and_common_denominators(
    pool: PgPool,
) {
    let (store, history, parent) = super::research_sources::setup(&pool).await;
    super::research_sources::drive_to(&store, parent, 2).await;
    let view = super::research_sources::view(&store, parent, 1, history.sources[1].as_of).await;
    let mut req = super::research_sources::request(&[view]);
    for partition in [
        &mut req.partitions.train,
        &mut req.partitions.tune,
        &mut req.partitions.calibration,
        &mut req.partitions.test,
    ] {
        partition.start += chrono::Duration::days(20);
        partition.end += chrono::Duration::days(20);
        partition.label_read_as_of += chrono::Duration::days(20);
    }
    for track in [ResearchTrack::Detector, ResearchTrack::Common] {
        req.track = track;
        req.intent_key = format!("synthetic-b0-train-{track:?}");
        let research = store.create_research_job(&req).await.unwrap();
        let view = super::comparison_samples::finish(&store, research.id).await;
        let mut request = super::comparison_samples::request(&view);
        request.intent_key = format!("synthetic-b0-compare-{track:?}");
        let job = store.create_comparison_job(&request).await.unwrap();
        let reg = store.comparison_registration(job.id).await.unwrap();
        let before = facts(&pool).await;
        let prepared = prepare_comparison_b0(&store, &reg, 0, &|| Ok(()))
            .await
            .unwrap();
        check_complete(&store, &reg, &prepared).await;
        assert!(reg.header().original().counts.stages[&ResearchStage::Train].registered > 0);
        if track == ResearchTrack::Detector {
            assert!(
                prepared.model().training_samples() > 0,
                "actual mature original labels required"
            );
            assert_eq!(
                prepared.model().historical().status,
                ComparisonB0ControlStatus::Available
            );
        } else {
            assert_eq!(
                prepared.model().training_samples(),
                0,
                "missing source feature intersection must stay excluded"
            );
        }
        assert_eq!(facts(&pool).await, before);
    }
}

#[sqlx::test(migrations = "./migrations")]
async fn comparison_b0_preparation_rejects_frozen_labels_selection_dependency_and_missing_page(
    pool: PgPool,
) {
    let (store, reg) = ready(&pool).await;
    let original: serde_json::Value =
        sqlx::query_scalar("SELECT content FROM comparison_input WHERE job_id=$1 AND ordinal=0")
            .bind(reg.job_id())
            .fetch_one(&pool)
            .await
            .unwrap();
    sqlx::query("ALTER TABLE comparison_input DISABLE TRIGGER USER")
        .execute(&pool)
        .await
        .unwrap();
    for path in [
        "{features,0,original,outcome,label,content_hash}",
        "{features,0,original,dependency,combined_group_id}",
        "{cohorts,0,selection,content_hash}",
    ] {
        sqlx::query("UPDATE comparison_input SET content=jsonb_set($2,$3::text[],to_jsonb(repeat('f',64))) WHERE job_id=$1 AND ordinal=0").bind(reg.job_id()).bind(&original).bind(path).execute(&pool).await.unwrap();
        let damaged = facts(&pool).await;
        assert_eq!(
            prepare_comparison_b0(&store, &reg, 0, &|| Ok(()))
                .await
                .unwrap_err()
                .code(),
            "context_conflict"
        );
        assert_eq!(facts(&pool).await, damaged);
    }
    sqlx::query("DELETE FROM comparison_input WHERE job_id=$1 AND ordinal=0")
        .bind(reg.job_id())
        .execute(&pool)
        .await
        .unwrap();
    assert_eq!(
        prepare_comparison_b0(&store, &reg, 0, &|| Ok(()))
            .await
            .unwrap_err()
            .code(),
        "not_found"
    );
}

#[sqlx::test(migrations = "./migrations")]
async fn comparison_b0_preparation_reservation_and_mid_scan_cancel_preserve_all_facts(
    pool: PgPool,
) {
    let (store, reg) = ready(&pool).await;
    let before = facts(&pool).await;
    for reserve in [reg.request().rules.maximum_frozen_bytes, usize::MAX] {
        assert_eq!(
            prepare_comparison_b0(&store, &reg, reserve, &|| Ok(()))
                .await
                .unwrap_err()
                .code(),
            "capacity_exceeded"
        );
    }
    let calls = AtomicUsize::new(0);
    assert_eq!(
        prepare_comparison_b0(&store, &reg, 0, &|| {
            if calls.fetch_add(1, Ordering::SeqCst) >= 3 {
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
    assert!(calls.load(Ordering::SeqCst) >= 4);
    assert_eq!(facts(&pool).await, before);
}
