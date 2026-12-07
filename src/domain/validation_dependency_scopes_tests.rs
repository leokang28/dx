//! Synthetic complete scopes, with independent row/group arithmetic and fixed representative checks.
use super::*;
use crate::domain::{
    policy::content_hash,
    research_isolation::ResearchIsolationReason,
    validation_dependency_graph::{
        connect_dependency_graph,
        tests::{facts, hash},
    },
    validation_dependency_projection::ValidationDependencyFacts,
};
use std::sync::atomic::{AtomicUsize, Ordering};

struct Fixture {
    hashes: [String; 3],
    facts: [ValidationDependencyFacts; 3],
}
impl Fixture {
    fn new() -> Self {
        let mut a = facts(1, &[(2, 11, &["A"])]);
        let mut sensitivity = facts(2, &[(1, 11, &["A"])]);
        let mut b = facts(3, &[(1, 11, &["A"]), (1, 25, &["D"])]);
        a.rows[0].isolation.interval.actual_label_end = None;
        a.rows[0].isolation.interval.temporal_eligible = false;
        a.rows[0].isolation.partition_eligible = false;
        a.rows[0].isolation.reasons = vec![ResearchIsolationReason::UnknownLabelEnd];
        a.rows[0].dependency_eligible = false;
        sensitivity.rows[0].observation_id = a.rows[0].observation_id.clone();
        b.rows[0].observation_id = a.rows[0].observation_id.clone();
        b.rows[0].isolation.interval.trigger_at += chrono::Duration::hours(1);
        b.rows[0].isolation.interval.actual_label_end =
            Some(b.rows[0].isolation.interval.trigger_at);
        b.rows[0].isolation.interval.label_read_as_of =
            Some(b.rows[0].isolation.interval.trigger_at);
        Self {
            hashes: [hash("early-main"), hash("sensitivity"), hash("later-main")],
            facts: [a, sensitivity, b],
        }
    }
    fn inputs(&self) -> Vec<DependencyGraphSource<'_>> {
        self.hashes
            .iter()
            .zip(&self.facts)
            .map(|(source_hash, facts)| DependencyGraphSource { source_hash, facts })
            .collect()
    }
}
fn graph(inputs: &[DependencyGraphSource<'_>]) -> ValidationDependencyGraph {
    connect_dependency_graph(inputs, 0, &|| Ok::<_, DomainError>(())).unwrap()
}
fn scopes(
    inputs: &[DependencyGraphSource<'_>],
    graph: &ValidationDependencyGraph,
) -> ValidationDependencyScopes {
    prepare_dependency_scopes(inputs, &[0, 2], graph, 0, &|| Ok::<_, DomainError>(())).unwrap()
}

#[test]
fn main_first_unknown_is_never_replaced_and_sensitivity_does_not_inflate_main() {
    let f = Fixture::new();
    let inputs = f.inputs();
    let graph = graph(&inputs);
    let s = scopes(&inputs, &graph);
    assert_eq!(s.all_registered.physical_rows, 5);
    assert_eq!(s.all_registered.representative_rows, 5);
    assert_eq!(s.all_registered.duplicate_rows, 0);
    assert_eq!(
        s.all_registered.largest_group_share,
        Some(ValidationDependencyShare {
            numerator: 4,
            denominator: 5
        })
    );
    assert_eq!(s.main_test.physical_rows, 4);
    assert_eq!(s.main_test.representative_rows, 3);
    assert_eq!(s.main_test.duplicate_rows, 1);
    assert_eq!(s.main_test.groups.len(), 2);
    assert_eq!(
        s.main_test.largest_group_share,
        Some(ValidationDependencyShare {
            numerator: 2,
            denominator: 3
        })
    );
    assert_eq!(
        s.source_test
            .iter()
            .map(|s| s.representative_rows)
            .collect::<Vec<_>>(),
        [2, 1, 2]
    );
    assert_eq!(
        s.main_representatives,
        [
            vec![
                Some(ValidationDependencyRowReference {
                    source_index: 0,
                    ordinal: 0
                }),
                Some(ValidationDependencyRowReference {
                    source_index: 0,
                    ordinal: 1
                })
            ],
            vec![None],
            vec![
                Some(ValidationDependencyRowReference {
                    source_index: 0,
                    ordinal: 0
                }),
                Some(ValidationDependencyRowReference {
                    source_index: 2,
                    ordinal: 1
                })
            ],
        ]
    );
    assert!(!f.facts[0].rows[0].isolation.partition_eligible);
    assert!(f.facts[2].rows[0].isolation.partition_eligible);
    assert_eq!(
        s.source_test_representatives,
        [
            vec![Some(0), Some(1)],
            vec![Some(0)],
            vec![Some(0), Some(1)]
        ]
    );
}

#[test]
fn label_and_eligibility_changes_leave_complete_scope_representatives_unchanged() {
    let mut f = Fixture::new();
    let expected = scopes(&f.inputs(), &graph(&f.inputs()));
    for source in &mut f.facts {
        for row in &mut source.rows {
            row.dependency_eligible = false;
            row.isolation.partition_eligible = false;
            row.isolation.interval.actual_label_end = None;
            row.isolation.interval.temporal_eligible = false;
            row.isolation.interval.label_hash = Some(hash("different-unknown-label"));
            row.isolation.reasons = vec![ResearchIsolationReason::UnknownLabelEnd];
        }
    }
    assert_eq!(scopes(&f.inputs(), &graph(&f.inputs())), expected);
}

#[test]
fn non_test_and_empty_sources_keep_registered_denominator_and_undefined_empty_ratio() {
    let mut f = Fixture::new();
    let stages = [
        Some(ResearchStage::Train),
        Some(ResearchStage::Tune),
        Some(ResearchStage::Calibration),
        None,
    ];
    for (i, row) in f.facts.iter_mut().flat_map(|f| &mut f.rows).enumerate() {
        row.isolation.stage = stages[i % 4];
    }
    let s = scopes(&f.inputs(), &graph(&f.inputs()));
    assert_eq!(s.all_registered.physical_rows, 5);
    assert_eq!(s.main_test.physical_rows, 0);
    assert!(s.main_test.groups.is_empty());
    assert!(s.main_test.largest_group_share.is_none());
    assert!(s.main_representatives.iter().flatten().all(Option::is_none));
    assert!(
        s.source_test_representatives
            .iter()
            .flatten()
            .all(Option::is_none)
    );
    let h = hash("actual-zero");
    let zero = facts(4, &[]);
    let inputs = [DependencyGraphSource {
        source_hash: &h,
        facts: &zero,
    }];
    let graph = graph(&inputs);
    let s =
        prepare_dependency_scopes(&inputs, &[0], &graph, 0, &|| Ok::<_, DomainError>(())).unwrap();
    assert!(s.all_registered.largest_group_share.is_none());
    assert!(s.main_test.largest_group_share.is_none());
    assert_eq!(s.source_test.len(), 1);
    assert!(s.source_test[0].largest_group_share.is_none());
}

#[test]
fn a_single_large_dependency_group_is_retained_and_share_is_an_integer_ratio() {
    let mut f = Fixture::new();
    f.facts[2].groups[1].securities.push("A".into());
    let inputs = f.inputs();
    let graph = graph(&inputs);
    let s = scopes(&inputs, &graph);
    assert_eq!(graph.groups.len(), 1);
    assert_eq!(s.main_test.groups.len(), 1);
    assert_eq!(
        s.main_test.largest_group_share,
        Some(ValidationDependencyShare {
            numerator: 3,
            denominator: 3
        })
    );
    assert_eq!(
        s.all_registered.largest_group_share,
        Some(ValidationDependencyShare {
            numerator: 5,
            denominator: 5
        })
    );
}

#[test]
fn invalid_main_order_and_mismatched_mapping_or_original_population_are_rejected() {
    let f = Fixture::new();
    let inputs = f.inputs();
    let original = graph(&inputs);
    for mains in [vec![], vec![2, 0], vec![0, 0], vec![0, 3]] {
        assert_eq!(
            prepare_dependency_scopes(&inputs, &mains, &original, 0, &|| Ok::<_, DomainError>(()))
                .unwrap_err()
                .code,
            "context_conflict"
        );
    }
    for case in 0..4 {
        let mut changed = graph(&inputs);
        match case {
            0 => changed.registered_samples += 1,
            1 => changed.groups[0].registered_samples += 1,
            2 => changed.source_groups.get_mut(&f.hashes[0]).unwrap()[0] = usize::MAX,
            _ => {
                changed.source_groups.remove(&f.hashes[0]);
            }
        }
        assert_eq!(
            prepare_dependency_scopes(&inputs, &[0, 2], &changed, 0, &|| Ok::<_, DomainError>(()))
                .unwrap_err()
                .code,
            "context_conflict"
        );
    }
}

#[test]
fn combined_visit_budget_and_cancellation_preserve_original_inputs_and_repeatability() {
    let f = Fixture::new();
    let inputs = f.inputs();
    let mut graph = graph(&inputs);
    let before = content_hash(&inputs).unwrap();
    assert_eq!(
        prepare_dependency_scopes(
            &inputs,
            &[0, 2],
            &graph,
            usize::MAX,
            &|| Ok::<_, DomainError>(())
        )
        .unwrap_err()
        .code,
        "capacity_exceeded"
    );
    let calls = AtomicUsize::new(0);
    let expected = prepare_dependency_scopes(&inputs, &[0, 2], &graph, 0, &|| {
        calls.fetch_add(1, Ordering::SeqCst);
        Ok::<_, DomainError>(())
    })
    .unwrap();
    for stop in 0..calls.load(Ordering::SeqCst) {
        let at = AtomicUsize::new(0);
        assert_eq!(
            prepare_dependency_scopes(&inputs, &[0, 2], &graph, 0, &|| {
                if at.fetch_add(1, Ordering::SeqCst) == stop {
                    Err(DomainError::new("cancelled", "synthetic", "cancelled"))
                } else {
                    Ok(())
                }
            })
            .unwrap_err()
            .code,
            "cancelled"
        );
    }
    assert_eq!(scopes(&inputs, &graph), expected);
    assert_eq!(content_hash(&inputs).unwrap(), before);
    let used = expected.reference_visits - graph.reference_visits;
    graph.reference_visits = ValidationRules::baseline().maximum_visits - used;
    assert_eq!(
        scopes(&inputs, &graph).reference_visits,
        ValidationRules::baseline().maximum_visits
    );
    graph.reference_visits += 1;
    assert_eq!(
        prepare_dependency_scopes(&inputs, &[0, 2], &graph, 0, &|| Ok::<_, DomainError>(()))
            .unwrap_err()
            .code,
        "capacity_exceeded"
    );
}
