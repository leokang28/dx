use super::*;

fn fixture() -> ComparisonWorkPlan {
    let mut plan = ComparisonWorkPlan {
        version: COMPARISON_WORK_VERSION.into(),
        request_hash: "a".repeat(64),
        build_fingerprint: "b".repeat(64),
        range_hash: "c".repeat(64),
        feature_ledger_hash: "d".repeat(64),
        cohort_ledger_hash: "e".repeat(64),
        model_schema_hash: "f".repeat(64),
        registered_samples: 257,
        input_pages: (0..3)
            .map(|ordinal| ComparisonInputPage {
                ordinal,
                first_sample: ordinal * 128,
                samples: if ordinal == 2 { 1 } else { 128 },
                content_hash: content_hash(&("synthetic-stored-plan", ordinal)).unwrap(),
            })
            .collect(),
        units: vec![],
        content_hash: "0".repeat(64),
    };
    let identity = content_hash(&plan).unwrap();
    plan.units = schedule(
        &identity,
        257,
        &plan.input_pages,
        &ComparisonRules::baseline(),
        1024 * 1024,
        &|| Ok(()),
    )
    .unwrap();
    plan.content_hash = content_hash(&plan).unwrap();
    plan
}
fn rehash(record: &mut ComparisonWorkPlanRecord) {
    record.content_hash = "0".repeat(64);
    let units = std::mem::take(&mut record.units);
    let identity = content_hash(record).unwrap();
    record.units = units;
    for unit in &mut record.units {
        unit.content_hash =
            content_hash(&(COMPARISON_WORK_VERSION, &identity, unit.ordinal, &unit.work)).unwrap();
    }
    record.content_hash = content_hash(record).unwrap();
}
#[test]
fn comparison_work_record_preserves_original_plan_format_and_exact_budget() {
    let plan = fixture();
    let bytes = serde_json::to_vec(&plan).unwrap();
    let record: ComparisonWorkPlanRecord = plan.into();
    assert_eq!(bytes, serde_json::to_vec(&record).unwrap());
    let decoded: ComparisonWorkPlanRecord = serde_json::from_slice(&bytes).unwrap();
    let budget = size(&(&decoded, &decoded), usize::MAX).unwrap();
    decoded
        .validate(&ComparisonRules::baseline(), budget, &|| Ok(()))
        .unwrap();
    assert_eq!(
        decoded
            .validate(&ComparisonRules::baseline(), budget - 1, &|| Ok(()))
            .unwrap_err()
            .code(),
        "capacity_exceeded"
    );
    let mut extra = serde_json::to_value(&record).unwrap();
    extra["skip_models"] = true.into();
    assert!(serde_json::from_value::<ComparisonWorkPlanRecord>(extra).is_err());
}
#[test]
fn comparison_work_record_rejects_locally_rehashed_schedule_and_b0_dependency_changes() {
    for change in 0..5 {
        let mut record: ComparisonWorkPlanRecord = fixture().into();
        match change {
            0 => {
                record.units.remove(3);
            }
            1 => record.units.swap(2, 3),
            2 => {
                record.units[2].work = ComparisonWorkKind::Model {
                    baseline: ResearchBaseline::B0,
                    statistics: ComparisonStatisticsDependency::CompleteBatches { batches: 2 },
                }
            }
            3 => record.input_pages[2].samples = 2,
            _ => {
                record.units[0].work = ComparisonWorkKind::Statistics {
                    batch: 0,
                    input_pages: vec![0, 1],
                    models: [
                        ResearchBaseline::B0,
                        ResearchBaseline::B2,
                        ResearchBaseline::B3,
                        ResearchBaseline::B4,
                        ResearchBaseline::B5,
                        ResearchBaseline::B6,
                    ],
                }
            }
        }
        rehash(&mut record);
        assert!(
            record
                .validate(&ComparisonRules::baseline(), 1024 * 1024, &|| Ok(()))
                .is_err()
        );
    }
}
#[test]
fn comparison_work_record_cancellation_keeps_stored_input_unchanged() {
    let record: ComparisonWorkPlanRecord = fixture().into();
    let before = serde_json::to_vec(&record).unwrap();
    let calls = std::cell::Cell::new(0);
    assert_eq!(
        record
            .validate(&ComparisonRules::baseline(), 1024 * 1024, &|| {
                calls.set(calls.get() + 1);
                if calls.get() == 4 {
                    Err(super::super::super::error::AppError::WorkTimeout)
                } else {
                    Ok(())
                }
            })
            .unwrap_err()
            .code(),
        "work_timeout"
    );
    assert_eq!(serde_json::to_vec(&record).unwrap(), before);
    record
        .validate(&ComparisonRules::baseline(), 1024 * 1024, &|| Ok(()))
        .unwrap();
}
