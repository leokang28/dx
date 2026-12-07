use super::*;
use crate::domain::{
    episode_contract::{
        EpisodeMatchEvidence, EpisodeParent, EpisodeRules, EpisodeTransition,
        tests::{context, observation},
    },
    research_isolation::ResearchInformationInterval,
    research_request::{ResearchIsolation, ResearchPartition, ResearchPartitions},
};
use chrono::{Datelike, Duration};

fn at(day: u32) -> DateTime<Utc> {
    format!("2026-11-{day:02}T08:00:00Z").parse().unwrap()
}
fn node(
    name: &str,
    day: u32,
    seq: u32,
    transition: EpisodeTransition,
    parents: &[&EpisodeSnapshot],
    members: &[&str],
) -> EpisodeSnapshot {
    EpisodeSnapshot::new(
        context(day, seq),
        observation(name, members),
        transition,
        parents
            .iter()
            .map(|p| EpisodeParent {
                episode_id: p.episode_id.clone(),
                snapshot_id: p.snapshot_id.clone(),
                evidence: EpisodeMatchEvidence {
                    common_members: 0,
                    union_members: 0,
                    same_origin: true,
                    event_relation_ids: vec![],
                },
            })
            .collect(),
        &EpisodeRules::baseline(),
    )
    .unwrap()
}
fn start(name: &str, day: u32, members: &[&str]) -> EpisodeSnapshot {
    node(name, day, 0, EpisodeTransition::Started, &[], members)
}
struct Fixture {
    calendar: CalendarSnapshot,
    parts: ResearchPartitions,
    policy: ResearchIsolation,
    inputs: Vec<ResearchDependencyInput>,
    lineage: Vec<EpisodeSnapshot>,
    intervals: Vec<ResearchInformationInterval>,
}
impl Fixture {
    fn new(lineage: Vec<EpisodeSnapshot>, registered: &[&EpisodeSnapshot]) -> Self {
        let from = at(12).date_naive();
        let to = NaiveDate::from_ymd_opt(2026, 12, 2).unwrap();
        let days = (0..(to - from).num_days())
            .map(|i| {
                let day = from + Duration::days(i);
                (day, day.weekday().number_from_monday() <= 5)
            })
            .collect();
        let part = |start, end| ResearchPartition {
            start: at(start),
            end: at(end),
            label_read_as_of: at(end),
        };
        let parts = ResearchPartitions {
            train: part(13, 17),
            tune: part(17, 20),
            calibration: part(20, 25),
            test: part(25, 30),
        };
        let inputs: Vec<_> = registered
            .iter()
            .map(|n| ResearchDependencyInput {
                sample_id: content_hash(&("synthetic-sample", &n.snapshot_id)).unwrap(),
                snapshot_id: n.snapshot_id.clone(),
            })
            .collect();
        let intervals = inputs
            .iter()
            .zip(registered)
            .map(|(input, n)| {
                let stage = parts.stage_at(n.context.as_of).unwrap();
                ResearchInformationInterval {
                    sample_id: input.sample_id.clone(),
                    trigger_at: n.context.as_of,
                    population_member: true,
                    label_hash: stage.map(|_| "a".repeat(64)),
                    label_read_as_of: stage.map(|s| parts.partition(s).label_read_as_of),
                    actual_label_end: stage.map(|_| n.context.as_of),
                    temporal_eligible: stage.is_some(),
                }
            })
            .collect();
        Self {
            calendar: CalendarSnapshot {
                version: "synthetic-dependency-calendar".into(),
                source: "synthetic".into(),
                observed_at: at(12),
                from,
                to,
                source_content_hash: content_hash(&days).unwrap(),
                days,
            },
            parts,
            policy: ResearchIsolation {
                embargo_sessions: 0,
                time_block_sessions: 5,
            },
            inputs,
            lineage,
            intervals,
        }
    }
    fn isolation(&self) -> ResearchIsolationLedger {
        isolate_samples(
            &self.parts,
            &self.policy,
            &self.calendar,
            &self.intervals,
            &ResearchRules::baseline(),
        )
        .unwrap()
    }
    fn run(&self) -> Result<ResearchDependencyLedger> {
        group_dependencies(
            &self.inputs,
            &self.lineage,
            &self.isolation(),
            &self.calendar,
            &ResearchRules::baseline(),
        )
    }
}

#[test]
fn full_ancestor_closure_keeps_split_merge_restart_and_continuation_in_one_family() {
    let a = start("ancestor", 13, &[]);
    let b = node("left", 16, 1, EpisodeTransition::Split, &[&a], &[]);
    let c = node("right", 16, 1, EpisodeTransition::Split, &[&a], &[]);
    let d = node("merged", 17, 2, EpisodeTransition::Merged, &[&b, &c], &[]);
    let e = node("merged", 18, 3, EpisodeTransition::Continued, &[&d], &[]);
    let f = node("restart", 23, 6, EpisodeTransition::Restarted, &[&e], &[]);
    let fixture = Fixture::new(
        vec![
            a.clone(),
            b.clone(),
            c.clone(),
            d.clone(),
            e.clone(),
            f.clone(),
        ],
        &[&b, &c, &d, &e, &f],
    );
    let result = fixture.run().unwrap();
    assert_eq!(result.counts.registered_samples, 5);
    assert_eq!(result.counts.lineage_groups, 1);
    assert_eq!(result.counts.security_groups, 5); // Unmapped samples are retained, not equated to one security.
    assert_eq!(result.counts.combined_groups, 1);
    let family = result
        .groups
        .iter()
        .find(|g| matches!(g.evidence, ResearchDependencyEvidence::Lineage { .. }))
        .unwrap();
    let ResearchDependencyEvidence::Lineage { snapshot_ids } = &family.evidence else {
        unreachable!()
    };
    assert_eq!(snapshot_ids.len(), 6);
    assert!(snapshot_ids.contains(&a.snapshot_id)); // Ancestor need not itself be a registered trigger.
    assert_eq!(e.episode_id, d.episode_id);
    assert_ne!(f.episode_id, e.episode_id);
}

#[test]
fn ancestry_requires_every_parent_and_rejects_extra_future_duplicate_or_cross_context_nodes() {
    let a = start("ancestor", 13, &[]);
    let b = node("child", 16, 1, EpisodeTransition::Split, &[&a], &[]);
    let mut f = Fixture::new(vec![b.clone()], &[&b]);
    assert_eq!(
        f.run().unwrap_err().field,
        "research_lineage_missing_parent"
    );
    f.lineage = vec![a.clone(), b.clone(), start("unrelated", 17, &[])];
    assert_eq!(
        f.run().unwrap_err().field,
        "research_lineage_extra_snapshot"
    );
    f.lineage = vec![a.clone(), b.clone(), b.clone()];
    assert_eq!(f.run().unwrap_err().field, "research_lineage_duplicate");
    let future = start("future-parent", 17, &[]);
    let bad = node("child", 16, 1, EpisodeTransition::Split, &[&future], &[]);
    assert_eq!(
        Fixture::new(vec![future, bad.clone()], &[&bad])
            .run()
            .unwrap_err()
            .field,
        "research_lineage_parent_context"
    );
    for field in ["chain", "policy", "build"] {
        let mut ctx = context(16, 1);
        match field {
            "chain" => ctx.chain_id = "d".repeat(64),
            "policy" => ctx.policy_hash = "d".repeat(64),
            _ => ctx.build_fingerprint = "d".repeat(64),
        }
        let bad = EpisodeSnapshot::new(
            ctx,
            b.observation.clone(),
            b.transition,
            b.parents.clone(),
            &EpisodeRules::baseline(),
        )
        .unwrap();
        assert_eq!(
            Fixture::new(vec![a.clone(), bad.clone()], &[&bad])
                .run()
                .unwrap_err()
                .field,
            "research_lineage_parent_context"
        );
    }
    // Re-hashed direct-parent identity must still match the actual supplied parent.
    let mut parents = b.parents.clone();
    parents[0].episode_id = "e".repeat(64);
    let bad = EpisodeSnapshot::new(
        b.context.clone(),
        b.observation.clone(),
        b.transition,
        parents,
        &EpisodeRules::baseline(),
    )
    .unwrap();
    assert_eq!(
        Fixture::new(vec![a, bad.clone()], &[&bad])
            .run()
            .unwrap_err()
            .field,
        "research_lineage_parent_context"
    );
}

#[test]
fn security_incidence_retains_transitive_overlap_and_unmapped_singletons() {
    let a = start("a", 13, &["000001.SZ"]);
    let b = start("b", 19, &["000001.SZ", "000002.SZ"]);
    let c = start("c", 26, &["000002.SZ"]);
    let d = start("unmapped", 27, &[]);
    let result = Fixture::new(
        vec![a.clone(), b.clone(), c.clone(), d.clone()],
        &[&a, &b, &c, &d],
    )
    .run()
    .unwrap();
    assert_eq!(result.counts.lineage_groups, 4);
    assert_eq!(result.counts.security_groups, 2);
    let shared = result
        .groups
        .iter()
        .find(|g| {
            matches!(g.evidence, ResearchDependencyEvidence::Security { .. })
                && g.sample_indices.len() == 3
        })
        .unwrap();
    let ResearchDependencyEvidence::Security { incidences } = &shared.evidence else {
        unreachable!()
    };
    assert_eq!(incidences.len(), 2);
    for incidence in incidences {
        assert_eq!(incidence.sample_indices.len(), 2);
        let snapshots: Vec<_> = incidence
            .sample_indices
            .iter()
            .map(|&i| &result.samples[i].input.snapshot_id)
            .collect();
        assert!(snapshots.contains(&&b.snapshot_id));
    }
    // The fourth sample joins only through its same frozen time block, not a fake security.
    assert_eq!(result.counts.combined_groups, 1);
}

#[test]
fn time_blocks_use_frozen_calendar_anchor_and_do_not_move_when_samples_or_labels_change() {
    let a = start("a", 13, &[]);
    let b = start("b", 16, &[]);
    let c = start("c", 19, &[]);
    let mut f = Fixture::new(vec![a.clone(), b.clone(), c.clone()], &[&a, &b, &c]);
    let before = f.run().unwrap();
    assert_eq!(before.block_anchor, Some(at(12).date_naive()));
    assert_eq!(before.counts.time_blocks, 2);
    let block = before
        .groups
        .iter()
        .find_map(|g| match &g.evidence {
            ResearchDependencyEvidence::TimeBlock { blocks } => {
                blocks.iter().find(|b| b.first_session_index == 0)
            }
            _ => None,
        })
        .unwrap();
    assert_eq!(block.sample_indices.len(), 2);
    assert_eq!(block.first_session, at(12).date_naive());
    assert_eq!(block.last_session, at(18).date_naive());
    assert_eq!(block.session_count, 5);
    let feature_hashes: Vec<_> = f.lineage.iter().map(|s| content_hash(s).unwrap()).collect();
    f.intervals[0].label_hash = Some("b".repeat(64));
    f.intervals[0].actual_label_end = None;
    f.intervals[0].temporal_eligible = false;
    let after = f.run().unwrap();
    assert_eq!(before.groups, after.groups);
    assert_eq!(before.combined_groups, after.combined_groups);
    assert_ne!(before.content_hash, after.content_hash); // Qualification changed; grouping did not.
    assert_eq!(
        feature_hashes,
        f.lineage
            .iter()
            .map(|s| content_hash(s).unwrap())
            .collect::<Vec<_>>()
    );
    assert_eq!(
        before.samples.iter().map(|s| &s.input).collect::<Vec<_>>(),
        after.samples.iter().map(|s| &s.input).collect::<Vec<_>>()
    );
    f.inputs.reverse();
    f.lineage.reverse();
    f.intervals.reverse();
    assert_eq!(after.content_hash, f.run().unwrap().content_hash);
    let subset = Fixture::new(vec![b.clone(), c.clone()], &[&b, &c])
        .run()
        .unwrap();
    let endpoints = |r: &ResearchDependencyLedger| {
        r.groups
            .iter()
            .flat_map(|g| match &g.evidence {
                ResearchDependencyEvidence::TimeBlock { blocks } => blocks
                    .iter()
                    .map(|b| (b.first_session, b.last_session))
                    .collect::<Vec<_>>(),
                _ => vec![],
            })
            .collect::<std::collections::BTreeSet<_>>()
    };
    assert_eq!(endpoints(&before), endpoints(&subset));
}

#[test]
fn cross_stage_closed_interval_overlap_retains_all_axis_witnesses_without_future_feature_feedback()
{
    let a = start("ancestor", 13, &["000001.SZ"]);
    let b = node(
        "descendant",
        17,
        2,
        EpisodeTransition::Split,
        &[&a],
        &["000001.SZ"],
    );
    let mut f = Fixture::new(vec![a.clone(), b.clone()], &[&a, &b]);
    f.intervals[0].actual_label_end = Some(at(17));
    let isolation = f.isolation();
    let result = f.run().unwrap();
    let early = result
        .samples
        .iter()
        .find(|s| s.input.snapshot_id == a.snapshot_id)
        .unwrap();
    assert!(!early.partition_eligible);
    assert_eq!(early.cross_partition_overlaps.len(), 3);
    for witness in &early.cross_partition_overlaps {
        assert_eq!(witness.later_stage, ResearchStage::Tune);
        assert_eq!(witness.overlap_at, at(17));
        assert_eq!(
            result.samples[witness.later_sample_index].input.snapshot_id,
            b.snapshot_id
        );
    }
    assert_eq!(result.isolation_hash, isolation.content_hash);
    assert_eq!(isolation, f.isolation()); // Additional evidence does not replace original exclusion reasons.
    f.intervals[0].actual_label_end = Some(at(17) - Duration::microseconds(1));
    let before_boundary = f.run().unwrap();
    let early = before_boundary
        .samples
        .iter()
        .find(|s| s.input.snapshot_id == a.snapshot_id)
        .unwrap();
    assert!(early.cross_partition_overlaps.is_empty());
    assert!(early.partition_eligible);
    assert_eq!(before_boundary.counts.combined_groups, 1);
}

#[test]
fn full_inventory_binding_rejects_missing_samples_duplicate_roots_changed_clock_or_isolation() {
    let a = start("a", 13, &[]);
    let b = start("b", 16, &[]);
    let f = Fixture::new(vec![a.clone(), b.clone()], &[&a, &b]);
    let run = |inputs: &[ResearchDependencyInput], isolation: &ResearchIsolationLedger| {
        group_dependencies(
            inputs,
            &f.lineage,
            isolation,
            &f.calendar,
            &ResearchRules::baseline(),
        )
    };
    let mut changed = f.isolation();
    changed.samples.pop();
    assert_eq!(
        run(&f.inputs, &changed).unwrap_err().field,
        "research_dependency_isolation"
    );
    let mut changed = f.isolation();
    changed.samples[0].partition_eligible = false;
    assert_eq!(
        run(&f.inputs, &changed).unwrap_err().field,
        "research_dependency_isolation"
    );
    let mut inputs = f.inputs.clone();
    inputs[0].sample_id = "f".repeat(64);
    assert_eq!(
        run(&inputs, &f.isolation()).unwrap_err().field,
        "research_dependency_sample_coverage"
    );
    let mut inputs = f.inputs.clone();
    inputs[1].snapshot_id = inputs[0].snapshot_id.clone();
    assert_eq!(
        run(&inputs, &f.isolation()).unwrap_err().field,
        "research_dependency_sample_identity"
    );
    let mut changed = f;
    changed.intervals[0].trigger_at += Duration::seconds(1);
    changed.intervals[0].actual_label_end = Some(changed.intervals[0].trigger_at);
    assert_eq!(
        changed.run().unwrap_err().field,
        "research_dependency_trigger"
    );
    changed.intervals[0].trigger_at -= Duration::seconds(1);
    changed.intervals[0].actual_label_end = Some(changed.intervals[0].trigger_at);
    changed.intervals[0].population_member = false;
    assert_eq!(
        changed.run().unwrap_err().field,
        "research_dependency_trigger"
    );
}

#[test]
fn unknown_and_outside_population_samples_remain_in_groups_and_empty_counts_are_explicit() {
    let a = start("unknown", 13, &[]);
    let b = EpisodeSnapshot::new(
        context(16, 0),
        crate::domain::episode_contract::EpisodeObservation::new(
            ThemeOrigin::BusinessTarget {
                namespace: "synthetic".into(),
                target: "business".into(),
            },
            vec!["d".repeat(64)],
            vec![],
            0,
            crate::domain::record::Provenance::Synthetic,
        )
        .unwrap(),
        EpisodeTransition::Started,
        vec![],
        &EpisodeRules::baseline(),
    )
    .unwrap();
    let mut f = Fixture::new(vec![a.clone(), b.clone()], &[&a, &b]);
    f.intervals[0].actual_label_end = None;
    f.intervals[0].temporal_eligible = false;
    f.intervals[1].population_member = false;
    let result = f.run().unwrap();
    assert_eq!(result.samples.len(), 2);
    assert!(result.samples.iter().all(|s| !s.partition_eligible));
    assert!(
        result
            .counts
            .eligible_combined_groups
            .values()
            .all(|n| *n == 0)
    );
    assert_eq!(result.counts.eligible_combined_groups.len(), 4);
    let empty = Fixture::new(vec![], &[]).run().unwrap();
    assert_eq!(empty.counts.registered_samples, 0);
    assert_eq!(empty.counts.combined_groups, 0);
    assert!(empty.samples.is_empty());
    assert!(empty.groups.is_empty());
}

#[test]
fn dense_security_overlap_uses_linear_incidence_and_capacity_is_not_silently_truncated() {
    let nodes: Vec<_> = (0..512)
        .map(|i| start(&format!("dense-{i}"), 13, &["000001.SZ"]))
        .collect();
    let refs: Vec<_> = nodes.iter().collect();
    let mut f = Fixture::new(nodes.clone(), &refs);
    let result = f.run().unwrap();
    assert_eq!(result.counts.registered_samples, 512);
    assert_eq!(result.counts.security_groups, 1);
    let group = result
        .groups
        .iter()
        .find(|g| matches!(g.evidence, ResearchDependencyEvidence::Security { .. }))
        .unwrap();
    let ResearchDependencyEvidence::Security { incidences } = &group.evidence else {
        unreachable!()
    };
    assert_eq!(incidences.len(), 1);
    assert_eq!(incidences[0].sample_indices.len(), 512);
    assert!(
        result
            .samples
            .iter()
            .all(|s| s.cross_partition_overlaps.is_empty())
    );
    f.inputs = vec![f.inputs[0].clone(); ResearchRules::baseline().maximum_samples + 1];
    assert_eq!(f.run().unwrap_err().code, "capacity_exceeded");
}

#[test]
fn actual_information_interval_joins_time_blocks_even_without_shared_securities_or_lineage() {
    let a = start("long-window", 13, &[]);
    let b = start("next-block", 19, &[]);
    let mut f = Fixture::new(vec![a.clone(), b.clone()], &[&a, &b]);
    f.intervals[0].actual_label_end = Some(at(20));
    f.intervals[0].temporal_eligible = false;
    let result = f.run().unwrap();
    assert_eq!(result.counts.lineage_groups, 2);
    assert_eq!(result.counts.security_groups, 2);
    assert_eq!(result.counts.combined_groups, 1);
    let early = result
        .samples
        .iter()
        .find(|s| s.input.snapshot_id == a.snapshot_id)
        .unwrap();
    assert_eq!(early.cross_partition_overlaps.len(), 1);
    assert_eq!(
        early.cross_partition_overlaps[0].kind,
        ResearchDependencyKind::TimeBlock
    );
    assert_eq!(early.cross_partition_overlaps[0].overlap_at, at(19));
}

#[test]
fn information_interval_requires_calendar_coverage_and_final_short_block_is_explicit() {
    let a = start("last-block", 27, &[]);
    let mut f = Fixture::new(vec![a.clone()], &[&a]);
    f.calendar.to = at(28).date_naive();
    f.calendar.days.retain(|d, _| *d < f.calendar.to);
    f.calendar.source_content_hash = content_hash(&f.calendar.days).unwrap();
    let result = f.run().unwrap();
    let block = result
        .groups
        .iter()
        .find_map(|g| match &g.evidence {
            ResearchDependencyEvidence::TimeBlock { blocks } => blocks.first(),
            _ => None,
        })
        .unwrap();
    assert_eq!(block.session_count, 2);
    assert_eq!(block.first_session, at(26).date_naive());
    assert_eq!(block.last_session, at(27).date_naive());
    f.intervals[0].actual_label_end = Some(at(30));
    assert_eq!(f.run().unwrap_err().code, "capability_missing");
    assert_eq!(
        f.run().unwrap_err().field,
        "research_dependency_interval_calendar"
    );
}
