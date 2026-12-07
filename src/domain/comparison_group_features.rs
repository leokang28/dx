//! B5: all originally matching groups, retaining overlap, incomplete residuals and null status.
pub use super::comparison_group_input::{ComparisonGroupInput, ComparisonGroupWindow};
use super::{
    comparison_features::{
        ComparisonFeatureCell, ComparisonFeatureCoverage, ComparisonFeatureDefinition,
        ComparisonFeatureUnit, ComparisonFeatureValue, ComparisonSourceReference, feature_conflict,
    },
    comparison_group_input::{GroupInputView, analytic, validate_window},
    comparison_rules::ComparisonRules,
    error::Result,
    market_rules::MarketCapabilities,
    policy::content_hash,
    record::Provenance,
    research_capabilities::ResearchFeatureFamily,
    state_inputs::bounded_encoding,
    state_numeric as n,
    theme_evidence::ThemeOrigin,
    theme_result::{ThemeObservation, ThemeObservationRow},
};
use rust_decimal::Decimal;
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};
use uuid::Uuid;

#[path = "comparison_group_prepared.rs"]
mod prepared;
pub use prepared::PreparedGroupWindow;

pub fn group_feature_definitions() -> Vec<ComparisonFeatureDefinition> {
    [
        (
            "group_count",
            ComparisonFeatureUnit::Count,
            "all_original_matching_groups_v1",
            true,
        ),
        (
            "group_member_fraction",
            ComparisonFeatureUnit::Fraction,
            "original_member_union_coverage_v1",
            true,
        ),
        (
            "group_mean_density",
            ComparisonFeatureUnit::Fraction,
            "all_groups_equal_mean_original_density_v1",
            false,
        ),
        (
            "group_mean_weakest_correlation",
            ComparisonFeatureUnit::Fraction,
            "all_groups_equal_mean_weakest_residual_correlation_v1",
            false,
        ),
        (
            "group_mean_abs_residual_z",
            ComparisonFeatureUnit::Ratio,
            "equal_groups_mean_complete_members_abs_residual_z_v1",
            false,
        ),
        (
            "group_passed_label_fraction",
            ComparisonFeatureUnit::Fraction,
            "original_passed_label_count_over_all_groups_v1",
            false,
        ),
        (
            "group_untested_fraction",
            ComparisonFeatureUnit::Fraction,
            "original_incomplete_null_count_over_all_groups_v1",
            false,
        ),
        (
            "group_has_match",
            ComparisonFeatureUnit::Flag,
            "original_group_match_presence_v1",
            true,
        ),
    ]
    .into_iter()
    .map(|(key, unit, formula, zero)| ComparisonFeatureDefinition {
        key: key.into(),
        family: ResearchFeatureFamily::AbnormalGroups,
        unit,
        formula: formula.into(),
        known_absence_encoding: zero.then(|| "0".into()),
        not_applicable_encoding: (!zero).then(|| "0".into()),
    })
    .collect()
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ComparisonGroupAudit {
    pub group_id: String,
    pub group_hash: String,
    pub observation_id: String,
    pub observation_hash: String,
    pub member_count: usize,
    pub members_hash: String,
    pub matched_members: Vec<String>,
    pub member_features_hash: Option<String>,
    pub residual_coverage: ComparisonFeatureCoverage,
    pub mean_abs_residual_z: Option<String>,
    pub statistical_status: String,
    pub untested: bool,
    pub limitations: Vec<String>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ComparisonGroupCounts {
    pub original_members: usize,
    pub matched_members: usize,
    pub matched_groups: usize,
    pub matched_group_member_references: usize,
    pub passed_labels: usize,
    pub complete_null_unvalidated: usize,
    pub untested: usize,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ComparisonGroupWindowAudit {
    pub report_id: Uuid,
    pub market_run_id: Uuid,
    pub content_hash: String,
    pub projection_hash: String,
    pub capabilities: MarketCapabilities,
    pub original_groups: usize,
    pub original_group_member_references: usize,
    pub member_features_available: bool,
    pub graph_status: String,
    pub null_status: String,
    pub null_reason: Option<String>,
    pub missing_reason: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ComparisonGroupFeatures {
    pub observation_hash: String,
    pub window: Option<ComparisonGroupWindowAudit>,
    pub counts: ComparisonGroupCounts,
    pub groups: Vec<ComparisonGroupAudit>,
    pub cells: Vec<ComparisonFeatureCell>,
    pub limitations: Vec<String>,
    pub content_hash: String,
}

pub fn group_features(
    input: &ComparisonGroupInput,
    inventory: &BTreeMap<String, ComparisonSourceReference>,
    rules: &ComparisonRules,
) -> Result<ComparisonGroupFeatures> {
    input.validate(rules)?;
    features_from_view(GroupInputView::from(input), inventory, rules, None)
}

fn features_from_view(
    input: GroupInputView<'_>,
    inventory: &BTreeMap<String, ComparisonSourceReference>,
    rules: &ComparisonRules,
    prepared: Option<&PreparedGroupWindow<'_>>,
) -> Result<ComparisonGroupFeatures> {
    let mut counts = ComparisonGroupCounts {
        original_members: input.observation.members.len(),
        ..Default::default()
    };
    let mut groups = Vec::new();
    let mut window_audit = None;
    let mut coverage = ComparisonFeatureCoverage {
        covered: 0,
        expected: None,
    };
    let mut residual_coverage = coverage.clone();
    let mut references = Vec::new();
    let mut missing = Some("original_group_window_unavailable");
    let mut strength_missing = false;
    let mut values = [Decimal::ZERO; 8];
    if let Some(window) = input.window {
        let checked;
        let validated = if let Some(prepared) = prepared {
            &prepared.memo.validated
        } else {
            checked = validate_window(input.context, input.report_id, window, inventory, rules)?;
            &checked
        };
        missing = validated.missing.or(input
            .observation
            .members
            .is_empty()
            .then_some("group_target_members_missing"));
        coverage = ComparisonFeatureCoverage {
            covered: window.groups.len(),
            expected: validated.complete.then_some(window.groups.len()),
        };
        references.push(window.source.clone());
        let security = |code: &str| {
            if input.context.provenance == Provenance::Synthetic {
                format!("TEST.{code}")
            } else {
                code.into()
            }
        };
        let original: BTreeSet<_> = input.observation.members.iter().cloned().collect();
        let mut covered = BTreeSet::new();
        let mut group_members = BTreeSet::new();
        let mut own_origin_found = false;
        let origin = match &input.observation.origin {
            ThemeOrigin::MarketGroup { group_id } => Some(group_id.as_str()),
            _ => None,
        };
        let features: BTreeMap<_, _> = window
            .member_features
            .iter()
            .flatten()
            .map(|f| (f.security_id.as_str(), f))
            .collect();
        let (mut densities, mut correlations, mut strengths) = (Vec::new(), Vec::new(), Vec::new());
        for (group, observation) in window.groups.iter().zip(&window.projection.observations) {
            let normalized: Vec<_> = group.members.iter().map(|m| security(m)).collect();
            let observation = ThemeObservationRow::new(ThemeObservation::Group {
                market_run_id: window.run.id,
                observation: observation.clone(),
            })?;
            if origin == Some(group.id.as_str()) {
                own_origin_found = true;
                if input.observation.source_observation_ids != [observation.id.clone()]
                    || input.observation.members != normalized
                    || input.observation.omitted_name_hints != 0
                {
                    return Err(feature_conflict("comparison_group_original_observation"));
                }
            }
            let matched: Vec<_> = normalized
                .into_iter()
                .filter(|s| original.contains(s))
                .collect();
            if matched.is_empty() {
                continue;
            }
            covered.extend(matched.iter().cloned());
            group_members.extend(group.members.iter().cloned());
            counts.matched_group_member_references += group.members.len();
            let untested = window.graph.null.status != "complete";
            match (group.status.as_str(), untested) {
                ("passed_registered_null", false) => counts.passed_labels += 1,
                ("unvalidated_candidate", false) => counts.complete_null_unvalidated += 1,
                ("unvalidated_candidate", true) => counts.untested += 1,
                _ => return Err(feature_conflict("comparison_group_statistical_status")),
            }
            densities.push(analytic(&group.density)?);
            correlations.push(analytic(&group.weakest_edge)?);
            let known: Vec<_> = group
                .members
                .iter()
                .filter_map(|m| validated.abs_z.get(m).copied().flatten())
                .collect();
            let strength = if known.len() == group.members.len() {
                Some(n::mean(&known)?)
            } else {
                None
            };
            if let Some(v) = strength {
                strengths.push(v);
            } else {
                strength_missing = true;
            }
            let source_features = if let Some(prepared) = prepared {
                prepared.memo.member_feature_hashes[&group.id.as_str()].clone()
            } else if window.member_features.is_some() {
                Some(content_hash(
                    &group
                        .members
                        .iter()
                        .map(|m| features[m.as_str()])
                        .collect::<Vec<_>>(),
                )?)
            } else {
                None
            };
            let limitations = match &observation.content {
                ThemeObservation::Group { observation, .. } => observation.limitations.clone(),
                _ => unreachable!(),
            };
            groups.push(ComparisonGroupAudit {
                group_id: group.id.clone(),
                group_hash: content_hash(group)?,
                observation_id: observation.id.clone(),
                observation_hash: content_hash(&observation)?,
                member_count: group.members.len(),
                members_hash: content_hash(&group.members)?,
                matched_members: matched,
                member_features_hash: source_features,
                residual_coverage: ComparisonFeatureCoverage {
                    covered: known.len(),
                    expected: Some(group.members.len()),
                },
                mean_abs_residual_z: strength.map(n::store),
                statistical_status: group.status.clone(),
                untested,
                limitations,
            });
        }
        if origin.is_some() && !own_origin_found {
            return Err(feature_conflict("comparison_group_original_observation"));
        }
        counts.matched_groups = groups.len();
        counts.matched_members = covered.len();
        residual_coverage = ComparisonFeatureCoverage {
            covered: group_members
                .iter()
                .filter(|m| validated.abs_z.get(*m).is_some_and(Option::is_some))
                .count(),
            expected: validated.complete.then_some(group_members.len()),
        };
        let count = Decimal::from(groups.len());
        if !groups.is_empty() {
            values[0] = count;
            values[1] = n::divide(Decimal::from(covered.len()), Decimal::from(original.len()))?;
            values[2] = n::mean(&densities)?;
            values[3] = n::mean(&correlations)?;
            if !strength_missing {
                values[4] = n::mean(&strengths)?;
            }
            values[5] = n::divide(Decimal::from(counts.passed_labels), count)?;
            values[6] = n::divide(Decimal::from(counts.untested), count)?;
            values[7] = Decimal::ONE;
        }
        window_audit = Some(ComparisonGroupWindowAudit {
            report_id: window.report_id,
            market_run_id: window.run.id,
            content_hash: match prepared {
                Some(p) => p.memo.window_hash.clone(),
                None => content_hash(window)?,
            },
            projection_hash: match prepared {
                Some(p) => p.memo.projection_hash.clone(),
                None => content_hash(&window.projection)?,
            },
            capabilities: window.capabilities.clone(),
            original_groups: window.groups.len(),
            original_group_member_references: window.groups.iter().map(|g| g.members.len()).sum(),
            member_features_available: window.member_features.is_some(),
            graph_status: window.graph.status.clone(),
            null_status: window.graph.null.status.clone(),
            null_reason: window.graph.null.reason.clone(),
            missing_reason: missing.map(str::to_owned),
        });
    }
    let mut cells = Vec::new();
    for (i, definition) in group_feature_definitions().iter().enumerate() {
        let reason = missing
            .or((i == 4 && strength_missing)
                .then_some("original_group_member_residual_unavailable"));
        let value = if let Some(reason) = reason {
            ComparisonFeatureValue::Missing {
                reason: reason.into(),
            }
        } else if !groups.is_empty() {
            ComparisonFeatureValue::Observed {
                value: n::store(values[i]),
            }
        } else if definition.known_absence_encoding.is_some() {
            ComparisonFeatureValue::KnownAbsence {
                reason: "no_match_in_complete_original_groups".into(),
            }
        } else {
            ComparisonFeatureValue::NotApplicable {
                reason: "no_original_matching_group_denominator".into(),
            }
        };
        let cell = ComparisonFeatureCell {
            key: definition.key.clone(),
            value,
            coverage: if i == 4 {
                residual_coverage.clone()
            } else {
                coverage.clone()
            },
            sources: references.clone(),
        };
        cell.validate(definition, inventory, input.context, rules)?;
        cells.push(cell);
    }
    let mut out = ComparisonGroupFeatures {
        observation_hash: content_hash(&input.observation)?,
        window: window_audit,
        counts,
        groups,
        cells,
        limitations: vec![
            "original_discovery_groups_not_independently_validated_members".into(),
            "overlapping_groups_are_not_independent_observations".into(),
            "original_stored_analytics_not_recomputed_edges_or_null".into(),
            "passed_label_is_not_a_probability_and_untested_is_not_failed".into(),
        ],
        content_hash: String::new(),
    };
    bounded_encoding(&out, rules.maximum_sample_bytes)?;
    out.content_hash = content_hash(&("m4-group-features-v1", &out))?;
    bounded_encoding(&out, rules.maximum_sample_bytes)?;
    Ok(out)
}

#[cfg(test)]
#[path = "comparison_group_features_tests.rs"]
pub(crate) mod tests;
