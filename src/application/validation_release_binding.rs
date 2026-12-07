//! Bind declared release criteria to the original manifest; this does not grant research eligibility.
use super::{
    error::Result,
    validation_manifest::{ValidationManifest, ValidationModelAlternative, ValidationScenarioKind},
    validation_sources::ValidationSourceSelection,
};
use crate::domain::{
    error::DomainError,
    state_inputs::bounded_encoding,
    validation_hypotheses::{ValidationHypothesisPlan, ValidationHypothesisScope},
    validation_release::{ValidationEventDefinition, ValidationReleaseConditions},
    validation_rules::ValidationRules,
    validation_scope::ValidationComponent,
};
use std::collections::{BTreeMap, BTreeSet};

/// Retrospective event/target checks and missing alternative algorithms still require actual sources.
pub fn validate_release_binding(
    conditions: &ValidationReleaseConditions,
    manifest: &ValidationManifest,
    hypotheses: &ValidationHypothesisPlan,
    rules: &ValidationRules,
) -> Result<()> {
    rules.validate()?;
    bounded_encoding(
        &(conditions, manifest, hypotheses),
        rules.maximum_request_bytes,
    )
    .map_err(|_| {
        DomainError::new(
            "capacity_exceeded",
            "validation_release_binding_bytes",
            "complete declarations exceed the joint protocol request budget",
        )
    })?;
    conditions.validate(rules)?;
    manifest.validate()?;
    hypotheses.validate(rules)?;
    conditions
        .event
        .validate_loss(conditions.primary_loss, &manifest.target)?;
    let scenarios: BTreeMap<_, _> = manifest
        .scenarios
        .iter()
        .map(|s| (s.scenario_id.as_str(), s))
        .collect();
    let required_scenarios: BTreeSet<_> = conditions
        .required_scenario_ids
        .iter()
        .map(String::as_str)
        .collect();
    if required_scenarios
        .iter()
        .any(|id| !scenarios.contains_key(id))
        || manifest.scenarios.iter().any(|s| {
            matches!(s.evaluation, ValidationScenarioKind::Main { .. })
                && !required_scenarios.contains(s.scenario_id.as_str())
        })
    {
        return Err(DomainError::invalid(
            "validation_required_scenarios",
            "required scenarios must exist and contain every original main fold",
        )
        .into());
    }
    let expected_event = match &conditions.event {
        ValidationEventDefinition::ContinuousEvent { threshold } => Some(threshold.normalized()?),
        _ => None,
    };
    for scenario in &manifest.scenarios {
        let source = match &scenario.evaluation {
            ValidationScenarioKind::Main { source }
            | ValidationScenarioKind::TrainingWindow { source, .. } => Some(source),
            ValidationScenarioKind::ModelVersion {
                alternative: ValidationModelAlternative::Selected { source },
                ..
            } => Some(source),
            _ => None,
        };
        if let Some(source) = source
            && let ValidationSourceSelection::RegisteredRun { comparison, .. } = source.as_ref()
            && comparison
                .outcome_event
                .as_ref()
                .map(|e| e.normalized())
                .transpose()?
                != expected_event
        {
            return Err(DomainError::invalid(
                "validation_original_event",
                "every actual registered comparison must use the declared original outcome event",
            )
            .into());
        }
    }
    let mut all = BTreeMap::new();
    for family in &hypotheses.families {
        for hypothesis in &family.hypotheses {
            conditions
                .event
                .validate_loss(hypothesis.loss, &manifest.target)?;
            if let ValidationHypothesisScope::ScenarioTest { scenario_id } = &hypothesis.scope
                && !scenarios.contains_key(scenario_id.as_str())
            {
                return Err(DomainError::invalid(
                    "validation_hypothesis_scenario",
                    "every hypothesis must bind an original declared scenario",
                )
                .into());
            }
            all.insert(hypothesis.hypothesis_id.as_str(), hypothesis);
        }
    }
    let mut controls = BTreeSet::new();
    for id in &conditions.required_hypothesis_ids {
        let hypothesis = all.get(id.as_str()).ok_or_else(|| {
            DomainError::invalid(
                "validation_required_hypotheses",
                "required hypothesis is absent from the complete fixed families",
            )
        })?;
        if hypothesis.candidate == ValidationComponent::B6
            && hypothesis.loss == conditions.primary_loss
            && matches!(hypothesis.scope, ValidationHypothesisScope::MainTests {})
        {
            controls.insert(hypothesis.baseline);
        }
    }
    if ![
        ValidationComponent::B1,
        ValidationComponent::B2,
        ValidationComponent::B4,
        ValidationComponent::B5,
    ]
    .iter()
    .all(|control| controls.contains(control))
    {
        return Err(DomainError::invalid(
            "validation_required_contrasts",
            "primary main-Test B6 comparisons against B1/B2/B4/B5 must all be explicitly required",
        )
        .into());
    }
    Ok(())
}

#[cfg(test)]
#[path = "validation_release_binding_tests.rs"]
pub(crate) mod tests;
