//! Dependence evidence for isolation/statistics, never an input to historical features.
use super::{
    episode_contract::EpisodeSnapshot,
    error::{DomainError, Result},
    market_rules::CalendarSnapshot,
    policy::content_hash,
    research_candidates::ResearchCandidate,
    research_isolation::{ResearchIsolationLedger, isolate_samples},
    research_lineage::{Components, capacity, conflict, validate_lineage},
    research_partitions::ResearchStage,
    research_rules::ResearchRules,
    state_inputs::bounded_encoding,
    theme_evidence::ThemeOrigin,
};
use chrono::{DateTime, NaiveDate, Utc};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ResearchDependencyInput {
    pub sample_id: String,
    pub snapshot_id: String,
}
impl ResearchDependencyInput {
    pub fn from_candidate(candidate: &ResearchCandidate) -> Self {
        Self {
            sample_id: candidate.sample_id.clone(),
            snapshot_id: candidate.snapshot.snapshot_id.clone(),
        }
    }
}

/// Source freezing needs the exact ancestor proof before labels or partitions exist.
pub fn validate_dependency_lineage(
    samples: &[ResearchDependencyInput],
    snapshots: &[EpisodeSnapshot],
    rules: &ResearchRules,
) -> Result<()> {
    validate_lineage(samples, snapshots, rules).map(|_| ())
}
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ResearchDependencyKind {
    Lineage,
    Security,
    TimeBlock,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ResearchSecurityIncidence {
    pub security: String,
    /// Indices in the complete, sample-id-sorted output ledger, not pairwise edges.
    pub sample_indices: Vec<usize>,
}
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ResearchTimeBlockIncidence {
    pub first_session_index: usize,
    pub first_session: NaiveDate,
    pub last_session: NaiveDate,
    /// Explicit size, including a possible shorter final frozen-calendar block.
    pub session_count: usize,
    pub sample_indices: Vec<usize>,
}
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub enum ResearchDependencyEvidence {
    Lineage {
        snapshot_ids: Vec<String>,
    },
    Security {
        incidences: Vec<ResearchSecurityIncidence>,
    },
    TimeBlock {
        blocks: Vec<ResearchTimeBlockIncidence>,
    },
}
impl ResearchDependencyEvidence {
    pub fn kind(&self) -> ResearchDependencyKind {
        match self {
            Self::Lineage { .. } => ResearchDependencyKind::Lineage,
            Self::Security { .. } => ResearchDependencyKind::Security,
            Self::TimeBlock { .. } => ResearchDependencyKind::TimeBlock,
        }
    }
}
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ResearchDependencyGroup {
    pub group_id: String,
    pub evidence: ResearchDependencyEvidence,
    pub sample_indices: Vec<usize>,
}
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ResearchDependencyOverlap {
    pub kind: ResearchDependencyKind,
    pub group_id: String,
    pub later_stage: ResearchStage,
    pub later_sample_index: usize,
    pub overlap_at: DateTime<Utc>,
}
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ResearchDependencySample {
    pub input: ResearchDependencyInput,
    /// One group in each axis; unmapped securities retain a singleton group.
    pub groups: BTreeMap<ResearchDependencyKind, String>,
    pub combined_group_id: String,
    pub partition_eligible: bool,
    /// Earliest deterministic witness for each axis/later stage, not all O(N²) pairs.
    pub cross_partition_overlaps: Vec<ResearchDependencyOverlap>,
}
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ResearchCombinedGroup {
    pub group_id: String,
    pub sample_indices: Vec<usize>,
}
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ResearchDependencyCounts {
    pub registered_samples: usize,
    pub lineage_groups: usize,
    pub security_groups: usize,
    pub time_blocks: usize,
    pub time_groups: usize,
    /// Conservative connected groups, not proof of statistical independence.
    pub combined_groups: usize,
    pub eligible_combined_groups: BTreeMap<ResearchStage, usize>,
}
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ResearchDependencyLedger {
    pub rule_hash: String,
    pub isolation_hash: String,
    pub calendar_hash: String,
    pub block_anchor: Option<NaiveDate>,
    pub time_block_sessions: usize,
    pub samples: Vec<ResearchDependencySample>,
    pub groups: Vec<ResearchDependencyGroup>,
    pub combined_groups: Vec<ResearchCombinedGroup>,
    pub counts: ResearchDependencyCounts,
    pub content_hash: String,
}

/// The freeze adapter verifies each input against its complete candidate ledger.
/// This validates full snapshot ancestry and exact isolation/sample coverage.
pub fn group_dependencies(
    inputs: &[ResearchDependencyInput],
    lineage: &[EpisodeSnapshot],
    isolation: &ResearchIsolationLedger,
    calendar: &CalendarSnapshot,
    rules: &ResearchRules,
) -> Result<ResearchDependencyLedger> {
    rules.validate()?;
    if isolation.samples.len() > rules.maximum_samples
        || inputs.len() > rules.maximum_samples
        || lineage.len() > rules.maximum_lineage_snapshots
    {
        return Err(capacity("research_dependency_isolation_count"));
    }
    bounded_encoding(&(inputs, lineage, isolation), rules.maximum_frozen_bytes)
        .map_err(|_| capacity("research_dependency_input_bytes"))?;
    let (nodes, mut families) = validate_lineage(inputs, lineage, rules)?;
    let intervals: Vec<_> = isolation
        .samples
        .iter()
        .map(|s| s.interval.clone())
        .collect();
    if &isolate_samples(
        &isolation.partitions,
        &isolation.policy,
        calendar,
        &intervals,
        rules,
    )? != isolation
    {
        return Err(conflict("research_dependency_isolation"));
    }
    let mut sorted: Vec<_> = inputs.iter().collect();
    sorted.sort_by_key(|s| &s.sample_id);
    let isolated: BTreeMap<_, _> = isolation
        .samples
        .iter()
        .map(|s| (s.interval.sample_id.as_str(), s))
        .collect();
    if isolated.len() != sorted.len() {
        return Err(conflict("research_dependency_sample_coverage"));
    }
    let node_index: BTreeMap<_, _> = nodes
        .iter()
        .enumerate()
        .map(|(i, n)| (n.snapshot_id.as_str(), i))
        .collect();
    let mut observations = Vec::with_capacity(sorted.len());
    let mut rows = Vec::with_capacity(sorted.len());
    for sample in &sorted {
        let row = isolated
            .get(sample.sample_id.as_str())
            .ok_or_else(|| conflict("research_dependency_sample_coverage"))?;
        let node = nodes[node_index[sample.snapshot_id.as_str()]];
        if row.interval.trigger_at != node.context.as_of
            || row.interval.population_member
                == matches!(node.observation.origin, ThemeOrigin::BusinessTarget { .. })
        {
            return Err(conflict("research_dependency_trigger"));
        }
        rows.push(*row);
        observations.push(node);
    }
    let days = calendar.trading_days()?;
    let session_indices: BTreeMap<_, _> = days.iter().enumerate().map(|(i, d)| (*d, i)).collect();
    let block_size = isolation.policy.time_block_sessions;
    let mut family_samples = BTreeMap::<usize, Vec<usize>>::new();
    let mut family_nodes = BTreeMap::<usize, Vec<String>>::new();
    for (i, n) in nodes.iter().enumerate() {
        family_nodes
            .entry(families.root(i))
            .or_default()
            .push(n.snapshot_id.clone());
    }
    let mut securities = BTreeMap::<&str, Vec<usize>>::new();
    let mut security_components = Components::new(sorted.len());
    let mut blocks = BTreeMap::<usize, Vec<usize>>::new();
    let mut time_components = Components::new(sorted.len());
    let mut time_references = 0usize;
    for (i, node) in observations.iter().enumerate() {
        family_samples
            .entry(families.root(node_index[node.snapshot_id.as_str()]))
            .or_default()
            .push(i);
        for security in &node.observation.members {
            let incidence = securities.entry(security.as_str()).or_default();
            if let Some(first) = incidence.first() {
                security_components.join(*first, i);
            }
            incidence.push(i);
        }
        let session = *session_indices
            .get(&node.context.session_date)
            .ok_or_else(|| conflict("research_dependency_calendar"))?;
        let end_session = if let Some(end) = rows[i].interval.actual_label_end {
            let date = end.with_timezone(&chrono_tz::Asia::Shanghai).date_naive();
            if date < calendar.from || date >= calendar.to {
                return Err(DomainError::new(
                    "capability_missing",
                    "research_dependency_interval_calendar",
                    "complete actual information interval must fit the frozen calendar",
                ));
            }
            days.partition_point(|d| *d <= date) - 1
        } else {
            // Unknown endpoints remain ineligible; never invent their future span.
            session
        };
        time_references += end_session / block_size - session / block_size + 1;
        if time_references > rules.maximum_time_block_references {
            return Err(capacity("research_time_block_references"));
        }
        for block in session / block_size..=end_session / block_size {
            let incidence = blocks.entry(block).or_default();
            if let Some(first) = incidence.first() {
                time_components.join(*first, i);
            }
            incidence.push(i);
        }
    }
    let mut groups = Vec::new();
    let mut add_group = |evidence, indices: Vec<usize>| -> Result<()> {
        let identities: Vec<_> = indices.iter().map(|i| sorted[*i]).collect();
        let group_id = content_hash(&(
            "research-dependency-group-v1",
            &evidence,
            &identities,
            &isolation.calendar_hash,
        ))?;
        groups.push(ResearchDependencyGroup {
            group_id,
            evidence,
            sample_indices: indices,
        });
        Ok(())
    };
    for (root, indices) in family_samples {
        add_group(
            ResearchDependencyEvidence::Lineage {
                snapshot_ids: family_nodes.remove(&root).unwrap(),
            },
            indices,
        )?;
    }
    let mut security_evidence = BTreeMap::<usize, Vec<ResearchSecurityIncidence>>::new();
    for (security, indices) in securities {
        security_evidence
            .entry(security_components.root(indices[0]))
            .or_default()
            .push(ResearchSecurityIncidence {
                security: security.into(),
                sample_indices: indices,
            });
    }
    for indices in security_components.groups() {
        let root = security_components.root(indices[0]);
        add_group(
            ResearchDependencyEvidence::Security {
                incidences: security_evidence.remove(&root).unwrap_or_default(),
            },
            indices,
        )?;
    }
    let time_blocks = blocks.len();
    let mut time_evidence = BTreeMap::<usize, Vec<ResearchTimeBlockIncidence>>::new();
    for (block, indices) in blocks {
        let first = block * block_size;
        let last = (first + block_size).min(days.len()) - 1;
        time_evidence
            .entry(time_components.root(indices[0]))
            .or_default()
            .push(ResearchTimeBlockIncidence {
                first_session_index: first,
                first_session: days[first],
                last_session: days[last],
                session_count: last - first + 1,
                sample_indices: indices,
            });
    }
    for indices in time_components.groups() {
        let root = time_components.root(indices[0]);
        add_group(
            ResearchDependencyEvidence::TimeBlock {
                blocks: time_evidence.remove(&root).unwrap(),
            },
            indices,
        )?;
    }
    groups.sort_by(|a, b| (a.evidence.kind(), &a.group_id).cmp(&(b.evidence.kind(), &b.group_id)));
    let mut samples: Vec<_> = sorted
        .iter()
        .zip(&rows)
        .map(|(input, row)| ResearchDependencySample {
            input: (*input).clone(),
            groups: BTreeMap::new(),
            combined_group_id: String::new(),
            partition_eligible: row.partition_eligible,
            cross_partition_overlaps: Vec::new(),
        })
        .collect();
    let mut combined = Components::new(sorted.len());
    for group in &groups {
        let mut first_by_stage = BTreeMap::<ResearchStage, usize>::new();
        for &i in &group.sample_indices {
            combined.join(group.sample_indices[0], i);
            samples[i]
                .groups
                .insert(group.evidence.kind(), group.group_id.clone());
            if let Some(stage) = rows[i].stage {
                let first = first_by_stage.entry(stage).or_insert(i);
                if (rows[i].interval.trigger_at, &sorted[i].sample_id)
                    < (rows[*first].interval.trigger_at, &sorted[*first].sample_id)
                {
                    *first = i;
                }
            }
        }
        for &i in &group.sample_indices {
            let (Some(stage), Some(end)) = (rows[i].stage, rows[i].interval.actual_label_end)
            else {
                continue;
            };
            for (&later_stage, &later) in first_by_stage.iter().filter(|(s, _)| **s > stage) {
                if rows[later].interval.trigger_at <= end {
                    samples[i].partition_eligible = false;
                    samples[i]
                        .cross_partition_overlaps
                        .push(ResearchDependencyOverlap {
                            kind: group.evidence.kind(),
                            group_id: group.group_id.clone(),
                            later_stage,
                            later_sample_index: later,
                            overlap_at: rows[later].interval.trigger_at,
                        });
                }
            }
        }
    }
    let mut combined_groups = Vec::new();
    let mut eligible: BTreeMap<_, usize> = ResearchStage::ALL.into_iter().map(|s| (s, 0)).collect();
    for indices in combined.groups() {
        let identities: Vec<_> = indices.iter().map(|i| sorted[*i]).collect();
        let group_id = content_hash(&("research-combined-dependency-v1", identities))?;
        for &i in &indices {
            samples[i].combined_group_id.clone_from(&group_id);
        }
        for stage in ResearchStage::ALL {
            if indices
                .iter()
                .any(|&i| rows[i].stage == Some(stage) && samples[i].partition_eligible)
            {
                *eligible.get_mut(&stage).unwrap() += 1;
            }
        }
        combined_groups.push(ResearchCombinedGroup {
            group_id,
            sample_indices: indices,
        });
    }
    combined_groups.sort_by(|a, b| a.group_id.cmp(&b.group_id));
    let count = |kind| groups.iter().filter(|g| g.evidence.kind() == kind).count();
    let counts = ResearchDependencyCounts {
        registered_samples: samples.len(),
        lineage_groups: count(ResearchDependencyKind::Lineage),
        security_groups: count(ResearchDependencyKind::Security),
        time_blocks,
        time_groups: count(ResearchDependencyKind::TimeBlock),
        combined_groups: combined_groups.len(),
        eligible_combined_groups: eligible,
    };
    let mut ledger = ResearchDependencyLedger {
        rule_hash: rules.content_hash()?,
        isolation_hash: isolation.content_hash.clone(),
        calendar_hash: isolation.calendar_hash.clone(),
        block_anchor: days.first().copied(),
        time_block_sessions: block_size,
        samples,
        groups,
        combined_groups,
        counts,
        content_hash: String::new(),
    };
    bounded_encoding(&ledger, rules.maximum_frozen_bytes)
        .map_err(|_| capacity("research_dependency_output_bytes"))?;
    ledger.content_hash = content_hash(&("research-dependencies-v1", &ledger))?;
    Ok(ledger)
}

#[cfg(test)]
#[path = "research_dependency_tests.rs"]
mod tests;
