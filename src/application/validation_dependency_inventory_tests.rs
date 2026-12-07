//! Synthetic inventory arithmetic only. Actual authority is exercised in existing PG consumers.
use super::*;
use crate::application::{
    error::AppError,
    validation_manifest::{
        ValidationScenario,
        tests::{fixture, original},
    },
};
use std::sync::atomic::{AtomicUsize, Ordering};

fn cancelled() -> AppError {
    crate::domain::error::DomainError::new("cancelled", "synthetic", "cancelled").into()
}

fn declarations() -> (Vec<ValidationDependencyScenario>, usize) {
    layout(&fixture().normalized().unwrap(), &|| Ok(())).unwrap()
}

#[test]
fn complete_layout_keeps_main_window_reuse_unselected_and_protocol_order() {
    let (s, n) = declarations();
    assert_eq!(n, 3);
    assert_eq!(
        s.iter().map(|s| s.scenario_id.as_str()).collect::<Vec<_>>(),
        ["main-1", "cutoff", "window", "alternative", "main-2"]
    );
    use ValidationDependencyScenarioBinding::*;
    assert_eq!(
        s.iter().map(|s| s.binding.clone()).collect::<Vec<_>>(),
        [
            Actual { source_index: 0 },
            ReusedMain { source_index: 0 },
            Actual { source_index: 1 },
            NoAlternativeSelected,
            Actual { source_index: 2 }
        ]
    );
    assert_eq!(
        s.iter().map(|s| s.fold_id.as_str()).collect::<Vec<_>>(),
        ["fold-1", "fold-1", "fold-1", "fold-1", "fold-2"]
    );

    // Retrospective shapes require a real additional publication, not a new name for the gap.
    let mut m = fixture();
    m.scenarios[0].evaluation = ValidationScenarioKind::Main {
        source: Box::new(original(1)),
    };
    let partitions = match &m.scenarios[2].evaluation {
        ValidationScenarioKind::TrainingWindow { partitions, .. } => partitions.clone(),
        _ => panic!(),
    };
    m.scenarios[2].evaluation = ValidationScenarioKind::TrainingWindow {
        main_scenario_id: "main-1".into(),
        partitions,
        source: Box::new(original(2)),
    };
    m.scenarios[3].evaluation = ValidationScenarioKind::ModelVersion {
        main_scenario_id: "main-1".into(),
        alternative: ValidationModelAlternative::Selected {
            source: Box::new(original(3)),
        },
    };
    m.scenarios[4].evaluation = ValidationScenarioKind::Main {
        source: Box::new(original(4)),
    };
    let (s, n) = layout(&m.normalized().unwrap(), &|| Ok(())).unwrap();
    assert_eq!(n, 4);
    assert_eq!(s[3].binding, Actual { source_index: 2 });
    assert_eq!(s[4].binding, Actual { source_index: 3 });
}

#[test]
fn missing_zero_and_unselected_have_distinct_completion_semantics() {
    let (s, _) = declarations();
    for missing in 0..3 {
        let mut counts = vec![Some(0); 3];
        counts[missing] = None;
        assert_eq!(
            count_inventory(&s, &counts, true, &|| Ok(()))
                .unwrap_err()
                .code(),
            "context_conflict"
        );
        assert_eq!(
            count_inventory(&s, &counts, false, &|| Ok(())).unwrap(),
            (0, 0)
        );
    }
    assert_eq!(
        count_inventory(&s, &[Some(0); 3], true, &|| Ok(())).unwrap(),
        (0, 0)
    );
    assert_eq!(
        count_inventory(&s, &[Some(5), Some(7), Some(11)], true, &|| Ok(())).unwrap(),
        (23, 28)
    );
}

#[test]
fn intake_order_does_not_change_slots_or_totals_and_duplicate_or_alias_intake_is_rejected() {
    let (s, _) = declarations();
    for order in [[0, 1, 2], [2, 0, 1], [1, 2, 0]] {
        let mut counts = vec![None; 3];
        let actual = [("main-1", 2), ("window", 3), ("main-2", 5)];
        for i in order {
            let (id, n) = actual[i];
            assert_eq!(intake_slot(&s, &counts, id, n, &|| Ok(())).unwrap(), i);
            counts[i] = Some(n);
            let before = counts.clone();
            assert!(intake_slot(&s, &counts, id, n, &|| Ok(())).is_err());
            assert_eq!(counts, before);
        }
        assert_eq!(
            count_inventory(&s, &counts, true, &|| Ok(())).unwrap(),
            (10, 12)
        );
    }
    for id in ["cutoff", "alternative", "extra"] {
        assert_eq!(
            intake_slot(&s, &[None; 3], id, 0, &|| Ok(()))
                .unwrap_err()
                .code(),
            "context_conflict"
        );
    }
}

#[test]
fn per_source_and_both_protocol_sample_budgets_include_reused_scenarios() {
    let (s, _) = declarations();
    let n = ValidationRules::baseline().maximum_samples;
    assert_eq!(
        count_inventory(&s, &[Some(n); 3], true, &|| Ok(())).unwrap(),
        (3 * n, 4 * n)
    );
    assert_eq!(
        intake_slot(&s, &[None; 3], "main-1", n + 1, &|| Ok(()))
            .unwrap_err()
            .code(),
        "capacity_exceeded"
    );
    let mut m = fixture();
    m.scenarios.insert(
        2,
        ValidationScenario {
            scenario_id: "cutoff-2".into(),
            fold_id: "fold-1".into(),
            evaluation: ValidationScenarioKind::Threshold {
                main_scenario_id: "main-1".into(),
                score_threshold: crate::domain::comparison_rules::ComparisonThreshold {
                    comparison: crate::domain::research_request::ResearchComparison::Ge,
                    threshold: "0.7".into(),
                },
            },
        },
    );
    let (more, _) = layout(&m.normalized().unwrap(), &|| Ok(())).unwrap();
    // Actual sources fit; adding a single logical row beyond the shared scenario limit fails.
    assert_eq!(
        count_inventory(&more, &[Some(n), Some(n), Some(0)], true, &|| Ok(())).unwrap(),
        (2 * n, 4 * n)
    );
    assert_eq!(
        count_inventory(&more, &[Some(n), Some(n), Some(1)], true, &|| Ok(()))
            .unwrap_err()
            .code(),
        "capacity_exceeded"
    );
    let actual: Vec<_> = (0..5)
        .map(|i| ValidationDependencyScenario {
            scenario_id: format!("synthetic-{i}"),
            fold_id: format!("fold-{i}"),
            binding: ValidationDependencyScenarioBinding::Actual { source_index: i },
        })
        .collect();
    assert_eq!(
        count_inventory(
            &actual,
            &[Some(n), Some(n), Some(n), Some(n), Some(0)],
            true,
            &|| Ok(())
        )
        .unwrap(),
        (4 * n, 4 * n)
    );
    assert_eq!(
        count_inventory(
            &actual,
            &[Some(n), Some(n), Some(n), Some(n), Some(1)],
            true,
            &|| Ok(())
        )
        .unwrap_err()
        .code(),
        "capacity_exceeded"
    );
    assert_eq!(
        intake_slot(&s, &[None; 3], "main-1", usize::MAX, &|| Ok(()))
            .unwrap_err()
            .code(),
        "capacity_exceeded"
    );
}

#[test]
fn cancellation_at_each_intake_boundary_preserves_the_complete_accepted_counts() {
    let (s, _) = declarations();
    let counts = [Some(2), None, Some(5)];
    let calls = AtomicUsize::new(0);
    assert_eq!(
        intake_slot(&s, &counts, "window", 3, &|| {
            calls.fetch_add(1, Ordering::SeqCst);
            Ok(())
        })
        .unwrap(),
        1
    );
    for stop in 0..calls.load(Ordering::SeqCst) {
        let at = AtomicUsize::new(0);
        assert_eq!(
            intake_slot(&s, &counts, "window", 3, &|| {
                if at.fetch_add(1, Ordering::SeqCst) == stop {
                    Err(cancelled())
                } else {
                    Ok(())
                }
            })
            .unwrap_err()
            .code(),
            "cancelled"
        );
        assert_eq!(counts, [Some(2), None, Some(5)]);
    }
    assert_eq!(
        intake_slot(&s, &counts, "window", 3, &|| Ok(())).unwrap(),
        1
    );
}

#[test]
fn collector_normalizes_declarations_and_enforces_joint_bytes_before_allocation() {
    let m = fixture();
    let bytes = size(&m, ValidationRules::baseline().maximum_request_bytes).unwrap();
    let limit = ValidationRules::baseline().maximum_frozen_bytes;
    let edge = limit - 3 * bytes - SCRATCH;
    let collector = ValidationDependencyCollector::new(&m, edge, &|| Ok(())).unwrap();
    assert_eq!(collector.manifest, m.normalized().unwrap());
    assert_eq!(collector.accepted_sources(), 0);
    assert_eq!(collector.scenarios.len(), 5);
    assert_eq!(collector.sources.len(), 3);
    assert_eq!(
        ValidationDependencyCollector::new(&m, edge + 1, &|| Ok(()))
            .err()
            .unwrap()
            .code(),
        "capacity_exceeded"
    );
    assert_eq!(
        collector
            .finish(usize::MAX, &|| Ok(()))
            .err()
            .unwrap()
            .code(),
        "capacity_exceeded"
    );
    assert_eq!(
        collector.finish(0, &|| Ok(())).err().unwrap().code(),
        "context_conflict"
    );
    assert_eq!(
        collector
            .finish(0, &|| Err(cancelled()))
            .err()
            .unwrap()
            .code(),
        "cancelled"
    );
    assert_eq!(collector.accepted_sources(), 0);
    let calls = AtomicUsize::new(0);
    ValidationDependencyCollector::new(&m, 0, &|| {
        calls.fetch_add(1, Ordering::SeqCst);
        Ok(())
    })
    .unwrap();
    for stop in 0..calls.load(Ordering::SeqCst) {
        let at = AtomicUsize::new(0);
        assert_eq!(
            ValidationDependencyCollector::new(&m, 0, &|| {
                if at.fetch_add(1, Ordering::SeqCst) == stop {
                    Err(cancelled())
                } else {
                    Ok(())
                }
            })
            .err()
            .unwrap()
            .code(),
            "cancelled"
        );
    }
}
