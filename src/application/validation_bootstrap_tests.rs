//! Synthetic selector/whole-group fixtures; actual source authority is checked by existing PG consumers.
use super::*;
use crate::domain::{
    validation_dependency_graph::ValidationCrossSourceGroup,
    validation_dependency_scopes::{ValidationDependencyGroupCount, ValidationDependencyShare},
};
use ValidationDependencyCohort as C;
use std::collections::BTreeMap;
fn counts(physical: usize, groups: &[(usize, usize)]) -> ValidationDependencyScopeCounts {
    let representatives = groups.iter().map(|p| p.1).sum::<usize>();
    ValidationDependencyScopeCounts {
        physical_rows: physical,
        representative_rows: representatives,
        duplicate_rows: physical - representatives,
        groups: groups
            .iter()
            .map(|(i, n)| ValidationDependencyGroupCount {
                group_index: *i,
                rows: *n,
            })
            .collect(),
        largest_group_share: groups
            .iter()
            .map(|p| p.1)
            .max()
            .map(|n| ValidationDependencyShare {
                numerator: n,
                denominator: representatives,
            }),
    }
}
fn scenario(
    id: &str,
    binding: ValidationDependencyScenarioBinding,
) -> ValidationDependencyScenario {
    ValidationDependencyScenario {
        scenario_id: id.into(),
        fold_id: "fold".into(),
        binding,
    }
}
#[test]
fn main_source_threshold_and_unselected_scopes_keep_distinct_registered_meanings() {
    let main = BTreeMap::from([(C::CommonResponse, counts(6, &[(0, 2), (1, 3)]))]);
    let sources = vec![BTreeMap::from([(
        C::CommonResponse,
        counts(4, &[(0, 1), (1, 2)]),
    )])];
    let scenarios = [
        scenario(
            "main",
            ValidationDependencyScenarioBinding::Actual { source_index: 0 },
        ),
        scenario(
            "threshold",
            ValidationDependencyScenarioBinding::ReusedMain { source_index: 0 },
        ),
        scenario(
            "unselected",
            ValidationDependencyScenarioBinding::NoAlternativeSelected,
        ),
    ];
    let Selection::Complete(all) = select(
        &scenarios,
        &main,
        &sources,
        ResearchTrack::Common,
        &ValidationHypothesisScope::MainTests {},
        C::CommonResponse,
    )
    .unwrap() else {
        panic!("main required")
    };
    assert_eq!(all.representative_rows, 5);
    let mut references = vec![];
    for id in ["main", "threshold"] {
        let Selection::Complete(one) = select(
            &scenarios,
            &main,
            &sources,
            ResearchTrack::Common,
            &ValidationHypothesisScope::ScenarioTest {
                scenario_id: id.into(),
            },
            C::CommonResponse,
        )
        .unwrap() else {
            panic!("source required")
        };
        assert_eq!(one.representative_rows, 3);
        references.push(one);
    }
    assert!(std::ptr::eq(references[0], references[1]));
    assert!(matches!(
        select(
            &scenarios,
            &main,
            &sources,
            ResearchTrack::Common,
            &ValidationHypothesisScope::ScenarioTest {
                scenario_id: "unselected".into()
            },
            C::CommonResponse
        )
        .unwrap(),
        Selection::NoAlternativeSelected
    ));
    assert!(
        select(
            &scenarios,
            &main,
            &sources,
            ResearchTrack::Common,
            &ValidationHypothesisScope::ScenarioTest {
                scenario_id: "missing".into()
            },
            C::CommonResponse
        )
        .is_err()
    );
}
#[test]
fn detector_common_is_not_applicable_and_actual_zero_is_complete() {
    let main = BTreeMap::from([(C::CandidateProbability, counts(0, &[]))]);
    let Selection::Complete(zero) = select(
        &[],
        &main,
        &[],
        ResearchTrack::Detector,
        &ValidationHypothesisScope::MainTests {},
        C::CandidateProbability,
    )
    .unwrap() else {
        panic!("actual zero required")
    };
    assert_eq!(zero.representative_rows, 0);
    assert!(matches!(
        select(
            &[],
            &main,
            &[],
            ResearchTrack::Detector,
            &ValidationHypothesisScope::MainTests {},
            C::CommonProbability
        )
        .unwrap(),
        Selection::NotApplicable
    ));
    assert!(
        select(
            &[],
            &main,
            &[],
            ResearchTrack::Common,
            &ValidationHypothesisScope::MainTests {},
            C::CommonProbability
        )
        .is_err()
    );
    assert!(
        select(
            &[],
            &main,
            &[],
            ResearchTrack::Detector,
            &ValidationHypothesisScope::MainTests {},
            C::BaselineProbability
        )
        .is_err()
    );
}
fn graph() -> ValidationDependencyGraph {
    ValidationDependencyGraph {
        groups: [4, 3]
            .into_iter()
            .enumerate()
            .map(|(i, n)| ValidationCrossSourceGroup {
                group_id: format!("{:064x}", i + 1),
                nodes: vec![],
                registered_samples: n,
            })
            .collect(),
        source_groups: BTreeMap::new(),
        registered_samples: 7,
        reference_visits: 0,
    }
}
#[test]
fn selected_groups_preserve_full_global_identity_and_exact_representative_count() {
    let g = graph();
    let selected = counts(6, &[(0, 1), (1, 3)]);
    let before = content_hash(&(&g, &selected)).unwrap();
    let output = entries(&g, &selected, &mut || Ok(())).unwrap();
    assert_eq!(
        output,
        vec![
            ValidationBootstrapGroup {
                group_id: format!("{:064x}", 1),
                selected_rows: 1
            },
            ValidationBootstrapGroup {
                group_id: format!("{:064x}", 2),
                selected_rows: 3
            }
        ]
    );
    assert_eq!(output.len(), 2);
    assert_eq!(content_hash(&(&g, &selected)).unwrap(), before);
    for stop in 0..2 {
        let mut at = 0;
        assert_eq!(
            entries(&g, &selected, &mut || {
                let current = at;
                at += 1;
                if current == stop {
                    Err(DomainError::new("cancelled", "synthetic", "cancelled").into())
                } else {
                    Ok(())
                }
            })
            .unwrap_err()
            .code(),
            "cancelled"
        );
    }
    for bad in [
        counts(6, &[(0, 5), (1, 1)]),
        counts(4, &[(0, 2), (0, 2)]),
        counts(4, &[(1, 2), (0, 2)]),
        counts(1, &[(2, 1)]),
    ] {
        assert!(entries(&g, &bad, &mut || Ok(())).is_err());
    }
    let mut bad = selected.clone();
    bad.representative_rows += 1;
    assert!(entries(&g, &bad, &mut || Ok(())).is_err());
    bad = selected.clone();
    bad.duplicate_rows += 1;
    assert!(entries(&g, &bad, &mut || Ok(())).is_err());
    assert_eq!(content_hash(&(&g, &selected)).unwrap(), before);
}
