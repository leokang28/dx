//! Static historical concept structure. Current sources have no eligible historical snapshot.
use super::{
    comparison_features::{
        ComparisonFeatureCell, ComparisonFeatureContext, ComparisonFeatureCoverage,
        ComparisonFeatureDefinition, ComparisonFeatureUnit, ComparisonFeatureValue,
        ComparisonSourceReference, feature_conflict,
    },
    comparison_rules::ComparisonRules,
    episode_contract::EpisodeRules,
    error::{DomainError, Result},
    record::Provenance,
    research_capabilities::ResearchFeatureFamily,
    research_rules::ResearchRules,
    source_read::exchange_for_code,
    state_inputs::bounded_encoding,
    state_numeric as n,
    time::validate_timestamp,
};
use chrono::{DateTime, Utc};
use rust_decimal::Decimal;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

pub fn concept_feature_definitions() -> Vec<ComparisonFeatureDefinition> {
    [
        (
            "concept_member_fraction",
            ComparisonFeatureUnit::Fraction,
            "complete_historical_concept_member_fraction_v1",
        ),
        (
            "concept_largest_fraction",
            ComparisonFeatureUnit::Fraction,
            "complete_historical_concept_largest_fraction_v1",
        ),
        (
            "concept_mean_memberships",
            ComparisonFeatureUnit::Ratio,
            "complete_historical_concept_mean_memberships_v1",
        ),
        (
            "concept_distinct_count",
            ComparisonFeatureUnit::Count,
            "complete_historical_concept_distinct_count_v1",
        ),
    ]
    .into_iter()
    .map(|(key, unit, formula)| ComparisonFeatureDefinition {
        key: key.into(),
        family: ResearchFeatureFamily::HistoricalConcept,
        unit,
        formula: formula.into(),
        known_absence_encoding: Some("0".into()),
        not_applicable_encoding: None,
    })
    .collect()
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ComparisonConceptSnapshotKind {
    Historical,
    Current,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ComparisonConceptMembership {
    pub security_id: String,
    /// None is an incomplete/unknown list; Some([]) is a verified complete empty list.
    pub concept_ids: Option<Vec<String>>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ComparisonConceptSnapshot {
    pub kind: ComparisonConceptSnapshotKind,
    pub effective_from: DateTime<Utc>,
    pub effective_until: Option<DateTime<Utc>>,
    pub memberships: Vec<ComparisonConceptMembership>,
    pub source: String,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ComparisonConceptInput {
    pub context: ComparisonFeatureContext,
    pub members: Vec<String>,
    pub snapshot: Option<ComparisonConceptSnapshot>,
}

fn security(code: &str, provenance: Provenance) -> Result<()> {
    let code = if provenance == Provenance::Synthetic {
        code.strip_prefix("TEST.")
            .ok_or_else(|| feature_conflict("comparison_concept_security"))?
    } else {
        code
    };
    exchange_for_code(code).map(|_| ())
}

fn capacity() -> DomainError {
    DomainError::new(
        "capacity_exceeded",
        "comparison_concept_input",
        "registered member/concept/relationship budget exceeded",
    )
}

impl ComparisonConceptInput {
    fn validate(
        &self,
        inventory: &BTreeMap<String, ComparisonSourceReference>,
        rules: &ComparisonRules,
    ) -> Result<()> {
        rules.validate()?;
        self.context.validate()?;
        bounded_encoding(self, rules.maximum_batch_bytes)?;
        bounded_encoding(&inventory, rules.maximum_frozen_bytes)?;
        if self.members.len() > EpisodeRules::baseline().max_members {
            return Err(capacity());
        }
        if self.members.windows(2).any(|p| p[0] >= p[1]) {
            return Err(feature_conflict("comparison_concept_members"));
        }
        for member in &self.members {
            security(member, self.context.provenance)?;
        }
        let Some(snapshot) = &self.snapshot else {
            return Ok(());
        };
        validate_timestamp(snapshot.effective_from, "comparison_concept_effective_from")?;
        if let Some(until) = snapshot.effective_until {
            validate_timestamp(until, "comparison_concept_effective_until")?;
            if until <= snapshot.effective_from {
                return Err(feature_conflict("comparison_concept_interval"));
            }
        }
        let reference = inventory
            .get(&snapshot.source)
            .ok_or_else(|| feature_conflict("comparison_concept_reference"))?;
        reference.validate_for(&self.context)?;
        if reference.family != ResearchFeatureFamily::HistoricalConcept
            || reference.fingerprint()? != snapshot.source
        {
            return Err(feature_conflict("comparison_concept_reference"));
        }
        if snapshot.memberships.len() > EpisodeRules::baseline().max_members {
            return Err(capacity());
        }
        if snapshot
            .memberships
            .windows(2)
            .any(|p| p[0].security_id >= p[1].security_id)
        {
            return Err(feature_conflict("comparison_concept_rows"));
        }
        let mut relationships = 0;
        for row in &snapshot.memberships {
            security(&row.security_id, self.context.provenance)?;
            if let Some(concepts) = &row.concept_ids {
                if concepts.len() > 4096 {
                    return Err(capacity());
                }
                relationships += concepts.len();
                if relationships > ResearchRules::baseline().maximum_member_references {
                    return Err(capacity());
                }
                if concepts.windows(2).any(|p| p[0] >= p[1])
                    || concepts
                        .iter()
                        .any(|id| id.is_empty() || id.len() > 128 || id.trim() != id)
                {
                    return Err(feature_conflict("comparison_concept_ids"));
                }
            }
        }
        Ok(())
    }
}

/// This computes a validated snapshot only; it cannot upgrade the original capability matrix.
/// Current source evidence has no historical snapshot; comparison consumers must
/// supply None and retain B3 unsupported until an actual source is registered.
pub fn concept_features(
    input: &ComparisonConceptInput,
    inventory: &BTreeMap<String, ComparisonSourceReference>,
    rules: &ComparisonRules,
) -> Result<Vec<ComparisonFeatureCell>> {
    input.validate(inventory, rules)?;
    let mut covered = 0;
    let mut mapped = 0;
    let mut memberships = 0;
    let mut counts = BTreeMap::<&str, usize>::new();
    let mut sources = Vec::new();
    let mut reason = input.members.is_empty().then_some("no_original_members");
    if let Some(snapshot) = &input.snapshot {
        sources.push(snapshot.source.clone());
        if snapshot.kind != ComparisonConceptSnapshotKind::Historical {
            reason.get_or_insert("current_concepts_cannot_supply_history");
        } else if inventory[&snapshot.source].known_at.at().is_none() {
            reason.get_or_insert("historical_concept_time_unknown");
        } else if snapshot.effective_from > input.context.trigger_at
            || snapshot
                .effective_until
                .is_some_and(|until| until <= input.context.trigger_at)
        {
            reason.get_or_insert("historical_concept_interval_not_covering_trigger");
        } else {
            for member in &input.members {
                let row = snapshot
                    .memberships
                    .binary_search_by(|r| r.security_id.cmp(member))
                    .ok()
                    .map(|i| &snapshot.memberships[i]);
                let Some(ids) = row.and_then(|r| r.concept_ids.as_ref()) else {
                    reason.get_or_insert("original_member_concept_list_missing");
                    continue;
                };
                covered += 1;
                mapped += usize::from(!ids.is_empty());
                memberships += ids.len();
                for id in ids {
                    *counts.entry(id).or_default() += 1;
                }
            }
        }
    } else {
        reason.get_or_insert("no_registered_historical_concept_membership_source");
    }
    let numbers = if reason.is_none() && !counts.is_empty() {
        let denominator = Decimal::from(input.members.len());
        Some([
            n::divide(Decimal::from(mapped), denominator)?,
            n::divide(
                Decimal::from(*counts.values().max().unwrap_or(&0)),
                denominator,
            )?,
            n::divide(Decimal::from(memberships), denominator)?,
            Decimal::from(counts.len()),
        ])
    } else {
        None
    };
    concept_feature_definitions()
        .iter()
        .enumerate()
        .map(|(i, definition)| {
            let cell = ComparisonFeatureCell {
                key: definition.key.clone(),
                value: if let Some(reason) = reason {
                    ComparisonFeatureValue::Missing {
                        reason: reason.into(),
                    }
                } else if let Some(numbers) = numbers {
                    ComparisonFeatureValue::Observed {
                        value: n::store(numbers[i]),
                    }
                } else {
                    ComparisonFeatureValue::KnownAbsence {
                        reason: "complete_original_members_have_no_historical_concepts".into(),
                    }
                },
                coverage: ComparisonFeatureCoverage {
                    covered,
                    expected: Some(input.members.len()),
                },
                sources: sources.clone(),
            };
            cell.validate(definition, inventory, &input.context, rules)?;
            Ok(cell)
        })
        .collect()
}

#[cfg(test)]
#[path = "comparison_concept_features_tests.rs"]
mod tests;
