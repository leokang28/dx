//! Derive annotations from full normalized declarations, never from successful outcomes.
use super::*;

fn components() -> [ValidationComponentRequirement; 8] {
    Component::ALL.map(|component| ValidationComponentRequirement {
        component,
        model_required: false,
        calibration_required: false,
        hypothesis_positions: vec![],
    })
}
fn position(component: Component) -> usize {
    Component::ALL
        .iter()
        .position(|c| *c == component)
        .expect("fixed eight components")
}
fn key(scope: &ValidationHypothesisScope) -> Option<&str> {
    match scope {
        ValidationHypothesisScope::MainTests {} => None,
        ValidationHypothesisScope::ScenarioTest { scenario_id } => Some(scenario_id),
    }
}

pub(super) fn derive(
    request: &ValidationProtocolRequest,
    originals: &[ValidationCatalogScope],
    source_count: usize,
    visits: &mut usize,
    reserved: usize,
    check: Check<'_>,
) -> Result<Contents> {
    tick(visits, check)?;
    let rules = &request.rules;
    let hypothesis_count = request
        .hypotheses
        .families
        .iter()
        .try_fold(0usize, |n, f| {
            n.checked_add(f.hypotheses.len())
                .filter(|n| *n <= rules.maximum_hypotheses)
                .ok_or_else(|| capacity("validation_release_requirement_hypotheses"))
        })?;
    if source_count > rules.maximum_scenarios || originals.len() > rules.maximum_scenarios + 1 {
        return Err(capacity("validation_release_requirement_count").into());
    }
    if originals.len() != request.manifest.scenarios.len() + 1 {
        return Err(conflict("validation_release_requirement_scopes").into());
    }
    // Fixed limits bound all 8-component indices and every scope/source/hypothesis cross-reference.
    space(&[reserved, 2 * SCRATCH])?;
    let event = !matches!(
        request.release.event,
        ValidationEventDefinition::NotApplicable {}
    );
    let required_ids: BTreeSet<_> = request
        .release
        .required_hypothesis_ids
        .iter()
        .map(String::as_str)
        .collect();
    let required_scenarios: BTreeSet<_> = request
        .release
        .required_scenario_ids
        .iter()
        .map(String::as_str)
        .collect();
    let mut scopes = Vec::with_capacity(originals.len());
    let mut lookup = BTreeMap::new();
    let mut sources = (0..source_count)
        .map(|source_index| ValidationSourceRequirements {
            source_index,
            release_required: false,
            complete_dependency_required: true,
            scope_indices: vec![],
            components: components(),
        })
        .collect::<Vec<_>>();
    for (scope_index, original) in originals.iter().enumerate() {
        tick(visits, check)?;
        let expected = scope_index
            .checked_sub(1)
            .map(|i| request.manifest.scenarios[i].scenario_id.as_str());
        if key(&original.scope) != expected || lookup.insert(expected, scope_index).is_some() {
            return Err(conflict("validation_release_requirement_scope_order").into());
        }
        let mut seen = BTreeSet::new();
        for &source in &original.input_sources {
            tick(visits, check)?;
            if source >= source_count || !seen.insert(source) {
                return Err(conflict("validation_release_requirement_scope_sources").into());
            }
            sources[source].scope_indices.push(scope_index);
        }
        let mut reasons = vec![];
        if expected.is_none() {
            reasons.push(ValidationScopeRequirementReason::MainTests);
        }
        if expected.is_some_and(|id| required_scenarios.contains(id)) {
            reasons.push(ValidationScopeRequirementReason::ExplicitScenario);
        }
        scopes.push(ValidationScopeRequirements {
            scope_index,
            required: !reasons.is_empty(),
            primary_candidate_required: !reasons.is_empty(),
            reasons,
            components: components(),
            contrasts: (0..original.contrasts.len())
                .map(|contrast_index| ValidationContrastRequirement {
                    contrast_index,
                    required: false,
                    hypothesis_positions: vec![],
                })
                .collect(),
        });
    }
    let mut hypotheses = Vec::with_capacity(hypothesis_count);
    for (family_index, family) in request.hypotheses.families.iter().enumerate() {
        for (hypothesis_index, hypothesis) in family.hypotheses.iter().enumerate() {
            tick(visits, check)?;
            let scope_index = *lookup
                .get(&key(&hypothesis.scope))
                .ok_or_else(|| conflict("validation_release_requirement_hypothesis_scope"))?;
            let pair = (hypothesis.candidate, hypothesis.baseline);
            let contrast_index = originals[scope_index]
                .contrasts
                .iter()
                .position(|p| *p == pair)
                .ok_or_else(|| conflict("validation_release_requirement_contrast"))?;
            let required = required_ids.contains(hypothesis.hypothesis_id.as_str());
            let scope = &mut scopes[scope_index];
            let flat = hypotheses.len();
            scope.contrasts[contrast_index]
                .hypothesis_positions
                .push(flat);
            scope.contrasts[contrast_index].required |= required;
            if required {
                scope.required = true;
                scope
                    .reasons
                    .push(ValidationScopeRequirementReason::RequiredHypothesis { position: flat });
            }
            for c in [hypothesis.candidate, hypothesis.baseline] {
                tick(visits, check)?;
                let component = &mut scope.components[position(c)];
                component.hypothesis_positions.push(flat);
                component.model_required |= required;
                component.calibration_required |= required
                    && matches!(
                        hypothesis.loss,
                        ValidationPrimaryLoss::Brier | ValidationPrimaryLoss::LogLoss
                    );
            }
            hypotheses.push(ValidationHypothesisRequirement {
                family_index,
                hypothesis_index,
                scope_index,
                contrast_index,
                required,
            });
        }
    }
    for (scope, original) in scopes.iter_mut().zip(originals) {
        tick(visits, check)?;
        // Extra required hypotheses can name other models in otherwise optional scopes. Only the
        // main aggregate/explicit required scenarios independently require primary-candidate B6.
        if scope.primary_candidate_required {
            let primary = &mut scope.components[position(Component::B6)];
            primary.model_required = true;
            primary.calibration_required = event;
        }
        for &source in &original.input_sources {
            tick(visits, check)?;
            sources[source].release_required |= scope.required;
            for (from, to) in scope.components.iter().zip(&mut sources[source].components) {
                tick(visits, check)?;
                to.model_required |= from.model_required;
                to.calibration_required |= from.calibration_required;
                to.hypothesis_positions
                    .extend_from_slice(&from.hypothesis_positions);
            }
        }
    }
    let result = Contents {
        scopes,
        sources,
        hypotheses,
    };
    let encoded = size(&result, rules.maximum_frozen_bytes)?;
    space(&[reserved, encoded, encoded, SCRATCH])?;
    check()?;
    Ok(result)
}
