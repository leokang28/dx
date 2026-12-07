//! Frozen trigger membership. Labels, detector choices and query clocks cannot move samples.
use super::{
    episode_contract::digest,
    error::{DomainError, Result},
    policy::content_hash,
    research_request::{ResearchPartition, ResearchPartitions},
    research_rules::ResearchRules,
    state_inputs::bounded_encoding,
    time::validate_timestamp,
};
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use std::collections::BTreeSet;

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ResearchStage {
    Train,
    Tune,
    Calibration,
    Test,
}

impl ResearchStage {
    pub const ALL: [Self; 4] = [Self::Train, Self::Tune, Self::Calibration, Self::Test];
}

impl ResearchPartitions {
    pub fn partition(&self, stage: ResearchStage) -> &ResearchPartition {
        match stage {
            ResearchStage::Train => &self.train,
            ResearchStage::Tune => &self.tune,
            ResearchStage::Calibration => &self.calibration,
            ResearchStage::Test => &self.test,
        }
    }

    pub fn stage_at(&self, trigger_at: DateTime<Utc>) -> Result<Option<ResearchStage>> {
        self.validate()?;
        validate_timestamp(trigger_at, "research_trigger_at")?;
        Ok(ResearchStage::ALL.into_iter().find(|stage| {
            let part = self.partition(*stage);
            part.start <= trigger_at && trigger_at < part.end
        }))
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ResearchTrigger {
    pub sample_id: String,
    pub trigger_at: DateTime<Utc>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub enum ResearchPartitionMembership {
    Assigned {
        stage: ResearchStage,
        label_read_as_of: DateTime<Utc>,
    },
    OutsideRegisteredIntervals {},
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ResearchPartitionAssignment {
    pub trigger: ResearchTrigger,
    pub membership: ResearchPartitionMembership,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ResearchPartitionCount {
    pub stage: ResearchStage,
    /// All registered source rows, before population, label and isolation exclusions.
    pub registered_samples: usize,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ResearchPartitionLedger {
    pub partitions: ResearchPartitions,
    pub rule_hash: String,
    pub assignments: Vec<ResearchPartitionAssignment>,
    /// Always four entries, including empty stages, in chronological stage order.
    pub counts: Vec<ResearchPartitionCount>,
    pub outside_registered_intervals: usize,
    pub content_hash: String,
}

/// This accepts the complete registered source ledger, not a successful-label subset.
/// Source completeness is established by candidate registration and the freeze layer.
pub fn partition_samples(
    partitions: &ResearchPartitions,
    triggers: &[ResearchTrigger],
    rules: &ResearchRules,
) -> Result<ResearchPartitionLedger> {
    rules.validate()?;
    partitions.validate()?;
    if triggers.len() > rules.maximum_samples
        || bounded_encoding(&triggers, rules.maximum_frozen_bytes).is_err()
    {
        return Err(DomainError::new(
            "capacity_exceeded",
            "research_partition_triggers",
            "complete trigger ledger exceeds its registered budget",
        ));
    }
    let mut ids = BTreeSet::new();
    let mut counts = ResearchStage::ALL
        .into_iter()
        .map(|stage| ResearchPartitionCount {
            stage,
            registered_samples: 0,
        })
        .collect::<Vec<_>>();
    let mut assignments = Vec::with_capacity(triggers.len());
    let mut outside = 0;
    for trigger in triggers {
        if !digest(&trigger.sample_id) || !ids.insert(&trigger.sample_id) {
            return Err(DomainError::invalid(
                "research_partition_sample_id",
                "distinct stable registered sample identities required",
            ));
        }
        let membership = match partitions.stage_at(trigger.trigger_at)? {
            Some(stage) => {
                counts
                    .iter_mut()
                    .find(|count| count.stage == stage)
                    .unwrap()
                    .registered_samples += 1;
                ResearchPartitionMembership::Assigned {
                    stage,
                    label_read_as_of: partitions.partition(stage).label_read_as_of,
                }
            }
            None => {
                outside += 1;
                ResearchPartitionMembership::OutsideRegisteredIntervals {}
            }
        };
        assignments.push(ResearchPartitionAssignment {
            trigger: trigger.clone(),
            membership,
        });
    }
    assignments.sort_by(|a, b| {
        (a.trigger.trigger_at, &a.trigger.sample_id)
            .cmp(&(b.trigger.trigger_at, &b.trigger.sample_id))
    });
    let rule_hash = rules.content_hash()?;
    let hash = content_hash(&(
        "research-partition-ledger-v1",
        partitions,
        &rule_hash,
        &assignments,
        &counts,
        outside,
    ))?;
    Ok(ResearchPartitionLedger {
        partitions: partitions.clone(),
        rule_hash,
        assignments,
        counts,
        outside_registered_intervals: outside,
        content_hash: hash,
    })
}

#[cfg(test)]
#[path = "research_partition_tests.rs"]
mod tests;
