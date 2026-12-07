//! Compact immutable result inventory; full result bodies are verified by the source adapter.
use crate::domain::{
    episode_contract::digest,
    error::{DomainError, Result},
    policy::content_hash,
    research_label_versions::{
        ResearchLabelCoordinate, ResearchOutcomeVersion, select_label_version,
    },
    research_labels::ResearchLabel,
    research_partitions::ResearchStage,
    research_request::ResearchRunRequest,
    state_inputs::bounded_encoding,
};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};
use uuid::Uuid;

pub(crate) fn conflict(field: &str) -> DomainError {
    DomainError::new(
        "context_conflict",
        field,
        "research outcome inventory differs from frozen evidence",
    )
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ResearchOutcomeSource {
    pub reference: ResearchOutcomeVersion,
    pub business_hash: String,
    pub frozen_input_hash: String,
    pub input_hash: String,
    pub build_fingerprint: String,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ResearchOutcomeLabel {
    pub coordinate: ResearchLabelCoordinate,
    /// Outside registered intervals is retained, without inventing a read cutoff.
    pub stage: Option<ResearchStage>,
    pub label: Option<ResearchLabel>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ResearchOutcomeInventory {
    pub request_hash: String,
    pub history_index_hash: String,
    /// Exact union of selected history references and explicitly requested additions.
    pub roots: Vec<Uuid>,
    /// Complete predecessor closure, in run-id order. No implicit successor lookup.
    pub sources: Vec<ResearchOutcomeSource>,
    /// One entry per original plan, including unknown and outside-partition labels.
    pub labels: Vec<ResearchOutcomeLabel>,
    pub content_hash: String,
}

pub(crate) fn grouped_versions(
    sources: &[ResearchOutcomeSource],
) -> BTreeMap<String, Vec<ResearchOutcomeVersion>> {
    let mut groups: BTreeMap<String, Vec<ResearchOutcomeVersion>> = BTreeMap::new();
    for source in sources {
        groups
            .entry(source.reference.coordinate.plan_hash.clone())
            .or_default()
            .push(source.reference.clone());
    }
    groups
}

impl ResearchOutcomeInventory {
    pub fn fingerprint(&self, request: &ResearchRunRequest) -> Result<String> {
        bounded_encoding(self, request.rules.maximum_frozen_bytes)?;
        content_hash(&(
            "research-outcome-inventory-v1",
            &self.request_hash,
            &self.history_index_hash,
            &self.roots,
            &self.sources,
            &self.labels,
        ))
    }

    pub fn validate(&self, request: &ResearchRunRequest, build: &str) -> Result<()> {
        request.validate()?;
        if self.sources.len() > request.rules.maximum_outcome_versions
            || self.roots.len() > request.rules.maximum_outcome_versions
            || self.labels.len() > request.rules.maximum_samples
        {
            return Err(DomainError::new(
                "capacity_exceeded",
                "research_outcome_inventory",
                "complete outcome inventory exceeds registered capacity",
            ));
        }
        if self.request_hash != request.business_hash(build)?
            || !digest(&self.history_index_hash)
            || self.content_hash != self.fingerprint(request)?
            || self.roots.windows(2).any(|pair| pair[0] >= pair[1])
            || self
                .sources
                .windows(2)
                .any(|pair| pair[0].reference.run_id >= pair[1].reference.run_id)
        {
            return Err(conflict("research_outcome_inventory"));
        }
        let by_id: BTreeMap<_, _> = self
            .sources
            .iter()
            .map(|source| (source.reference.run_id, source))
            .collect();
        for source in &self.sources {
            source.reference.validate()?;
            if [
                &source.business_hash,
                &source.frozen_input_hash,
                &source.input_hash,
                &source.build_fingerprint,
            ]
            .iter()
            .any(|hash| !digest(hash))
            {
                return Err(conflict("research_outcome_source"));
            }
        }
        let mut visited = BTreeSet::new();
        for root in &self.roots {
            let mut next = Some(*root);
            while let Some(id) = next {
                if !visited.insert(id) {
                    break;
                }
                let source = by_id
                    .get(&id)
                    .ok_or_else(|| conflict("research_outcome_predecessor"))?;
                next = source.reference.version.previous.as_ref().map(|p| p.run_id);
            }
        }
        if visited.len() != by_id.len()
            || request
                .outcome_version_ids
                .iter()
                .any(|id| self.roots.binary_search(id).is_err())
        {
            return Err(conflict("research_outcome_closure"));
        }
        let groups = grouped_versions(&self.sources);
        if groups.len() != self.labels.len() {
            return Err(conflict("research_outcome_labels"));
        }
        let target = request.normalized()?.target;
        for ((_, versions), entry) in groups.iter().zip(&self.labels) {
            let coordinate = &versions[0].coordinate;
            let stage = request.partitions.stage_at(coordinate.trigger_at)?;
            // Validate even outside-partition chains, without producing a label for them.
            let cutoff = stage.map_or(coordinate.trigger_at, |stage| {
                request.partitions.partition(stage).label_read_as_of
            });
            let selection = select_label_version(coordinate, versions, cutoff, &request.rules)?;
            if entry.coordinate != *coordinate || entry.stage != stage {
                return Err(conflict("research_outcome_labels"));
            }
            match (&entry.label, stage) {
                (Some(label), Some(_))
                    if label.selection == selection
                        && label.target == target
                        && label.content_hash == label.fingerprint()? => {}
                (None, None) => {}
                _ => return Err(conflict("research_outcome_labels")),
            }
        }
        Ok(())
    }
}
