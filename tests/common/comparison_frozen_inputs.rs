//! Real original publication bindings, with explicitly synthetic source fixtures.
use dx::{
    application::{
        comparison_cohorts::ComparisonCohortRow,
        comparison_feature_range::ComparisonFeatureRange,
        comparison_frozen_inputs::{
            ComparisonFrozenHeader, ComparisonFrozenPage, ComparisonFrozenProgress,
            PreparedComparison,
        },
        comparison_request::ComparisonRequest,
        comparison_samples::ComparisonSampleFeatures,
        comparison_work_plan::ComparisonWorkPlan,
        error::AppError,
        research_pages::ResearchSamplePage,
        research_queries::ResearchView,
    },
    domain::{
        comparison_cohorts::{ComparisonCohortInput, select_comparison_sample},
        comparison_features::ComparisonFeatureValue,
        policy::content_hash,
    },
};
use std::cell::Cell;

fn page(value: serde_json::Value, request: &ComparisonRequest) -> ComparisonFrozenPage {
    let raw: ComparisonFrozenPage = serde_json::from_value(value.clone()).unwrap();
    let mut value = value;
    value["content_hash"] = raw.fingerprint(&request.rules).unwrap().into();
    serde_json::from_value(value).unwrap()
}

pub(super) fn assert_freeze(
    request: &ComparisonRequest,
    view: &ResearchView,
    range: ComparisonFeatureRange,
    original: &[ResearchSamplePage],
) {
    let source_root = range.content_hash().to_string();
    let schema = range.schema().clone();
    let sources = range.features().sources.clone();
    let features = serde_json::to_value(&range.features().samples).unwrap();
    let cohorts = serde_json::to_value(&range.cohorts().samples).unwrap();
    let plan = ComparisonWorkPlan::new(request, &range, dx::BUILD_FINGERPRINT, &|| Ok(())).unwrap();
    let prepared =
        PreparedComparison::new(request, view.clone(), range, dx::BUILD_FINGERPRINT, &|| {
            Ok(())
        })
        .unwrap();
    let stored = serde_json::to_vec(prepared.header()).unwrap();
    let header: ComparisonFrozenHeader = serde_json::from_slice(&stored).unwrap();
    assert_eq!(stored, serde_json::to_vec(&header).unwrap());
    assert_eq!(
        serde_json::to_vec(&plan).unwrap(),
        serde_json::to_vec(header.plan()).unwrap()
    );
    assert_eq!(
        serde_json::to_value(header.plan()).unwrap()["range_hash"],
        source_root
    );
    let validate = || {
        header
            .validate(
                request,
                view,
                prepared.header().content_hash(),
                dx::BUILD_FINGERPRINT,
                &|| Ok(()),
            )
            .unwrap()
    };
    let checked = validate();
    assert_eq!(checked.schema(), &schema);
    let mut progress = ComparisonFrozenProgress::new(&checked).unwrap();
    if !original.is_empty() {
        assert!(
            ComparisonFrozenProgress::new(&checked)
                .unwrap()
                .finish()
                .is_err()
        );
    }
    let saved: Vec<ComparisonFrozenPage> = prepared
        .pages()
        .iter()
        .map(|p| serde_json::from_slice(&serde_json::to_vec(p).unwrap()).unwrap())
        .collect();
    assert_eq!(saved.len(), original.len());
    if saved.len() > 1 {
        assert!(
            progress
                .accept(&saved[1], &original[1], &|| Ok(()))
                .is_err()
        );
    }
    for (i, (p, orig)) in saved.iter().zip(original).enumerate() {
        let before = p.content_hash().to_string();
        let result = checked.validate_page(p, orig, &|| Ok(())).unwrap();
        let first = i * 128;
        let end = first + orig.batch.samples.len();
        assert_eq!(
            serde_json::to_value(result.features()).unwrap(),
            serde_json::Value::Array(features.as_array().unwrap()[first..end].to_vec())
        );
        assert_eq!(
            serde_json::to_value(result.cohorts()).unwrap(),
            serde_json::Value::Array(cohorts.as_array().unwrap()[first..end].to_vec())
        );
        assert_eq!(result.content_hash(), before);
        progress.accept(p, orig, &|| Ok(())).unwrap();
        if i == 0 {
            assert!(progress.accept(p, orig, &|| Ok(())).is_err());
        }
    }
    progress.finish().unwrap();
    assert!(
        header
            .validate(
                request,
                view,
                &"0".repeat(64),
                dx::BUILD_FINGERPRINT,
                &|| Ok(())
            )
            .is_err()
    );
    assert!(
        header
            .validate(
                request,
                view,
                header.content_hash(),
                &"0".repeat(64),
                &|| Ok(())
            )
            .is_err()
    );
    assert!(
        header
            .validate(
                request,
                view,
                header.content_hash(),
                dx::BUILD_FINGERPRINT,
                &|| Err(AppError::WorkTimeout)
            )
            .is_err()
    );
    let mut unknown = serde_json::to_value(&header).unwrap();
    unknown["trust_caller"] = true.into();
    assert!(serde_json::from_value::<ComparisonFrozenHeader>(unknown).is_err());
    let mut wrong = request.clone();
    wrong.score_threshold.threshold = "123.456789".into();
    assert!(
        header
            .validate(
                &wrong,
                view,
                header.content_hash(),
                dx::BUILD_FINGERPRINT,
                &|| Ok(())
            )
            .is_err()
    );
    // A locally rehashed header cannot replace the separately bound stored root.
    let mut altered = serde_json::to_value(&header).unwrap();
    altered["days"][0]["content_hash"] = "0".repeat(64).into();
    let raw: ComparisonFrozenHeader = serde_json::from_value(altered.clone()).unwrap();
    altered["content_hash"] = raw.fingerprint().unwrap().into();
    let raw: ComparisonFrozenHeader = serde_json::from_value(altered).unwrap();
    assert!(
        raw.validate(
            request,
            view,
            header.content_hash(),
            dx::BUILD_FINGERPRINT,
            &|| Ok(())
        )
        .is_err()
    );
    if let Some(first) = saved.first() {
        let mut body = serde_json::to_value(first).unwrap();
        let mut feature: ComparisonSampleFeatures =
            serde_json::from_value(body["features"][0].clone()).unwrap();
        let mut cohort: ComparisonCohortRow =
            serde_json::from_value(body["cohorts"][0].clone()).unwrap();
        feature.cells[0].value = ComparisonFeatureValue::Missing {
            reason: "synthetic_changed_numeric_input".into(),
        };
        feature.feature_hash = feature.feature_fingerprint().unwrap();
        feature.content_hash = feature.fingerprint().unwrap();
        cohort.feature_row_hash = feature.content_hash.clone();
        let binding = &feature.original;
        cohort.selection = select_comparison_sample(
            &schema,
            view.configuration.track,
            ComparisonCohortInput {
                context: &binding.context,
                cells: &feature.cells,
                isolation: &binding.isolation,
                label: binding.outcome.label.as_ref(),
            },
            &sources,
            &request.rules,
        )
        .unwrap();
        body["features"][0] = serde_json::to_value(feature).unwrap();
        body["cohorts"][0] = serde_json::to_value(cohort).unwrap();
        let corrupt = page(body, request);
        let error = checked
            .validate_page(&corrupt, &original[0], &|| Ok(()))
            .err()
            .unwrap();
        assert!(matches!(error, AppError::Domain(e) if e.field == "comparison_frozen_input_root"));
        let mut progress = ComparisonFrozenProgress::new(&checked).unwrap();
        assert!(progress.accept(&corrupt, &original[0], &|| Ok(())).is_err());
        let calls = Cell::new(0);
        assert_eq!(
            progress
                .accept(first, &original[0], &|| {
                    calls.set(calls.get() + 1);
                    if calls.get() == 2 {
                        Err(AppError::WorkTimeout)
                    } else {
                        Ok(())
                    }
                })
                .unwrap_err()
                .code(),
            "work_timeout"
        );
        for (p, orig) in saved.iter().zip(original) {
            progress.accept(p, orig, &|| Ok(())).unwrap();
        }
        progress.finish().unwrap();
        let mut missing = serde_json::to_value(first).unwrap();
        missing["features"].as_array_mut().unwrap().pop();
        assert!(
            checked
                .validate_page(&page(missing, request), &original[0], &|| Ok(()))
                .is_err()
        );
        let mut foreign = serde_json::to_value(first).unwrap();
        foreign["header_hash"] = "0".repeat(64).into();
        assert!(
            checked
                .validate_page(&page(foreign, request), &original[0], &|| Ok(()))
                .is_err()
        );
        let mut oversized = serde_json::to_value(first).unwrap();
        oversized["features"][0]["cells"][0]["value"] =
            serde_json::to_value(ComparisonFeatureValue::Missing {
                reason: "x".repeat(request.rules.maximum_sample_bytes),
            })
            .unwrap();
        assert!(
            checked
                .validate_page(&page(oversized, request), &original[0], &|| Ok(()))
                .is_err()
        );
    }
    assert_eq!(
        content_hash(prepared.header()).unwrap(),
        content_hash(&header).unwrap()
    );
}
