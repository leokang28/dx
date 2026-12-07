//! Existing publications exercise physical authority; no standalone SQLx fixture is added.
use super::*;
use dx::{
    application::{
        comparison_link_sources::ComparisonLinkDay,
        comparison_member_sources::ComparisonMemberDay,
        comparison_model_restoration::{RestoredComparisonModels, restore_comparison_models},
        comparison_prediction_publication::ComparisonPredictionReadRepository,
        comparison_queries::{ComparisonQueryRepository, ComparisonViewRequest},
        comparison_runs::{ComparisonRegistration, ComparisonRepository},
        error::AppError,
        research_queries::ResearchView,
        validation_attribution_projection::ValidationAttributionProjector,
        validation_cohorts::{ValidationEvaluationPurpose, ValidationEvaluationScope},
        validation_evaluation_pages::ValidationEvaluationProgress,
        validation_evaluation_source::ValidationEvaluationSource,
    },
    domain::{
        research_partitions::ResearchStage,
        validation_attribution::{AttributionRatio, AttributionRatioAbsence},
        validation_rules::ValidationRules,
    },
};
use std::sync::atomic::{AtomicUsize, Ordering};

pub(super) async fn assert_candidate_pages(
    reader: &PgStore,
    reg: &ComparisonRegistration,
    source: &ValidationEvaluationSource<'_>,
    models: &RestoredComparisonModels,
    links: &ComparisonLinkDay,
    members: &ComparisonMemberDay,
) {
    let calls = AtomicUsize::new(0);
    let projector = ValidationAttributionProjector::new(source, links, members, 0, &|| {
        calls.fetch_add(1, Ordering::SeqCst);
        Ok(())
    })
    .unwrap();
    let count = calls.load(Ordering::SeqCst);
    calls.store(0, Ordering::SeqCst);
    assert!(
        ValidationAttributionProjector::new(source, links, members, 0, &|| {
            if calls.fetch_add(1, Ordering::SeqCst) == count - 1 {
                Err(AppError::WorkTimeout)
            } else {
                Ok(())
            }
        })
        .is_err()
    );
    let maximum = ValidationRules::baseline().maximum_frozen_bytes;
    assert!(
        ValidationAttributionProjector::new(source, links, members, maximum, &|| Ok(())).is_err()
    );
    let origin = reader
        .comparison_fixed_origin(&source.view().context)
        .await
        .unwrap();
    let other_source = ValidationEvaluationSource::bind(
        &super::validation_evaluation::manifest(source.view(), true),
        "main",
        &origin,
        models,
        &ValidationRules::baseline(),
        0,
        &|| Ok(()),
    )
    .unwrap();
    assert_ne!(other_source.content_hash(), source.content_hash());
    let other =
        ValidationAttributionProjector::new(&other_source, links, members, 0, &|| Ok(())).unwrap();
    let mut scan = ValidationEvaluationProgress::new(source).unwrap();
    let mut matched = 0;
    for ordinal in 0..source.view().plan.input_pages().len() {
        let prediction =
            super::comparison_pages::page(reader, reg, source.view(), models, ordinal).await;
        let publication = reader
            .comparison_prediction_publication(reg, models, &prediction.prediction, 0)
            .await
            .unwrap();
        let input = reader.comparison_input_page(reg, ordinal).await.unwrap();
        let page = scan
            .accept(
                &input,
                &prediction,
                &publication,
                projector.retained_bytes(),
                &|| Ok(()),
            )
            .unwrap();
        drop(input);
        drop(prediction);
        super::validation_agreement::assert_page(source, &other_source, &page);
        assert!(other.bind_page(&page, 0, &|| Ok(())).is_err());
        assert!(projector.bind_page(&page, maximum, &|| Ok(())).is_err());
        assert!(
            projector
                .bind_page(&page, 0, &|| Err(AppError::WorkTimeout))
                .is_err()
        );
        let bound = projector.bind_page(&page, 0, &|| Ok(())).unwrap();
        let page_bytes = serde_json::to_vec(&page).unwrap().len();
        let free = maximum - source.retained_bytes() - projector.retained_bytes() - page_bytes;
        assert!(projector.bind_page(&page, free, &|| Ok(())).is_ok());
        assert!(projector.bind_page(&page, free + 1, &|| Ok(())).is_err());
        assert!(bound.project(page.rows().len(), 0, &|| Ok(())).is_err());
        for (index, original) in page.rows().iter().enumerate() {
            if original.original().context != *links.context() {
                assert!(bound.project(index, 0, &|| Ok(())).is_err());
                continue;
            }
            let calls = AtomicUsize::new(0);
            let output = bound
                .project(index, 0, &|| {
                    calls.fetch_add(1, Ordering::SeqCst);
                    Ok(())
                })
                .unwrap();
            let count = calls.load(Ordering::SeqCst);
            calls.store(0, Ordering::SeqCst);
            assert_eq!(
                bound
                    .project(index, 0, &|| {
                        if calls.fetch_add(1, Ordering::SeqCst) == count - 1 {
                            Err(AppError::WorkTimeout)
                        } else {
                            Ok(())
                        }
                    })
                    .unwrap_err()
                    .code(),
                "work_timeout"
            );
            assert_eq!(
                bound
                    .project(index, maximum, &|| Ok(()))
                    .unwrap_err()
                    .code(),
                "capacity_exceeded"
            );
            assert!(std::ptr::eq(output.original(), original.original()));
            assert_eq!(
                output.scope(),
                ValidationEvaluationScope::from(original.selection().track)
            );
            let purpose = match original.original().isolation.stage {
                Some(ResearchStage::Train) => ValidationEvaluationPurpose::TrainDiagnostic,
                Some(ResearchStage::Tune) => ValidationEvaluationPurpose::TuneDiagnostic,
                Some(ResearchStage::Calibration) => ValidationEvaluationPurpose::CalibrationFit,
                Some(ResearchStage::Test) => ValidationEvaluationPurpose::TestEvaluation,
                None => ValidationEvaluationPurpose::OutsideRegisteredIntervals,
            };
            assert_eq!(output.purpose(), purpose);
            let id = &original.original().sample_id;
            // Independent old consumer path proves the new index/window reuse preserves values.
            assert_eq!(
                serde_json::to_value(output.links()).unwrap(),
                serde_json::to_value(links.features(id).unwrap()).unwrap()
            );
            assert_eq!(
                serde_json::to_value(output.members()).unwrap(),
                serde_json::to_value(members.features(id).unwrap()).unwrap()
            );
            if output.members().selected.is_none() {
                assert_eq!(
                    output.member_rates().confirmation_unknown_fraction,
                    AttributionRatio::Unavailable {
                        numerator: None,
                        denominator: None,
                        reason: AttributionRatioAbsence::NoSelectedMemberRun
                    }
                );
            } else if output.members().counts.original_pool == 2
                && output.members().counts.unknown == 1
            {
                assert_eq!(
                    output.member_rates().confirmation_unknown_fraction,
                    AttributionRatio::Observed {
                        numerator: 1,
                        denominator: 2,
                        value: "0.5".into()
                    }
                );
            }
            let repeated = bound.project(index, 0, &|| Ok(())).unwrap();
            if index == 0 {
                let workspace = projector.original_day().retained_bytes()
                    + 2 * reg.request().rules.maximum_sample_bytes;
                let output_workspace = 2 * (serde_json::to_vec(&output).unwrap().len() - 64) + 128;
                let exact = free - 16384 - workspace.max(output_workspace);
                assert!(bound.project(index, exact, &|| Ok(())).is_ok());
                assert_eq!(
                    bound
                        .project(index, exact + 1, &|| Ok(()))
                        .unwrap_err()
                        .code(),
                    "capacity_exceeded"
                );
            }
            assert_eq!(
                serde_json::to_vec(&output).unwrap(),
                serde_json::to_vec(&repeated).unwrap()
            );
            assert_eq!(output.content_hash(), repeated.content_hash());
            matched += 1;
        }
    }
    assert_eq!(matched, links.candidates().len());
    let finished = scan.finish(&|| Ok(())).unwrap();
    assert_eq!(finished.original_counts(), &source.view().original.counts);
}

pub(super) async fn assert_partial_member_publication(
    pool: &PgPool,
    store: &PgStore,
    original: &ResearchView,
    members: &ComparisonMemberDay,
) {
    let task_store = store.clone();
    let original = original.clone();
    let (reg, view, models) = tokio::spawn(async move {
        let mut request = super::comparison_samples::request(&original);
        request.intent_key = "synthetic-attribution-partial-members".into();
        request.retry.lease_seconds = 300;
        let id = task_store.create_comparison_job(&request).await.unwrap().id;
        let (_sender, stop) = watch::channel(false);
        run_m1_worker(&task_store, &FrozenEvidenceOnly, stop, true, Some(id))
            .await
            .unwrap();
        assert_eq!(task_store.m1_job(id).await.unwrap().state, "succeeded");
        let reg = task_store.comparison_registration(id).await.unwrap();
        let models = restore_comparison_models(&task_store, &reg, 0, &|| Ok(()))
            .await
            .unwrap();
        let at =
            chrono::DateTime::from_timestamp_micros(chrono::Utc::now().timestamp_micros()).unwrap();
        let view = task_store
            .comparison_view(&ComparisonViewRequest {
                job_id: id,
                read_as_of: at,
                through_units: None,
            })
            .await
            .unwrap();
        (reg, view, models)
    })
    .await
    .unwrap();
    super::validation_attribution::assert_original_days(pool, reg, &view, models).await;
    Box::pin(super::validation_attribution_input::assert_members(
        pool, store, &view, members,
    ))
    .await;
}
