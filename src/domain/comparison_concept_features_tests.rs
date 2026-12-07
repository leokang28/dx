//! Synthetic historical snapshots; no current classification is accepted as historical evidence.
use super::*;
use crate::domain::{
    policy::content_hash,
    time::{Mode, TimeEvidence},
};
use chrono::Duration;

fn fixture() -> (
    ComparisonConceptInput,
    BTreeMap<String, ComparisonSourceReference>,
) {
    let trigger: DateTime<Utc> = "2026-01-29T07:00:00Z".parse().unwrap();
    let reference = ComparisonSourceReference {
        family: ResearchFeatureFamily::HistoricalConcept,
        source_key: "synthetic:historical-concept-snapshot".into(),
        root_hash: content_hash(&"synthetic-root").unwrap(),
        content_hash: content_hash(&"synthetic-concept-body").unwrap(),
        source_as_of: trigger - Duration::days(10),
        known_at: TimeEvidence::Trusted {
            at: trigger - Duration::days(10),
            evidence: "synthetic-publication".into(),
        },
        received_at: trigger + Duration::days(10),
        provenance: Provenance::Synthetic,
    };
    let id = reference.fingerprint().unwrap();
    let members: Vec<_> = (1..=4).map(|i| format!("TEST.{i:06}.SZ")).collect();
    let memberships = members
        .iter()
        .zip([vec!["A", "B"], vec!["A"], vec!["C"], vec![]])
        .map(|(security_id, ids)| ComparisonConceptMembership {
            security_id: security_id.clone(),
            concept_ids: Some(ids.into_iter().map(String::from).collect()),
        })
        .collect();
    (
        ComparisonConceptInput {
            context: ComparisonFeatureContext {
                trigger_at: trigger,
                mode: Mode::Exploratory,
                provenance: Provenance::Synthetic,
            },
            members,
            snapshot: Some(ComparisonConceptSnapshot {
                kind: ComparisonConceptSnapshotKind::Historical,
                effective_from: trigger - Duration::days(30),
                effective_until: None,
                memberships,
                source: id.clone(),
            }),
        },
        [(id, reference)].into(),
    )
}

fn compute(
    input: &ComparisonConceptInput,
    sources: &BTreeMap<String, ComparisonSourceReference>,
) -> Vec<ComparisonFeatureCell> {
    concept_features(input, sources, &ComparisonRules::baseline()).unwrap()
}
fn values(cells: &[ComparisonFeatureCell]) -> Vec<Option<String>> {
    cells
        .iter()
        .zip(concept_feature_definitions())
        .map(|(c, d)| c.encoded_value(&d).unwrap().map(n::store))
        .collect()
}
fn assert_missing(cells: &[ComparisonFeatureCell], covered: usize, expected: usize) {
    assert!(
        cells
            .iter()
            .all(|c| matches!(c.value, ComparisonFeatureValue::Missing { .. }))
    );
    assert!(cells.iter().all(|c| c.coverage
        == ComparisonFeatureCoverage {
            covered,
            expected: Some(expected)
        }));
    assert_eq!(values(cells), [None, None, None, None]);
}
fn replace_reference(
    input: &mut ComparisonConceptInput,
    inventory: &mut BTreeMap<String, ComparisonSourceReference>,
    change: impl FnOnce(&mut ComparisonSourceReference),
) {
    let snapshot = input.snapshot.as_mut().unwrap();
    let mut reference = inventory.remove(&snapshot.source).unwrap();
    change(&mut reference);
    let id = reference.fingerprint().unwrap();
    inventory.insert(id.clone(), reference);
    snapshot.source = id;
}

#[test]
fn comparison_b3_complete_synthetic_snapshot_computes_four_registered_static_fields() {
    let (mut input, sources) = fixture();
    let bytes = serde_json::to_vec(&input).unwrap();
    let cells = compute(&input, &sources);
    assert_eq!(
        values(&cells),
        [
            Some("0.75".into()),
            Some("0.5".into()),
            Some("1".into()),
            Some("3".into())
        ]
    );
    assert!(cells.iter().all(|c| c.coverage
        == ComparisonFeatureCoverage {
            covered: 4,
            expected: Some(4)
        }));
    assert_eq!(cells, compute(&input, &sources));
    assert_eq!(bytes, serde_json::to_vec(&input).unwrap());
    assert_eq!(
        cells.iter().map(|c| c.key.as_str()).collect::<Vec<_>>(),
        [
            "concept_member_fraction",
            "concept_largest_fraction",
            "concept_mean_memberships",
            "concept_distinct_count"
        ]
    );
    assert!(
        concept_feature_definitions()
            .iter()
            .all(|d| d.family == ResearchFeatureFamily::HistoricalConcept
                && d.known_absence_encoding.as_deref() == Some("0")
                && d.not_applicable_encoding.is_none())
    );
    input
        .snapshot
        .as_mut()
        .unwrap()
        .memberships
        .push(ComparisonConceptMembership {
            security_id: "TEST.999999.SZ".into(),
            concept_ids: Some(vec!["outside_original".into()]),
        });
    assert_eq!(values(&compute(&input, &sources)), values(&cells));
}

#[test]
fn comparison_b3_complete_empty_mapping_is_known_zero_not_unknown_source_or_empty_candidate() {
    let (mut input, sources) = fixture();
    for row in &mut input.snapshot.as_mut().unwrap().memberships {
        row.concept_ids = Some(vec![]);
    }
    let cells = compute(&input, &sources);
    assert!(
        cells
            .iter()
            .all(|c| matches!(c.value, ComparisonFeatureValue::KnownAbsence { .. }))
    );
    assert_eq!(
        values(&cells),
        [
            Some("0".into()),
            Some("0".into()),
            Some("0".into()),
            Some("0".into())
        ]
    );
    assert!(cells.iter().all(|c| c.coverage.covered == 4));
    for row in &mut input.snapshot.as_mut().unwrap().memberships {
        row.concept_ids = None;
    }
    assert_missing(&compute(&input, &sources), 0, 4);
    input.members.clear();
    assert_missing(&compute(&input, &sources), 0, 0);
}

#[test]
fn comparison_b3_missing_member_or_incomplete_list_never_drops_original_denominator() {
    let (original, sources) = fixture();
    for remove in [true, false] {
        let mut input = original.clone();
        if remove {
            input.snapshot.as_mut().unwrap().memberships.pop();
        } else {
            input.snapshot.as_mut().unwrap().memberships[3].concept_ids = None;
        }
        assert_missing(&compute(&input, &sources), 3, 4);
    }
}

#[test]
fn comparison_b3_current_classification_and_absent_source_never_supply_historical_values() {
    let (mut input, sources) = fixture();
    // Both source clock and effective interval precede the trigger; kind still matters.
    input.snapshot.as_mut().unwrap().kind = ComparisonConceptSnapshotKind::Current;
    let cells = compute(&input, &sources);
    assert_missing(&cells, 0, 4);
    assert!(
        matches!(&cells[0].value, ComparisonFeatureValue::Missing { reason } if reason == "current_concepts_cannot_supply_history")
    );
    input.snapshot = None;
    let cells = compute(&input, &BTreeMap::new());
    assert_missing(&cells, 0, 4);
    assert!(
        matches!(&cells[0].value, ComparisonFeatureValue::Missing { reason } if reason == "no_registered_historical_concept_membership_source")
    );
    assert!(cells.iter().all(|c| c.sources.is_empty()));
}

#[test]
fn comparison_b3_effective_interval_is_half_open_and_independent_of_source_publication() {
    let (original, sources) = fixture();
    let mut input = original.clone();
    input.snapshot.as_mut().unwrap().effective_from = input.context.trigger_at;
    assert_eq!(values(&compute(&input, &sources))[0], Some("0.75".into()));
    input.snapshot.as_mut().unwrap().effective_from += Duration::microseconds(1);
    assert_missing(&compute(&input, &sources), 0, 4);
    let mut input = original;
    input.snapshot.as_mut().unwrap().effective_until = Some(input.context.trigger_at);
    assert_missing(&compute(&input, &sources), 0, 4);
    input.snapshot.as_mut().unwrap().effective_until =
        Some(input.context.trigger_at + Duration::microseconds(1));
    assert_eq!(values(&compute(&input, &sources))[0], Some("0.75".into()));
    let snapshot = input.snapshot.as_mut().unwrap();
    snapshot.effective_until = Some(snapshot.effective_from);
    assert!(concept_features(&input, &sources, &ComparisonRules::baseline()).is_err());
}

#[test]
fn comparison_b3_future_rehashed_source_and_unknown_time_cannot_backfill_history() {
    let (original, inventory) = fixture();
    for case in 0..4 {
        let mut input = original.clone();
        let mut sources = inventory.clone();
        let trigger = input.context.trigger_at;
        replace_reference(&mut input, &mut sources, |reference| match case {
            0 => {
                reference.known_at = TimeEvidence::Trusted {
                    at: trigger + Duration::microseconds(1),
                    evidence: "synthetic_future".into(),
                }
            }
            1 => reference.source_as_of = trigger + Duration::microseconds(1),
            2 => reference.provenance = Provenance::Source,
            _ => reference.family = ResearchFeatureFamily::News,
        });
        assert!(concept_features(&input, &sources, &ComparisonRules::baseline()).is_err());
    }
    let mut input = original;
    let mut sources = inventory;
    replace_reference(&mut input, &mut sources, |r| {
        r.known_at = TimeEvidence::Missing {
            reason: "synthetic_unknown".into(),
        }
    });
    assert_missing(&compute(&input, &sources), 0, 4);
}

#[test]
fn comparison_b3_duplicate_unordered_invalid_ids_and_source_identity_are_rejected() {
    let (original, sources) = fixture();
    for case in 0..8 {
        let mut input = original.clone();
        let snapshot = input.snapshot.as_mut().unwrap();
        match case {
            0 => input.members.swap(0, 1),
            1 => snapshot.memberships.swap(0, 1),
            2 => snapshot.memberships[1] = snapshot.memberships[0].clone(),
            3 => snapshot.memberships[0].concept_ids = Some(vec!["A".into(), "A".into()]),
            4 => snapshot.memberships[0].concept_ids = Some(vec!["B".into(), "A".into()]),
            5 => snapshot.memberships[0].concept_ids = Some(vec![" ".into()]),
            6 => snapshot.memberships[0].security_id = "000001.SZ".into(),
            _ => snapshot.effective_from += Duration::nanoseconds(1),
        }
        assert!(
            concept_features(&input, &sources, &ComparisonRules::baseline()).is_err(),
            "case {case}"
        );
    }
    assert!(concept_features(&original, &BTreeMap::new(), &ComparisonRules::baseline()).is_err());
    let mut sources = sources;
    sources.values_mut().next().unwrap().content_hash = "0".repeat(64);
    assert!(concept_features(&original, &sources, &ComparisonRules::baseline()).is_err());
}

#[test]
fn comparison_b3_fraction_uses_complete_members_and_registered_decimal_rounding() {
    let (mut input, sources) = fixture();
    input.members.pop();
    input.snapshot.as_mut().unwrap().memberships[1].concept_ids = Some(vec![]);
    let cells = compute(&input, &sources);
    assert_eq!(
        values(&cells),
        [
            Some("0.666666666667".into()),
            Some("0.333333333333".into()),
            Some("1".into()),
            Some("3".into())
        ]
    );
    assert!(
        cells
            .iter()
            .all(|c| c.coverage.covered == 3 && c.coverage.expected == Some(3))
    );
}

#[test]
fn comparison_b3_registered_roster_and_concept_limits_bound_work() {
    let (original, sources) = fixture();
    let mut input = original.clone();
    input.snapshot.as_mut().unwrap().memberships[0].concept_ids =
        Some((0..4097).map(|i| format!("concept{i:05}")).collect());
    assert_eq!(
        concept_features(&input, &sources, &ComparisonRules::baseline())
            .unwrap_err()
            .code,
        "capacity_exceeded"
    );
    let mut input = original;
    input.snapshot.as_mut().unwrap().memberships = (0..10001)
        .map(|i| ComparisonConceptMembership {
            security_id: format!("TEST.{i:06}.SZ"),
            concept_ids: Some(vec![]),
        })
        .collect();
    assert_eq!(
        concept_features(&input, &sources, &ComparisonRules::baseline())
            .unwrap_err()
            .code,
        "capacity_exceeded"
    );
}
