//! Plan inputs come from the actual complete reader and original immutable PostgreSQL pages.
use dx::{
    application::{
        comparison_feature_range::ComparisonFeatureRange,
        comparison_request::ComparisonRequest,
        comparison_work_plan::{
            ComparisonStatisticsDependency, ComparisonWorkKind, ComparisonWorkPlan,
        },
        error::AppError,
        research_pages::ResearchSamplePage,
    },
    domain::{policy::content_hash, research_capabilities::ResearchBaseline},
};
use std::{cell::Cell, collections::BTreeSet};

pub(super) fn assert_plan(
    request: &ComparisonRequest,
    range: &ComparisonFeatureRange,
    original: &[ResearchSamplePage],
) {
    let before = content_hash(range).unwrap();
    let plan = ComparisonWorkPlan::new(request, range, dx::BUILD_FINGERPRINT, &|| Ok(())).unwrap();
    let count: usize = original.iter().map(|p| p.batch.samples.len()).sum();
    assert_eq!(plan.registered_samples(), count);
    assert_eq!(plan.input_pages().len(), original.len());
    assert_eq!(
        plan.units().len(),
        count.div_ceil(256) + 7 + original.len() + 1
    );
    let mut identities = BTreeSet::new();
    for (index, published) in original.iter().enumerate() {
        let page = plan.input_page(range, index).unwrap();
        let reference = &plan.input_pages()[index];
        assert_eq!(reference.first_sample, published.batch.samples[0].ordinal);
        assert_eq!(reference.samples, published.batch.samples.len());
        assert_eq!(page.features.len(), reference.samples);
        assert_eq!(page.cohorts.len(), reference.samples);
        for ((feature, cohort), original) in page
            .features
            .iter()
            .zip(page.cohorts)
            .zip(&published.batch.samples)
        {
            assert!(identities.insert(feature.original.sample_id.clone()));
            assert_eq!(feature.original.original_sample_hash, original.content_hash);
            assert_eq!(feature.original.outcome, original.outcome);
            assert_eq!(feature.original.isolation, original.isolation);
            assert_eq!(cohort.original_dependency, original.dependency);
            assert_eq!(cohort.selection.models.len(), 7);
        }
        // Frozen plan borrows the original objects instead of creating trimmed copies.
        assert!(std::ptr::eq(
            &page.features[0],
            &range.features().samples[reference.first_sample]
        ));
    }
    assert_eq!(identities.len(), count);
    let mut model_order = vec![];
    let mut statistics_pages: Vec<usize> = vec![];
    let mut prediction_pages = vec![];
    for unit in plan.units() {
        assert_eq!(plan.next_unit(unit.ordinal).unwrap(), Some(unit));
        match &unit.work {
            ComparisonWorkKind::Statistics {
                input_pages,
                models,
                ..
            } => {
                assert!(!models.contains(&ResearchBaseline::B0));
                statistics_pages.extend(input_pages);
            }
            ComparisonWorkKind::Model {
                baseline,
                statistics,
            } => {
                model_order.push(*baseline);
                if *baseline == ResearchBaseline::B0 {
                    assert_eq!(statistics, &ComparisonStatisticsDependency::NotApplicable);
                }
            }
            ComparisonWorkKind::Prediction { input_page, models } => {
                prediction_pages.push(*input_page);
                assert_eq!(models, &ResearchBaseline::ALL);
            }
            ComparisonWorkKind::Summary => assert_eq!(unit.ordinal, plan.units().len() - 1),
        }
    }
    assert_eq!(model_order, ResearchBaseline::ALL);
    assert_eq!(prediction_pages, (0..original.len()).collect::<Vec<_>>());
    assert_eq!(statistics_pages, prediction_pages);
    assert!(plan.next_unit(plan.units().len()).unwrap().is_none());
    assert_eq!(
        plan.next_unit(usize::MAX).unwrap_err().code(),
        "context_conflict"
    );
    assert!(plan.input_page(range, original.len()).is_err());
    let repeated =
        ComparisonWorkPlan::new(request, range, dx::BUILD_FINGERPRINT, &|| Ok(())).unwrap();
    assert_eq!(
        serde_json::to_vec(&plan).unwrap(),
        serde_json::to_vec(&repeated).unwrap()
    );
    let mut operational = request.clone();
    operational.intent_key = "synthetic-another-operational-intent".into();
    let same =
        ComparisonWorkPlan::new(&operational, range, dx::BUILD_FINGERPRINT, &|| Ok(())).unwrap();
    assert_eq!(same.content_hash(), plan.content_hash());
    for change in 0..4 {
        let mut wrong = request.clone();
        let mut build = dx::BUILD_FINGERPRINT.to_string();
        match change {
            0 => wrong.score_threshold.threshold = "123.4567890123456789".into(),
            1 => wrong.original.result_hash = Some("0".repeat(64)),
            2 => wrong.original.read_as_of += chrono::Duration::seconds(1),
            _ => build = "0".repeat(64),
        }
        assert_eq!(
            ComparisonWorkPlan::new(&wrong, range, &build, &|| Ok(()))
                .unwrap_err()
                .code(),
            "context_conflict"
        );
    }
    for stop in [0, 1, original.len() + 4] {
        let calls = Cell::new(0);
        let error = ComparisonWorkPlan::new(request, range, dx::BUILD_FINGERPRINT, &|| {
            let n = calls.get();
            calls.set(n + 1);
            if n == stop {
                Err(AppError::WorkTimeout)
            } else {
                Ok(())
            }
        })
        .unwrap_err();
        assert_eq!(error.code(), "work_timeout");
        assert_eq!(calls.get(), stop + 1);
    }
    assert_eq!(content_hash(range).unwrap(), before);
}

pub(super) fn assert_foreign_range(
    request: &ComparisonRequest,
    range: &ComparisonFeatureRange,
    foreign: &ComparisonFeatureRange,
) {
    let plan = ComparisonWorkPlan::new(request, range, dx::BUILD_FINGERPRINT, &|| Ok(())).unwrap();
    assert_ne!(range.content_hash(), foreign.content_hash());
    assert!(plan.input_page(foreign, 0).is_err());
}
