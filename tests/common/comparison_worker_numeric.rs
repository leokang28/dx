//! Synthetic extreme raw prices through actual captures and M1-M4 publications.
//! No frozen body, hash, model status or eligibility flag is injected.
use super::*;
use chrono::Duration;
use dx::{
    application::{
        comparison_runs::ComparisonRepository, history_runs::HistoryRepository,
        research_persistence::ResearchPersistenceRepository, research_runs::ResearchRepository,
    },
    domain::research_request::{ResearchPartition, ResearchTrack},
};
use serde_json::Value;

#[sqlx::test(migrations = "./migrations")]
async fn comparison_worker_actual_b0_overflow_keeps_failure_and_other_control(pool: PgPool) {
    let (store, sources, mut base) = m1::fixture(&pool).await;
    // This synthetic source emits plain decimal prices. float8::text would
    // render the extreme value with an exponent, rejected by the unchanged
    // normalized exact-decimal boundary before any model sees it.
    sqlx::raw_sql("ALTER TABLE stock_daily ALTER COLUMN open TYPE numeric USING open::numeric, ALTER COLUMN high TYPE numeric USING high::numeric, ALTER COLUMN low TYPE numeric USING low::numeric, ALTER COLUMN close TYPE numeric USING close::numeric")
        .execute(&pool).await.unwrap();
    sqlx::query("UPDATE stock_daily SET open=0.01,high=0.01,low=0.01,close=0.01")
        .execute(&pool)
        .await
        .unwrap();
    let plan = store.manifest(base.input_manifest_id).await.unwrap().plan;
    let manifest = store
        .create_manifest("synthetic-worker-small-prices", &plan)
        .await
        .unwrap();
    for (i, scope) in plan.units.iter().enumerate() {
        persist_unit(
            &store,
            manifest.id,
            i,
            &sources.capture(scope).await.unwrap(),
        )
        .await
        .unwrap();
    }
    store.seal_manifest(manifest.id).await.unwrap();
    base.input_manifest_id = manifest.id;
    let root = source(&store, &sources, &base, "synthetic-worker-numeric-root").await;
    // Each future return fits Decimal, but two such responses overflow the
    // registered B0 sum. The independent random control still has its pool.
    sqlx::query("INSERT INTO stock_daily SELECT $1::date::timestamp,code,4e26,4e26,4e26,4e26,volume,openinterest,amount,adj_factor,turnover,totalcapital,floatcapital,pe_ttm,pe,pb FROM stock_daily WHERE time=$2")
        .bind(base.session_date + Duration::days(1))
        .bind(base.session_date.and_hms_opt(0,0,0).unwrap())
        .execute(&pool).await.unwrap();
    let next = next_day(&pool, &store, &sources, &base, 1, true).await;
    let calendar: Value = sqlx::query_scalar("SELECT i.payload->'calendar' FROM candidate_report_intent i JOIN theme_evidence_run e ON e.report_id=i.job_id WHERE e.id=$1")
        .bind(next.evidence_run_id).fetch_one(&pool).await.unwrap();
    let history = serde_json::from_value(serde_json::json!({
        "intent_key":"synthetic-worker-numeric-history", "calendar":calendar,
        "sources":[
            {"evidence_run_id":root.evidence_run_id,"as_of":root.context.as_of},
            {"evidence_run_id":next.evidence_run_id,"as_of":next.context.as_of}
        ]
    }))
    .unwrap();
    let parent = store.create_history_job(&history).await.unwrap();
    super::research_sources::drive_to(&store, parent.id, 2).await;
    let view = super::research_sources::view(&store, parent.id, 1, next.context.as_of).await;
    let mut request = super::research_sources::request(&[view]);
    request.track = ResearchTrack::Detector;
    let at = root.context.as_of;
    let partition = |start, end| ResearchPartition {
        start: at + Duration::days(start),
        end: at + Duration::days(end),
        label_read_as_of: at + Duration::days(end),
    };
    request.partitions.train = partition(-120, 10);
    request.partitions.tune = partition(10, 20);
    request.partitions.calibration = partition(20, 30);
    request.partitions.test = partition(30, 40);
    let research = store.create_research_job(&request).await.unwrap();
    let view = super::comparison_samples::finish(&store, research.id).await;
    let batch = store.research_batch(research.id, 0).await.unwrap();
    assert!(
        batch
            .samples
            .iter()
            .filter(|row| row.isolation.partition_eligible
                && row
                    .outcome
                    .label
                    .as_ref()
                    .is_some_and(|label| label.value.is_some()))
            .count()
            >= 2,
        "the original source must supply at least two eligible known Train responses"
    );
    let request = super::comparison_samples::request(&view);
    let job = store.create_comparison_job(&request).await.unwrap();
    let before = super::research_registration::old_products(&pool).await;
    let (_sender, stop) = watch::channel(false);
    run_m1_worker(&store, &FrozenEvidenceOnly, stop, true, Some(job.id))
        .await
        .unwrap();
    let done = store.m1_job(job.id).await.unwrap();
    assert_eq!(done.state, "succeeded");
    assert_eq!(done.checkpoint, done.total_units);
    let b0: Value = sqlx::query_scalar(
        "SELECT content FROM comparison_model WHERE job_id=$1 AND baseline='B0'",
    )
    .bind(job.id)
    .fetch_one(&pool)
    .await
    .unwrap();
    let model = &b0["model"]["prepared"]["model"];
    assert!(
        model["training_pool"].as_array().unwrap().len() >= 2,
        "{model}"
    );
    assert_eq!(model["historical"]["status"], "numerical_failure");
    assert_eq!(model["historical"]["error"]["code"], "numerical_failure");
    assert_eq!(model["training_state"], "available");
    let counts: (i64, i64) = sqlx::query_as("SELECT (SELECT count(*) FROM comparison_model WHERE job_id=$1),(SELECT count(*) FROM comparison_result WHERE job_id=$1)")
        .bind(job.id).fetch_one(&pool).await.unwrap();
    assert_eq!(counts, (7, 1));
    let predictions: Vec<Value> = sqlx::query_scalar(
        "SELECT content FROM comparison_prediction_batch WHERE job_id=$1 ORDER BY ordinal",
    )
    .bind(job.id)
    .fetch_all(&pool)
    .await
    .unwrap();
    let mut seen = 0;
    let mut available_random = 0;
    for page in &predictions {
        for sample in page["samples"].as_array().unwrap() {
            seen += 1;
            let triggers = sample["triggers"].as_array().unwrap();
            assert_eq!(triggers.len(), 7);
            let b0 = triggers.iter().find(|t| t["baseline"] == "B0").unwrap();
            let prediction = &b0["prediction"]["prediction"];
            assert_eq!(prediction["historical"]["status"], "numerical_failure");
            assert_eq!(b0["components"][0]["unknown_reason"], "numerical_failure");
            assert_eq!(b0["components"][0]["error"]["code"], "numerical_failure");
            if prediction["random"]["status"] == "available" {
                available_random += 1;
                assert!(prediction["random"]["value"].is_string());
                assert_ne!(b0["components"][1]["state"], "unknown");
            }
        }
    }
    assert_eq!(seen, view.counts.registered);
    assert!(available_random >= 2);
    let summary: Value =
        sqlx::query_scalar("SELECT content FROM comparison_result WHERE job_id=$1")
            .bind(job.id)
            .fetch_one(&pool)
            .await
            .unwrap();
    let detectors = summary["detection"]["detectors"].as_array().unwrap();
    assert_eq!(detectors.len(), 8);
    let history = detectors
        .iter()
        .find(|d| d["identity"]["component"]["control"] == "training_mean")
        .unwrap();
    assert_eq!(history["identity"]["predictor_available"], false);
    assert_eq!(history["total"]["all"]["registered"], seen);
    assert_eq!(
        history["total"]["all"]["prediction_unknown_reasons"]["numerical_failure"],
        seen
    );
    let random = detectors
        .iter()
        .find(|d| d["identity"]["component"]["control"] == "seeded_training_response")
        .unwrap();
    assert_eq!(random["identity"]["predictor_available"], true);
    assert_eq!(random["total"]["all"]["predicted"], available_random);
    let frozen = super::comparison_worker::facts(&pool, job.id).await;
    // Inspect the actual failure through the fixed body queries, preserving the
    // usable seeded control, every numerical failure and the original denominator.
    let reader = store.clone();
    let id = job.id;
    let (read_model, read_summary, read_pages) = tokio::spawn(async move {
        use dx::application::{
            comparison_body_queries::{read_comparison_model, read_comparison_summary},
            comparison_page_queries::ComparisonPageReader,
            comparison_queries::{ComparisonQueryRepository, ComparisonViewRequest},
        };
        let view = reader
            .comparison_view(&ComparisonViewRequest {
                job_id: id,
                read_as_of: chrono::DateTime::from_timestamp_micros(
                    chrono::Utc::now().timestamp_micros(),
                )
                .unwrap(),
                through_units: None,
            })
            .await
            .unwrap();
        let model = read_comparison_model(
            &reader,
            &view.context,
            dx::domain::research_capabilities::ResearchBaseline::B0,
            &|| Ok(()),
        )
        .await
        .unwrap();
        let summary = read_comparison_summary(&reader, &view.context, &|| Ok(()))
            .await
            .unwrap();
        super::comparison_responses::assert_model(&model);
        super::comparison_responses::assert_summary(&summary);
        let pages = ComparisonPageReader::open(&reader, &view.context, &|| Ok(()))
            .await
            .unwrap();
        let mut original = Vec::new();
        for index in 0..pages.view().plan.input_pages().len() {
            let page = pages.prediction_page(index, 0, &|| Ok(())).await.unwrap();
            super::comparison_responses::assert_prediction(
                pages.view(),
                &page,
                pages.retained_bytes().unwrap(),
            );
            original.push(serde_json::to_value(&page.prediction).unwrap());
        }
        (
            serde_json::to_value(model.model.model()).unwrap(),
            serde_json::to_value(summary.summary).unwrap(),
            original,
        )
    })
    .await
    .unwrap();
    assert_eq!(read_model, b0["model"]);
    assert_eq!(read_summary, summary);
    assert_eq!(read_pages, predictions);
    assert_eq!(super::comparison_worker::facts(&pool, job.id).await, frozen);
    let (_sender, stop) = watch::channel(false);
    run_m1_worker(&store, &FrozenEvidenceOnly, stop, true, Some(job.id))
        .await
        .unwrap();
    assert_eq!(super::comparison_worker::facts(&pool, job.id).await, frozen);
    assert_eq!(
        super::research_registration::old_products(&pool).await,
        before
    );
}
