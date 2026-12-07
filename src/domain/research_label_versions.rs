//! Select a visible immutable outcome version before reading its label value.
use super::{
    episode_contract::digest,
    error::{DomainError, Result},
    outcome_result::OutcomeResult,
    outcome_rules::OutcomeRules,
    outcome_version::{OutcomeRevisionKind, OutcomeVersion},
    policy::content_hash,
    research_rules::ResearchRules,
    state_inputs::bounded_encoding,
    time::validate_timestamp,
};
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use std::collections::BTreeSet;
use uuid::Uuid;

fn conflict(field: &str) -> DomainError {
    DomainError::new(
        "context_conflict",
        field,
        "frozen research outcome chain differs",
    )
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ResearchLabelCoordinate {
    pub episode_run_id: Uuid,
    pub episode_id: String,
    pub snapshot_id: String,
    pub snapshot_hash: String,
    pub trigger_at: DateTime<Utc>,
    pub plan_hash: String,
}

impl ResearchLabelCoordinate {
    pub fn validate(&self) -> Result<()> {
        validate_timestamp(self.trigger_at, "research_label_trigger")?;
        if self.episode_run_id.is_nil()
            || [
                &self.episode_id,
                &self.snapshot_id,
                &self.snapshot_hash,
                &self.plan_hash,
            ]
            .iter()
            .any(|hash| !digest(hash))
        {
            return Err(conflict("research_label_coordinate"));
        }
        Ok(())
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ResearchOutcomeVersion {
    pub run_id: Uuid,
    pub result_hash: String,
    pub coordinate: ResearchLabelCoordinate,
    pub version: OutcomeVersion,
}

impl ResearchOutcomeVersion {
    /// The repository separately proves this run is sealed and binds its actual
    /// request, frozen input and predecessor. A result hash cannot prove existence.
    pub fn from_result(run_id: Uuid, result: &OutcomeResult) -> Result<Self> {
        let rules = OutcomeRules::baseline();
        bounded_encoding(result, rules.maximum_output_bytes)?;
        result.plan.validate(&rules)?;
        if result.rule_version != rules.version
            || result.rule_hash != rules.content_hash()?
            || result.content_hash != result.fingerprint()?
            || result.evaluation_as_of != result.version.visible_from
        {
            return Err(conflict("research_outcome_result"));
        }
        let candidate = &result.plan.candidate;
        let reference = Self {
            run_id,
            result_hash: result.content_hash.clone(),
            coordinate: ResearchLabelCoordinate {
                episode_run_id: candidate.episode_run_id,
                episode_id: candidate.episode_id.clone(),
                snapshot_id: candidate.snapshot_id.clone(),
                snapshot_hash: candidate.snapshot_hash.clone(),
                trigger_at: candidate.trigger_at,
                plan_hash: result.plan.content_hash.clone(),
            },
            version: result.version.clone(),
        };
        reference.validate()?;
        Ok(reference)
    }

    pub fn validate(&self) -> Result<()> {
        self.coordinate.validate()?;
        let version = &self.version;
        validate_timestamp(version.visible_from, "research_version_visible_from")?;
        if let Some(known) = version.correction_known_at {
            validate_timestamp(known, "research_correction_known_at")?;
        }
        if self.run_id.is_nil()
            || !digest(&self.result_hash)
            || version.visible_from < self.coordinate.trigger_at
            || version.reason.trim().is_empty()
            || version.reason.len() > 512
        {
            return Err(conflict("research_outcome_version"));
        }
        if version.kind == OutcomeRevisionKind::Initial {
            if version.previous.is_some() || version.correction_known_at.is_some() {
                return Err(conflict("research_initial_version"));
            }
            return Ok(());
        }
        let previous = version
            .previous
            .as_ref()
            .ok_or_else(|| conflict("research_version_parent"))?;
        validate_timestamp(previous.evaluation_as_of, "research_parent_evaluation")?;
        validate_timestamp(previous.visible_from, "research_parent_visible_from")?;
        if let Some(floor) = previous.correction_floor {
            validate_timestamp(floor, "research_parent_correction_floor")?;
        }
        if previous.run_id.is_nil()
            || previous.run_id == self.run_id
            || !digest(&previous.result_hash)
            || previous.plan_hash != self.coordinate.plan_hash
            || previous.visible_from != previous.evaluation_as_of
            || previous.visible_from < self.coordinate.trigger_at
            || previous.visible_from >= version.visible_from
            || previous
                .correction_floor
                .is_some_and(|floor| floor > previous.visible_from)
        {
            return Err(conflict("research_version_parent"));
        }
        match version.kind {
            OutcomeRevisionKind::Initial => unreachable!(),
            OutcomeRevisionKind::Completion if version.correction_known_at.is_some() => {
                Err(conflict("research_completion_knowledge"))
            }
            OutcomeRevisionKind::Correction
                if version.correction_known_at.is_none_or(|known| {
                    known <= previous.visible_from || known > version.visible_from
                }) =>
            {
                Err(conflict("research_correction_knowledge"))
            }
            _ => Ok(()),
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ResearchVersionAbsence {
    NoFrozenVersions,
    NoVisibleVersion,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ResearchLabelSelection {
    pub coordinate: ResearchLabelCoordinate,
    pub label_read_as_of: DateTime<Utc>,
    pub version_index_hash: String,
    pub rule_hash: String,
    pub selected: Option<ResearchOutcomeVersion>,
    pub absence: Option<ResearchVersionAbsence>,
    pub content_hash: String,
}

impl ResearchLabelSelection {
    pub fn fingerprint(&self) -> Result<String> {
        content_hash(&(
            "research-label-selection-v1",
            &self.coordinate,
            self.label_read_as_of,
            &self.version_index_hash,
            &self.rule_hash,
            &self.selected,
            self.absence,
        ))
    }

    pub fn validate(&self) -> Result<()> {
        self.coordinate.validate()?;
        validate_timestamp(self.label_read_as_of, "research_label_read_as_of")?;
        if !digest(&self.version_index_hash)
            || self.rule_hash != ResearchRules::baseline().content_hash()?
            || self.selected.is_some() == self.absence.is_some()
            || self.content_hash != self.fingerprint()?
        {
            return Err(conflict("research_label_selection"));
        }
        if let Some(selected) = &self.selected {
            selected.validate()?;
            if selected.coordinate != self.coordinate
                || selected.version.visible_from > self.label_read_as_of
                || selected
                    .version
                    .knowledge_floor()
                    .is_some_and(|floor| floor > self.label_read_as_of)
            {
                return Err(conflict("research_label_selected_clock"));
            }
        }
        Ok(())
    }
}

/// Every included successor requires its complete chain back to the initial
/// version. No implicit latest lookup, sibling branch, or favorable-value search.
pub fn select_label_version(
    coordinate: &ResearchLabelCoordinate,
    versions: &[ResearchOutcomeVersion],
    label_read_as_of: DateTime<Utc>,
    rules: &ResearchRules,
) -> Result<ResearchLabelSelection> {
    rules.validate()?;
    coordinate.validate()?;
    validate_timestamp(label_read_as_of, "research_label_read_as_of")?;
    if versions.len() > rules.maximum_outcome_versions
        || bounded_encoding(&versions, rules.maximum_frozen_bytes).is_err()
    {
        return Err(DomainError::new(
            "capacity_exceeded",
            "research_label_versions",
            "complete frozen version chain exceeds its registered budget",
        ));
    }
    let mut ids = BTreeSet::new();
    for version in versions {
        version.validate()?;
        if version.coordinate != *coordinate || !ids.insert(version.run_id) {
            return Err(conflict("research_label_version_identity"));
        }
    }
    let mut ordered = versions.iter().collect::<Vec<_>>();
    ordered.sort_by_key(|reference| (reference.version.visible_from, reference.run_id));
    for (index, reference) in ordered.iter().enumerate() {
        if index == 0 {
            if reference.version.kind != OutcomeRevisionKind::Initial {
                return Err(conflict("research_label_initial_missing"));
            }
        } else {
            let previous = ordered[index - 1];
            let declared = reference
                .version
                .previous
                .as_ref()
                .ok_or_else(|| conflict("research_label_chain"))?;
            if declared.run_id != previous.run_id
                || declared.result_hash != previous.result_hash
                || declared.plan_hash != previous.coordinate.plan_hash
                || declared.evaluation_as_of != previous.version.visible_from
                || declared.visible_from != previous.version.visible_from
                || declared.correction_floor != previous.version.knowledge_floor()
            {
                return Err(conflict("research_label_chain"));
            }
        }
    }
    let selected = ordered
        .iter()
        .rev()
        .find(|reference| {
            reference.version.visible_from <= label_read_as_of
                && reference
                    .version
                    .knowledge_floor()
                    .is_none_or(|floor| floor <= label_read_as_of)
        })
        .map(|reference| (**reference).clone());
    let absence = selected.is_none().then_some(if ordered.is_empty() {
        ResearchVersionAbsence::NoFrozenVersions
    } else {
        ResearchVersionAbsence::NoVisibleVersion
    });
    let mut selection = ResearchLabelSelection {
        coordinate: coordinate.clone(),
        label_read_as_of,
        version_index_hash: content_hash(&("research-outcome-index-v1", &ordered))?,
        rule_hash: rules.content_hash()?,
        selected,
        absence,
        content_hash: String::new(),
    };
    selection.content_hash = selection.fingerprint()?;
    selection.validate()?;
    Ok(selection)
}
