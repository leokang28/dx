use super::*;
use crate::{
    application::{
        validation_calibration::ValidationCalibrationGroupCounts,
        validation_cohorts::ValidationSideCounts,
    },
    domain::{
        comparison_rules::ComparisonThreshold,
        outcome_access::OutcomeTarget,
        policy::content_hash,
        research_request::{ResearchComparison, ResearchMetric, ResearchResponse, ResearchTarget},
        validation_pav::{ValidationPavObservation, fit_validation_pav},
    },
};
use serde_json::json;
use std::sync::{
    OnceLock,
    atomic::{AtomicUsize, Ordering},
};

fn body() -> Value {
    static DOCUMENT: OnceLock<Value> = OnceLock::new();
    DOCUMENT.get_or_init(build_body).clone()
}
fn build_body() -> Value {
    // Explicit synthetic document, with real original Calibration arithmetic. It claims no
    // physical source/publication. The existing PG producer separately verifies the format.
    let p = ComparisonTriggerPolicy::new(
        &ResearchTarget {
            horizon: 3,
            metric: ResearchMetric::Outcome {
                target: OutcomeTarget::AnalysisPriceReturn,
            },
            response: ResearchResponse::Binary {
                comparison: ResearchComparison::Ge,
                threshold: "1".into(),
            },
        },
        &ComparisonThreshold {
            comparison: ResearchComparison::Ge,
            threshold: "3".into(),
        },
        None,
        &ComparisonRules::baseline(),
    )
    .unwrap();
    let ids: Vec<_> = (0..81).map(|i| format!("{i:064x}")).collect();
    let rows: Vec<_> = ids
        .iter()
        .enumerate()
        .map(|(ordinal, id)| ValidationPavObservation {
            ordinal,
            sample_id: id,
            score: "2",
            positive: ordinal % 2 == 1,
        })
        .collect();
    let fit = fit_validation_pav(&p, &rows, &ValidationRules::baseline(), 0, &|| {
        Ok::<(), super::super::error::AppError>(())
    })
    .unwrap();
    let counts = ValidationSideCounts {
        registered: 81,
        population: 81,
        population_known_labels: 81,
        known_labels: 81,
        prediction_inputs: 81,
        eligible_labels: 81,
        predictions: 81,
        eligible_responses: 81,
        eligible_events: 81,
        not_triggered: 81,
        eligible_nontriggered_responses: 81,
        ..Default::default()
    };
    let groups: std::collections::BTreeMap<_, _> = [13, 14, 13]
        .into_iter()
        .enumerate()
        .map(|(i, positive)| {
            (
                content_hash(&("synthetic-combined", i)).unwrap(),
                ValidationCalibrationGroupCounts {
                    samples: 27,
                    positive,
                },
            )
        })
        .collect();
    let n = counts.registered;
    let h = |tag: &str| content_hash(&("synthetic-calibration-document", tag)).unwrap();
    let zero = serde_json::to_value(ValidationSideCounts::default()).unwrap();
    let purposes = json!({"train_diagnostic":zero,"tune_diagnostic":zero,"calibration_fit":counts,"test_evaluation":zero,"outside_registered_intervals":zero});
    let empty_stage = json!({"registered":0,"population":0,"known_labels":0,"unknown_labels":0,"partition_eligible":0});
    let stage = json!({"registered":n,"population":counts.population,"known_labels":counts.known_labels,"unknown_labels":counts.unknown_labels,"partition_eligible":counts.eligible_labels});
    let scan = json!({"source_hash":h("source"),"pages":1,"original_counts":{"registered":n,"population":counts.population,"outside_population":n-counts.population,"outside_partitions":0,"stages":{"train":empty_stage,"tune":empty_stage,"calibration":stage,"test":empty_stage}},"model_rows":n*7,"components":n*8,"page_chain_hash":h("page-chain")});
    let input_hash = h("original-calibration-input");
    let mut cal = json!({"version":POPULATION,"scan":scan,"original_models_hash":h("models"),"track":"common","component":"b0_historical","purposes":purposes,"fitting":{"input_hash":input_hash,"combined_groups":groups,"numeric":fit},"content_hash":""});
    cal["content_hash"] = content_hash(&(
        POPULATION,
        &cal["scan"],
        &cal["original_models_hash"],
        &cal["track"],
        &cal["component"],
        &cal["purposes"],
        &cal["fitting"]["input_hash"],
        fit.content_hash(),
    ))
    .unwrap()
    .into();
    let thresholds = ValidationSupportThresholds {
        minimum_samples: 64,
        minimum_groups: 20,
        minimum_positive_samples: 16,
        minimum_negative_samples: 16,
    };
    let assessment = assess_calibration_support(
        &fit,
        groups.len(),
        &thresholds,
        &ValidationRules::baseline(),
    )
    .unwrap();
    let rule = ValidationCalibrationRule::capture(&fit, &assessment, 0, 0, &|| {
        Ok::<(), super::super::error::AppError>(())
    })
    .unwrap();
    let numeric_map = ValidationPavMap::new(&fit, &ValidationRules::baseline(), 0, &|| {
        Ok::<(), super::super::error::AppError>(())
    })
    .unwrap();
    let mapping = content_hash(&(
        MAPPING,
        &cal["scan"]["source_hash"],
        &cal["content_hash"],
        &cal["component"],
        numeric_map.content_hash(),
    ))
    .unwrap();
    let mut captured = json!({"version":CAPTURE,"scan":scan,"original_models_hash":cal["original_models_hash"],"track":cal["track"],"component":cal["component"],"rule":rule,"calibration_hash":cal["content_hash"],"calibration_input_hash":input_hash,"mapping_hash":mapping,"purposes":purposes,"score_groups":fit.groups().len(),"pav_blocks":fit.blocks().len(),"content_hash":""});
    captured["content_hash"] = content_hash(&(CAPTURE, &captured)).unwrap().into();
    let id = "00000000-0000-4000-8000-000000000001";
    let identity = json!({"protocol_id":id,"protocol_hash":h("protocol"),"parent_plan_hash":h("parent"),"source_index":0,"scenario_id":"synthetic_main","source_hash":h("source"),"dependency_hash":h("dependencies")});
    let at = "2026-12-06T00:00:00Z";
    let comparison = json!({"job_id":"00000000-0000-4000-8000-000000000002","read_as_of":at,"registered_at":at,"build_fingerprint":h("build"),"business_hash":h("business"),"header_hash":h("header"),"rule_hash":ComparisonRules::baseline().content_hash().unwrap(),"through_units":1,"view_hash":h("view")});
    let scan_hash = content_hash(&(
        crate::application::validation_input_preparation::SCAN_VERSION,
        &identity,
        &scan,
    ))
    .unwrap();
    let input = json!({"identity":identity,"comparison":comparison,"source_recorded_at":at,"pages":[{"page_ordinal":0,"unit_ordinal":0,"unit_hash":h("page-unit"),"content_hash":h("page"),"generation":1,"recorded_at":at}],"scan_hash":scan_hash,"scan_generation":1,"scan_recorded_at":at});
    let mut body = json!({"version":VERSION,"protocol_id":id,"source_index":0,"statistics_hash":h("statistics"),"plan_hash":h("plan"),"unit_ordinal":2,"unit_hash":h("calibration-unit"),"input":input,"calibration":cal,"captured":captured,"content_hash":""});
    body["content_hash"] = content_hash(&(
        VERSION,
        &body["protocol_id"],
        0usize,
        &body["statistics_hash"],
        &body["plan_hash"],
        2usize,
        &body["unit_hash"],
        &body["input"],
        &body["calibration"]["content_hash"],
        &body["captured"]["content_hash"],
    ))
    .unwrap()
    .into();
    body
}
fn read(v: &Value) -> Result<ValidationCalibrationDocument> {
    let text = serde_json::to_string(v).unwrap();
    ValidationCalibrationDocument::decode(
        text.clone(),
        v["content_hash"].as_str().unwrap(),
        text.len(),
        0,
        &|| Ok(()),
    )
}
#[test]
fn complete_fitted_document_preserves_every_value_and_all_support_shortfalls() {
    let v = body();
    let document = read(&v).unwrap();
    assert_eq!(document.content(), &v);
    assert_eq!(
        serde_json::to_value(document.numeric()).unwrap(),
        v["calibration"]["fitting"]["numeric"]
    );
    assert_eq!(
        document.numeric().status(),
        crate::domain::validation_pav::ValidationPavStatus::Fitted
    );
    assert_eq!(
        v["captured"]["rule"]["assessment"]["status"],
        "insufficient"
    );
    assert_eq!(
        v["captured"]["rule"]["assessment"]["shortfalls"],
        json!([{"dimension":"combined_groups","actual":3,"minimum":20}])
    );
    assert_eq!(read(&v).unwrap().content_hash(), document.content_hash());
}
#[test]
fn every_nested_root_and_original_version_is_checked_against_the_complete_body() {
    let original = body();
    for pointer in [
        "/content_hash",
        "/calibration/content_hash",
        "/calibration/fitting/numeric/content_hash",
        "/captured/content_hash",
        "/captured/mapping_hash",
        "/captured/rule/content_hash",
        "/input/scan_hash",
        "/calibration/fitting/input_hash",
    ] {
        let mut v = original.clone();
        *v.pointer_mut(pointer).unwrap() = "f".repeat(64).into();
        assert!(read(&v).is_err(), "{pointer}");
    }
    for pointer in [
        "/version",
        "/calibration/version",
        "/calibration/fitting/numeric/version",
        "/captured/version",
        "/captured/rule/version",
    ] {
        let mut v = original.clone();
        *v.pointer_mut(pointer).unwrap() = "unsupported".into();
        assert!(read(&v).is_err(), "{pointer}");
    }
}
#[test]
fn original_references_complete_denominators_and_support_cannot_be_reclassified() {
    for fault in 0..13 {
        let mut v = body();
        match fault {
            0 => v["source_index"] = 1.into(),
            1 => v["input"]["pages"] = json!([]),
            2 => v["input"]["pages"][0]["generation"] = 0.into(),
            3 => v["input"]["pages"][0]["recorded_at"] = "2026-12-07T00:00:00Z".into(),
            4 => v["input"]["pages"][0]["unit_ordinal"] = 2.into(),
            5 => v["calibration"]["purposes"]["calibration_fit"]["known_labels"] = 0.into(),
            6 => v["calibration"]["purposes"]
                .as_object_mut()
                .unwrap()
                .remove("test_evaluation")
                .map(|_| ())
                .unwrap(),
            7 => {
                v["calibration"]["scan"]["original_counts"]["stages"]["test"]["registered"] =
                    1.into()
            }
            8 => v["captured"]["rule"]["assessment"]["shortfalls"] = json!([]),
            9 => v["captured"]["rule"]["assessment"]["thresholds"]["minimum_groups"] = 1.into(),
            10 => v["captured"]["purposes"]["test_evaluation"]["registered"] = 1.into(),
            11 => {
                v["calibration"]["fitting"]["combined_groups"]
                    .as_object_mut()
                    .unwrap()
                    .values_mut()
                    .next()
                    .unwrap()["samples"] = 0.into()
            }
            _ => v["captured"]["rule"]["assessment"]["status"] = "supported".into(),
        }
        assert!(read(&v).is_err(), "fault {fault}");
    }
}
#[test]
fn unknown_fields_at_each_retained_boundary_are_rejected() {
    for pointer in [
        "",
        "/input",
        "/input/identity",
        "/input/pages/0",
        "/input/comparison",
        "/calibration",
        "/calibration/scan",
        "/calibration/purposes/calibration_fit",
        "/calibration/fitting",
        "/calibration/fitting/numeric",
        "/captured",
        "/captured/rule",
        "/captured/rule/assessment",
    ] {
        let mut v = body();
        v.pointer_mut(pointer)
            .unwrap()
            .as_object_mut()
            .unwrap()
            .insert("extra".into(), true.into());
        assert!(read(&v).is_err(), "{pointer}");
    }
}
#[test]
fn declared_group_names_remain_untrusted_until_actual_original_input_recovery() {
    let mut v = body();
    let groups = v["calibration"]["fitting"]["combined_groups"]
        .as_object_mut()
        .unwrap();
    let key = groups.keys().next().unwrap().clone();
    let value = groups.remove(&key).unwrap();
    groups.insert("f".repeat(64), value);
    // These legacy roots commit the input digest, not the inverse of its original group names.
    // Full physical recovery must replay the original observation binding, without refitting.
    let doc = read(&v).unwrap();
    assert_eq!(doc.content(), &v);
}
#[test]
fn shared_decode_budget_and_final_cancellation_do_not_return_partial_documents() {
    let v = body();
    let text = serde_json::to_string(&v).unwrap();
    let root = v["content_hash"].as_str().unwrap();
    assert_eq!(
        ValidationCalibrationDocument::decode(text.clone(), root, text.len(), usize::MAX, &|| Ok(
            ()
        ))
        .unwrap_err()
        .code(),
        "capacity_exceeded"
    );
    assert!(
        ValidationCalibrationDocument::decode(text.clone(), root, text.len() + 1, 0, &|| Ok(()))
            .is_err()
    );
    let calls = AtomicUsize::new(0);
    let count = || {
        calls.fetch_add(1, Ordering::SeqCst);
        Ok(())
    };
    ValidationCalibrationDocument::decode(text.clone(), root, text.len(), 0, &count).unwrap();
    let last = calls.load(Ordering::SeqCst);
    calls.store(0, Ordering::SeqCst);
    let cancel = || {
        if calls.fetch_add(1, Ordering::SeqCst) + 1 == last {
            Err(super::super::error::AppError::WorkTimeout)
        } else {
            Ok(())
        }
    };
    assert_eq!(
        ValidationCalibrationDocument::decode(text.clone(), root, text.len(), 0, &cancel)
            .unwrap_err()
            .code(),
        "work_timeout"
    );
    assert_eq!(read(&v).unwrap().content(), &v);
}
