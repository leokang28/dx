//! Synthetic original grouping computations; physical authority is exercised by existing PG tests.
use super::*;
use crate::{
    application::research_lineage::{ResearchLineageSource, ResearchSnapshotReference},
    domain::{
        episode_contract::{
            EpisodeMatchEvidence, EpisodeParent, EpisodeRules, EpisodeSnapshot, EpisodeTransition,
            tests::{context, observation},
        },
        research_dependencies::{ResearchDependencyInput, group_dependencies},
        research_isolation::{ResearchInformationInterval, isolate_samples},
        research_partitions::ResearchStage,
        research_request::{ResearchIsolation, ResearchPartition, ResearchPartitions},
        research_rules::ResearchRules,
        theme_evidence::ThemeOrigin,
    },
};
use chrono::{DateTime, Datelike, Duration, NaiveDate, Utc};
use std::sync::atomic::{AtomicUsize, Ordering};
use uuid::Uuid;

fn at(day: u32) -> DateTime<Utc> {
    format!("2026-11-{day:02}T08:00:00Z").parse().unwrap()
}
fn snapshot(
    name: &str,
    day: u32,
    members: &[&str],
    parent: Option<&EpisodeSnapshot>,
) -> EpisodeSnapshot {
    let mut ctx = context(day, u32::from(parent.is_some()));
    ctx.chain_id = parent
        .map(|p| p.context.chain_id.clone())
        .unwrap_or_else(|| content_hash(&name).unwrap());
    let mut obs = observation(name, members);
    if name == "outside" {
        obs.origin = ThemeOrigin::BusinessTarget {
            namespace: "synthetic".into(),
            target: "outside".into(),
        };
    }
    EpisodeSnapshot::new(
        ctx,
        obs,
        if parent.is_some() {
            EpisodeTransition::Continued
        } else {
            EpisodeTransition::Started
        },
        parent
            .into_iter()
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

struct Fixture {
    positions: Vec<ResearchSamplePosition>,
    isolated: Vec<ResearchIsolatedSample>,
    dependencies: ResearchDependencyLedger,
    lineage: ResearchLineageInventory,
    calendar: CalendarSnapshot,
}
impl Fixture {
    fn new(empty: bool) -> Self {
        let ancestor = snapshot("a", 12, &["000001.SZ"], None);
        let registered = if empty {
            vec![]
        } else {
            vec![
                snapshot("outside", 12, &[], None),
                snapshot("a", 13, &["000001.SZ"], Some(&ancestor)),
                snapshot("b", 18, &["000002.SZ"], None),
                snapshot("c", 23, &["000003.SZ"], None),
                snapshot("unknown", 25, &["000004.SZ"], None),
                snapshot("tail", 30, &["000005.SZ"], None),
            ]
        };
        let from = at(12).date_naive();
        let to = NaiveDate::from_ymd_opt(2026, 12, 2).unwrap();
        let days = (0..(to - from).num_days())
            .map(|i| {
                let d = from + Duration::days(i);
                (d, d.weekday().number_from_monday() <= 5)
            })
            .collect();
        let calendar = CalendarSnapshot {
            version: "synthetic-projection".into(),
            source: "synthetic".into(),
            observed_at: at(12),
            from,
            to,
            source_content_hash: content_hash(&days).unwrap(),
            days,
        };
        let part = |a, b| ResearchPartition {
            start: at(a),
            end: at(b),
            label_read_as_of: at(b),
        };
        let parts = ResearchPartitions {
            train: part(13, 17),
            tune: part(17, 20),
            calibration: part(20, 25),
            test: part(25, 30),
        };
        let inputs: Vec<_> = registered
            .iter()
            .map(|s| ResearchDependencyInput {
                sample_id: content_hash(&("synthetic", &s.snapshot_id)).unwrap(),
                snapshot_id: s.snapshot_id.clone(),
            })
            .collect();
        let intervals: Vec<_> = inputs
            .iter()
            .zip(&registered)
            .map(|(input, s)| {
                let stage = parts.stage_at(s.context.as_of).unwrap();
                ResearchInformationInterval {
                    sample_id: input.sample_id.clone(),
                    trigger_at: s.context.as_of,
                    population_member: !matches!(
                        s.observation.origin,
                        ThemeOrigin::BusinessTarget { .. }
                    ),
                    label_hash: stage.map(|_| "a".repeat(64)),
                    label_read_as_of: stage.map(|p| parts.partition(p).label_read_as_of),
                    actual_label_end: stage
                        .filter(|_| s.context.session_date.day() != 25)
                        .map(|_| s.context.as_of),
                    temporal_eligible: stage.is_some() && s.context.session_date.day() != 25,
                }
            })
            .collect();
        let isolation = isolate_samples(
            &parts,
            &ResearchIsolation {
                embargo_sessions: 0,
                time_block_sessions: 5,
            },
            &calendar,
            &intervals,
            &ResearchRules::baseline(),
        )
        .unwrap();
        let mut snapshots = registered.clone();
        if !empty {
            snapshots.push(ancestor.clone());
        }
        snapshots.sort_by(|a, b| a.snapshot_id.cmp(&b.snapshot_id));
        let dependencies = group_dependencies(
            &inputs,
            &snapshots,
            &isolation,
            &calendar,
            &ResearchRules::baseline(),
        )
        .unwrap();
        let mut sources: Vec<_> = snapshots
            .iter()
            .enumerate()
            .map(|(i, s)| ResearchLineageSource {
                reference: ResearchSnapshotReference {
                    run_id: Uuid::from_u128(i as u128 + 1),
                    snapshot_id: s.snapshot_id.clone(),
                },
                run_hash: content_hash(&("synthetic-run", i)).unwrap(),
                snapshot_hash: content_hash(s).unwrap(),
                parents: vec![],
            })
            .collect();
        if !empty {
            let mut alias = sources
                .iter()
                .find(|s| s.reference.snapshot_id == ancestor.snapshot_id)
                .unwrap()
                .clone();
            alias.reference.run_id = Uuid::from_u128(100);
            sources.push(alias);
        }
        let positions = dependencies
            .samples
            .iter()
            .map(|s| ResearchSamplePosition {
                sample_id: s.input.sample_id.clone(),
                sample_hash: content_hash(&("synthetic-row", &s.input.sample_id)).unwrap(),
                day: 0,
                candidate: 0,
                outcome: 0,
                partition: 0,
                isolation: isolation
                    .samples
                    .iter()
                    .position(|i| i.interval.sample_id == s.input.sample_id)
                    .unwrap(),
            })
            .collect();
        Self {
            positions,
            isolated: isolation.samples,
            dependencies,
            lineage: ResearchLineageInventory {
                snapshots,
                sources,
                content_hash: "0".repeat(64),
            },
            calendar,
        }
    }
    fn input(&self) -> Input<'_> {
        Input {
            positions: &self.positions,
            isolated: &self.isolated,
            dependencies: &self.dependencies,
            lineage: &self.lineage,
            calendar: &self.calendar,
        }
    }
    fn hash(&self) -> String {
        content_hash(&(
            &self.positions,
            &self.isolated,
            &self.dependencies,
            &self.lineage,
            &self.calendar,
        ))
        .unwrap()
    }
}

#[test]
fn projection_keeps_all_stages_excluded_unknown_rows_and_indivisible_original_groups() {
    let f = Fixture::new(false);
    let before = f.hash();
    let facts = project(&f.input(), &|| Ok(())).unwrap();
    assert_eq!(facts.rows.len(), 6);
    assert_eq!(facts.groups.len(), 3);
    for stage in ResearchStage::ALL {
        assert!(facts.rows.iter().any(|r| r.isolation.stage == Some(stage)));
    }
    assert_eq!(
        facts
            .rows
            .iter()
            .filter(|r| r.isolation.stage.is_none())
            .count(),
        2
    );
    assert_eq!(
        facts
            .rows
            .iter()
            .filter(|r| !r.isolation.interval.population_member)
            .count(),
        1
    );
    assert_eq!(
        facts
            .rows
            .iter()
            .filter(|r| r.isolation.interval.actual_label_end.is_none())
            .count(),
        3
    );
    let mut sizes: Vec<_> = facts
        .groups
        .iter()
        .map(|g| g.sample_indices.len())
        .collect();
    sizes.sort();
    assert_eq!(sizes, [1, 2, 3]);
    for (i, row) in facts.rows.iter().enumerate() {
        assert_eq!(row.sample_id, f.positions[i].sample_id);
        assert_eq!(row.sample_hash, f.positions[i].sample_hash);
        assert_eq!(row.isolation, f.isolated[f.positions[i].isolation]);
        assert_eq!(
            row.dependency_eligible,
            f.dependencies.samples[i].partition_eligible
        );
        assert_eq!(
            row.cross_partition_overlaps,
            f.dependencies.samples[i].cross_partition_overlaps
        );
        assert_eq!(
            facts.groups[row.combined_group].original_group_id,
            f.dependencies.samples[i].combined_group_id
        );
    }
    for (i, group) in facts.groups.iter().enumerate() {
        assert_eq!(
            group.sample_indices,
            f.dependencies.combined_groups[i].sample_indices
        );
    }
    assert_eq!(f.hash(), before);
}

#[test]
fn projection_uses_real_dates_including_short_final_block_and_keeps_all_aliases() {
    let f = Fixture::new(false);
    let facts = project(&f.input(), &|| Ok(())).unwrap();
    let tail = facts
        .rows
        .iter()
        .find(|r| r.session_date.day() == 30)
        .unwrap();
    let dates = vec![
        at(26).date_naive(),
        at(27).date_naive(),
        at(30).date_naive(),
        NaiveDate::from_ymd_opt(2026, 12, 1).unwrap(),
    ];
    assert_eq!(facts.groups[tail.combined_group].sessions, dates);
    assert!(
        facts
            .groups
            .iter()
            .flat_map(|g| &g.sessions)
            .all(|d| d.weekday().number_from_monday() <= 5)
    );
    assert_eq!(
        facts
            .groups
            .iter()
            .map(|g| g.ancestor_snapshot_ids.len())
            .sum::<usize>(),
        7
    );
    assert_eq!(facts.aliases.len(), 8);
    assert_eq!(
        facts
            .aliases
            .iter()
            .filter(|a| a.run_id == Uuid::from_u128(100))
            .count(),
        1
    );
    for group in &facts.groups {
        let expected: BTreeSet<_> = group
            .sample_indices
            .iter()
            .flat_map(|i| {
                f.lineage
                    .snapshots
                    .iter()
                    .find(|s| s.snapshot_id == facts.rows[*i].snapshot_id)
                    .unwrap()
                    .observation
                    .members
                    .clone()
            })
            .collect();
        assert_eq!(group.securities, expected.into_iter().collect::<Vec<_>>());
    }
}

#[test]
fn daily_identity_ignores_run_clock_and_evidence_ids_but_keeps_economic_observation() {
    let original = snapshot("same", 18, &["000001.SZ"], None);
    let expected = content_hash(&(
        "validation-daily-observation-v1",
        original.context.session_date,
        &original.observation.origin,
        &original.observation.members,
    ))
    .unwrap();
    assert_eq!(daily_observation_identity(&original).unwrap(), expected);
    let mut ctx = original.context.clone();
    ctx.source_run_id = Uuid::from_u128(999);
    ctx.input_manifest_id = Uuid::from_u128(9999);
    ctx.as_of += Duration::minutes(30);
    ctx.build_fingerprint = "e".repeat(64);
    let mut obs = original.observation.clone();
    obs.source_observation_ids = vec!["d".repeat(64)];
    let rerun = EpisodeSnapshot::new(
        ctx,
        obs,
        EpisodeTransition::Started,
        vec![],
        &EpisodeRules::baseline(),
    )
    .unwrap();
    assert_ne!(rerun.snapshot_id, original.snapshot_id);
    assert_eq!(daily_observation_identity(&rerun).unwrap(), expected);
    for different in [
        snapshot("same", 19, &["000001.SZ"], None),
        snapshot("other", 18, &["000001.SZ"], None),
        snapshot("same", 18, &["000002.SZ"], None),
    ] {
        assert_ne!(daily_observation_identity(&different).unwrap(), expected);
    }
    let mut invalid = original;
    invalid
        .observation
        .members
        .push(invalid.observation.members[0].clone());
    assert!(daily_observation_identity(&invalid).is_err());
}

#[test]
fn projection_rejects_lost_members_axes_ancestors_aliases_and_inconsistent_block_dates() {
    for case in 0..6 {
        let mut f = Fixture::new(false);
        match case {
            0 => {
                f.dependencies.combined_groups[0].sample_indices.pop();
            }
            1 => {
                f.dependencies.groups.pop();
            }
            2 => {
                f.lineage.snapshots.pop();
            }
            3 => {
                f.lineage.sources.clear();
            }
            4 => {
                let group = f
                    .dependencies
                    .groups
                    .iter_mut()
                    .find(|g| matches!(g.evidence, ResearchDependencyEvidence::TimeBlock { .. }))
                    .unwrap();
                if let ResearchDependencyEvidence::TimeBlock { blocks } = &mut group.evidence {
                    blocks[0].session_count += 1;
                }
            }
            _ => {
                f.positions[0].isolation = usize::MAX;
            }
        }
        assert_eq!(
            project(&f.input(), &|| Ok(())).unwrap_err().code(),
            "context_conflict",
            "case {case}"
        );
    }
}

#[test]
fn projection_has_shared_admission_before_allocation_and_cancel_never_changes_inputs() {
    let f = Fixture::new(false);
    let before = f.hash();
    let input = f.input();
    let maximum = ValidationRules::baseline().maximum_frozen_bytes;
    let upper = admission(&input, 0, 0, &|| Ok(())).unwrap();
    let boundary = maximum - upper * 3 - SCRATCH;
    assert_eq!(admission(&input, boundary, 0, &|| Ok(())).unwrap(), upper);
    assert_eq!(
        admission(&input, boundary, 1, &|| Ok(()))
            .unwrap_err()
            .code(),
        "capacity_exceeded"
    );
    assert!(admission(&input, 0, usize::MAX, &|| Ok(())).is_err());
    let calls = AtomicUsize::new(0);
    let facts = project(&input, &|| {
        calls.fetch_add(1, Ordering::SeqCst);
        Ok(())
    })
    .unwrap();
    assert!(size(&facts, maximum).unwrap() < upper);
    let count = calls.load(Ordering::SeqCst);
    for fail_at in [0, count / 2, count - 1] {
        calls.store(0, Ordering::SeqCst);
        assert_eq!(
            project(
                &input,
                &|| if calls.fetch_add(1, Ordering::SeqCst) == fail_at {
                    Err(crate::domain::error::DomainError::new(
                        "cancelled",
                        "synthetic",
                        "cancelled",
                    )
                    .into())
                } else {
                    Ok(())
                }
            )
            .unwrap_err()
            .code(),
            "cancelled"
        );
        assert_eq!(f.hash(), before);
    }
    assert_eq!(
        content_hash(&project(&input, &|| Ok(())).unwrap()).unwrap(),
        content_hash(&facts).unwrap()
    );
}

#[test]
fn empty_projection_keeps_actual_calendar_and_original_zero_counts() {
    let f = Fixture::new(true);
    let facts = project(&f.input(), &|| Ok(())).unwrap();
    assert!(facts.rows.is_empty() && facts.groups.is_empty() && facts.aliases.is_empty());
    assert_eq!(facts.original_counts, f.dependencies.counts);
    assert_eq!(
        content_hash(&facts.calendar).unwrap(),
        content_hash(&f.calendar).unwrap()
    );
    assert!(!facts.calendar.days.is_empty());
}

#[test]
fn fact_projection_is_independent_of_axis_and_alias_traversal_order() {
    let mut f = Fixture::new(false);
    let original = project(&f.input(), &|| Ok(())).unwrap();
    f.dependencies.groups.reverse();
    f.lineage.sources.reverse();
    let reversed = project(&f.input(), &|| Ok(())).unwrap();
    assert_eq!(
        content_hash(&original).unwrap(),
        content_hash(&reversed).unwrap()
    );
}
