//! Synthetic compact originals; these tests grant no physical source or research authority.
use super::*;
use crate::domain::{
    market_rules::CalendarSnapshot,
    research_dependencies::ResearchDependencyCounts,
    research_isolation::{
        ResearchInformationInterval, ResearchIsolatedSample, ResearchIsolationReason,
    },
    research_partitions::ResearchStage,
    validation_dependency_projection::{
        ValidationDependencyAlias, ValidationDependencyObservation,
        ValidationOriginalDependencyGroup,
    },
};
use chrono::{Datelike, Duration};
use std::sync::atomic::{AtomicUsize, Ordering};

pub(crate) fn hash(value: &str) -> String {
    content_hash(&value).unwrap()
}
fn date(day: u32) -> NaiveDate {
    NaiveDate::from_ymd_opt(2026, 11, day).unwrap()
}
fn calendar() -> CalendarSnapshot {
    let from = date(1);
    let to = NaiveDate::from_ymd_opt(2026, 12, 1).unwrap();
    let days = (0..(to - from).num_days())
        .map(|n| {
            let d = from + Duration::days(n);
            (d, d.weekday().number_from_monday() <= 5)
        })
        .collect();
    CalendarSnapshot {
        version: "synthetic".into(),
        source: "synthetic".into(),
        observed_at: "2026-11-01T08:00:00Z".parse().unwrap(),
        from,
        to,
        source_content_hash: content_hash(&days).unwrap(),
        days,
    }
}
pub(crate) fn facts(id: usize, groups: &[(usize, u32, &[&str])]) -> ValidationDependencyFacts {
    let mut result = ValidationDependencyFacts {
        original_dependency_hash: hash(&format!("ledger-{id}")),
        original_counts: ResearchDependencyCounts {
            registered_samples: 0,
            lineage_groups: groups.len(),
            security_groups: groups.len(),
            time_blocks: groups.len(),
            time_groups: groups.len(),
            combined_groups: groups.len(),
            eligible_combined_groups: BTreeMap::new(),
        },
        calendar: calendar(),
        rows: vec![],
        groups: vec![],
        aliases: vec![],
    };
    for (group_index, &(n, day, securities)) in groups.iter().enumerate() {
        let mut group = ValidationOriginalDependencyGroup {
            original_group_id: hash(&format!("group-{id}-{group_index}")),
            sample_indices: vec![],
            ancestor_snapshot_ids: vec![],
            securities: securities.iter().map(|s| (*s).into()).collect(),
            sessions: vec![date(day)],
        };
        for _ in 0..n {
            let ordinal = result.rows.len();
            let sample_id = hash(&format!("sample-{id}-{ordinal}"));
            let snapshot_id = hash(&format!("snapshot-{id}-{ordinal}"));
            let trigger_at = date(day).and_hms_opt(8, 0, 0).unwrap().and_utc();
            group.sample_indices.push(ordinal);
            group.ancestor_snapshot_ids.push(snapshot_id.clone());
            result.rows.push(ValidationDependencyObservation {
                ordinal,
                sample_id: sample_id.clone(),
                sample_hash: hash(&format!("row-{id}-{ordinal}")),
                snapshot_id: snapshot_id.clone(),
                observation_id: hash(&format!("observation-{id}-{ordinal}")),
                session_date: date(day),
                combined_group: group_index,
                isolation: ResearchIsolatedSample {
                    interval: ResearchInformationInterval {
                        sample_id,
                        trigger_at,
                        population_member: true,
                        label_hash: Some(hash("label")),
                        label_read_as_of: Some(trigger_at),
                        actual_label_end: Some(trigger_at),
                        temporal_eligible: true,
                    },
                    stage: Some(ResearchStage::Test),
                    purged_at: None,
                    embargo_date: None,
                    partition_eligible: true,
                    reasons: vec![],
                },
                dependency_eligible: true,
                cross_partition_overlaps: vec![],
            });
            result.aliases.push(ValidationDependencyAlias {
                run_id: Uuid::from_u128(id as u128 + 1),
                snapshot_id,
                run_hash: hash(&format!("run-{id}")),
                snapshot_hash: hash(&format!("body-{id}-{ordinal}")),
                combined_group: group_index,
            });
        }
        result.groups.push(group);
    }
    result.original_counts.registered_samples = result.rows.len();
    result
}
fn source<'a>(id: &'a str, facts: &'a ValidationDependencyFacts) -> DependencyGraphSource<'a> {
    DependencyGraphSource {
        source_hash: id,
        facts,
    }
}
fn run(inputs: &[DependencyGraphSource<'_>]) -> ValidationDependencyGraph {
    connect_dependency_graph(inputs, 0, &|| Ok::<_, DomainError>(())).unwrap()
}

#[test]
fn original_unknown_bridge_connects_across_sources_without_splitting_complete_groups() {
    let a = facts(1, &[(1, 11, &["A"]), (1, 25, &["B"])]);
    let mut b = facts(2, &[(2, 18, &["A", "B"]), (1, 30, &["C"])]);
    b.rows[1].isolation.partition_eligible = false;
    b.rows[1].isolation.interval.actual_label_end = None;
    b.rows[1].isolation.interval.temporal_eligible = false;
    b.rows[1].isolation.reasons = vec![ResearchIsolationReason::UnknownLabelEnd];
    b.rows[1].dependency_eligible = false;
    let (ha, hb) = (hash("source-a"), hash("source-b"));
    let result = run(&[source(&ha, &a), source(&hb, &b)]);
    assert_eq!(result.registered_samples, 5);
    assert_eq!(result.groups.len(), 2);
    let sizes: BTreeSet<_> = result.groups.iter().map(|g| g.registered_samples).collect();
    assert_eq!(sizes, BTreeSet::from([1, 4]));
    assert_eq!(result.source_groups[&ha][0], result.source_groups[&ha][1]);
    assert_eq!(result.source_groups[&ha][0], result.source_groups[&hb][0]);
    assert_ne!(result.source_groups[&hb][0], result.source_groups[&hb][1]);
    assert_eq!(
        result.groups.iter().map(|g| g.nodes.len()).sum::<usize>(),
        4
    );
}

#[test]
fn actual_dates_connect_overlapping_blocks_across_different_calendar_origins() {
    let a = facts(1, &[(1, 11, &["A"])]);
    let mut b = facts(2, &[(1, 13, &["B"])]);
    b.calendar.from = date(9);
    b.calendar.days.retain(|d, _| *d >= date(9));
    b.calendar.source_content_hash = content_hash(&b.calendar.days).unwrap();
    let (ha, hb) = (hash("a"), hash("b"));
    assert_eq!(run(&[source(&ha, &a), source(&hb, &b)]).groups.len(), 2);
    b.groups[0].sessions.extend([date(10), date(11), date(12)]);
    let result = run(&[source(&ha, &a), source(&hb, &b)]);
    assert_eq!(result.groups.len(), 1);
    assert_eq!(result.groups[0].registered_samples, 2);
    b.calendar.days.insert(date(14), true);
    b.calendar.source_content_hash = content_hash(&b.calendar.days).unwrap();
    let error = connect_dependency_graph(&[source(&ha, &a), source(&hb, &b)], 0, &|| {
        Ok::<_, DomainError>(())
    })
    .unwrap_err();
    assert_eq!(error.code, "context_conflict");
}

#[test]
fn shared_canonical_ancestors_connect_physical_aliases_and_reject_conflicting_bodies() {
    let a = facts(1, &[(1, 11, &["A"])]);
    let mut b = facts(2, &[(1, 18, &["B"])]);
    // Add a shared ancestor rather than changing the later day's own observation.
    b.groups[0]
        .ancestor_snapshot_ids
        .push(a.rows[0].snapshot_id.clone());
    let mut alias = a.aliases[0].clone();
    alias.combined_group = 0;
    b.aliases.push(alias);
    let (ha, hb) = (hash("a"), hash("b"));
    assert_eq!(run(&[source(&ha, &a), source(&hb, &b)]).groups.len(), 1);
    for corrupt in 0..3 {
        let mut changed = b.clone();
        match corrupt {
            0 => changed.aliases[1].snapshot_hash = hash("changed-body"),
            1 => changed.aliases[1].run_hash = hash("changed-run"),
            _ => {
                changed.aliases.pop();
            }
        }
        assert_eq!(
            connect_dependency_graph(&[source(&ha, &a), source(&hb, &changed)], 0, &|| Ok::<
                _,
                DomainError,
            >(
                ()
            ))
            .unwrap_err()
            .code,
            "context_conflict"
        );
    }
}

#[test]
fn source_arrival_order_preserves_canonical_group_identity_and_all_mappings() {
    let a = facts(1, &[(1, 11, &["A"]), (2, 25, &["C"])]);
    let b = facts(2, &[(1, 18, &["A"])]);
    let (ha, hb) = (hash("a"), hash("b"));
    let forward = run(&[source(&ha, &a), source(&hb, &b)]);
    let reverse = run(&[source(&hb, &b), source(&ha, &a)]);
    assert_eq!(
        serde_json::to_vec(&forward).unwrap(),
        serde_json::to_vec(&reverse).unwrap()
    );
    assert!(
        forward
            .groups
            .iter()
            .all(|g| g.nodes.windows(2).all(|p| p[0] < p[1]))
    );
}

#[test]
fn zero_keeps_actual_source_mapping_and_malformed_original_members_are_rejected() {
    let empty = facts(1, &[]);
    let ha = hash("empty");
    let result = run(&[source(&ha, &empty)]);
    assert_eq!(result.registered_samples, 0);
    assert!(result.groups.is_empty());
    assert_eq!(result.source_groups, BTreeMap::from([(ha.clone(), vec![])]));
    assert!(connect_dependency_graph(&[], 0, &|| Ok::<_, DomainError>(())).is_err());
    let original = facts(1, &[(2, 11, &["A"])]);
    for case in 0..5 {
        let mut changed = original.clone();
        match case {
            0 => changed.groups[0].sample_indices.pop().map(|_| ()).unwrap(),
            1 => changed.groups[0].sample_indices.push(usize::MAX),
            2 => changed.rows[0].ordinal = 1,
            3 => changed.rows[1].combined_group = 2,
            _ => changed.aliases[0].combined_group = 1,
        }
        assert_eq!(
            connect_dependency_graph(&[source(&ha, &changed)], 0, &|| Ok::<_, DomainError>(()))
                .unwrap_err()
                .code,
            "context_conflict"
        );
    }
}

#[test]
fn shared_budget_and_all_cancellation_boundaries_preserve_inputs_for_retry() {
    let a = facts(1, &[(2, 11, &["A"])]);
    let ha = hash("a");
    let inputs = [source(&ha, &a)];
    let before = content_hash(&inputs).unwrap();
    assert_eq!(
        connect_dependency_graph(&inputs, usize::MAX, &|| Ok::<_, DomainError>(()))
            .unwrap_err()
            .code,
        "capacity_exceeded"
    );
    let calls = AtomicUsize::new(0);
    let expected = connect_dependency_graph(&inputs, 0, &|| {
        calls.fetch_add(1, Ordering::SeqCst);
        Ok::<_, DomainError>(())
    })
    .unwrap();
    for stop in 0..calls.load(Ordering::SeqCst) {
        let at = AtomicUsize::new(0);
        assert_eq!(
            connect_dependency_graph(&inputs, 0, &|| {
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
    assert_eq!(content_hash(&inputs).unwrap(), before);
    assert_eq!(run(&inputs), expected);
}
