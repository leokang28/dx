//! Project every actual source and scope; only immutable derived obligations decide required flags.
use super::*;
use crate::application::{
    validation_manifest::{ValidationModelAlternative, ValidationScenarioKind},
    validation_planning_inventory::ValidationPlanningOutcome as Outcome,
    validation_release_matrix::ValidationReleaseScopeGap,
    validation_sources::ValidationSourceSelection,
};

pub(super) fn sources<'a>(
    r: &'a ValidationReleaseRequirements<'a>,
    b: &mut Builder<'a, '_>,
) -> Result<()> {
    let original = r.original();
    let matrix = original.matrix();
    for (i, required) in r.sources().iter().enumerate() {
        tick(&mut b.visits, b.check)?;
        let source = &matrix.sources().sources()[i];
        let actual = &matrix.sources().original().sources()[i];
        let (hash, failed) = match actual.outcome {
            Outcome::Published(p) => (p.content_hash(), None),
            Outcome::Failed(f) => (f.content_hash(), Some(rules::terminal(&f.job().state)?)),
        };
        let key = format!("source-{i}");
        let state = failed.unwrap_or_else(|| rules::source(&source.gaps));
        b.fact(
            Kind::SourceEligibility,
            key.clone(),
            required.release_required,
            hash,
            rules::facts(state, &key, &source.gaps)?,
            failed.is_some(),
        )?;
        for (position, c) in required.components.iter().enumerate() {
            let key = format!("source-{i}-component-{position}");
            if let Some(state) = failed {
                for (kind, needed) in [
                    (Kind::ModelReadiness, c.model_required),
                    (Kind::CalibrationSupport, c.calibration_required),
                ] {
                    b.fact(
                        kind,
                        key.clone(),
                        needed,
                        hash,
                        rules::missing(state, &key, "original_source_failed"),
                        true,
                    )?;
                }
                continue;
            }
            let model = source
                .models
                .as_ref()
                .and_then(|m| {
                    m.iter()
                        .flat_map(|m| &m.components)
                        .find(|m| m.component == c.component)
                })
                .ok_or_else(|| conflict("validation_release_context_model"))?;
            b.fact(
                Kind::ModelReadiness,
                key.clone(),
                c.model_required,
                hash,
                rules::facts(rules::model(&model.gaps), &key, &model.gaps)?,
                false,
            )?;
            let [start, end] = original.sources()[i]
                .calibration_range
                .ok_or_else(|| conflict("validation_release_context_calibrations"))?;
            let calibration = original.calibrations()[start..end]
                .iter()
                .find(|v| v.component == c.component)
                .ok_or_else(|| conflict("validation_release_context_calibration"))?;
            b.put(ValidationContextGate {
                kind: Kind::CalibrationSupport,
                scope_id: key,
                required: c.calibration_required,
                evidence: ValidationContextGateEvidence::Calibration {
                    original: calibration.original.rule(),
                },
            })?;
        }
        let rolling = &matrix.rolling_sources()[i];
        b.fact(
            Kind::RollingIsolation,
            format!("source-{i}"),
            required.complete_dependency_required,
            matrix.content_hash(),
            rules::facts(rules::rolling(&rolling.gaps), &key, &rolling.gaps)?,
            false,
        )?;
    }
    Ok(())
}

pub(super) fn scopes<'a>(
    r: &'a ValidationReleaseRequirements<'a>,
    b: &mut Builder<'a, '_>,
) -> Result<()> {
    let matrix = r.original().matrix();
    for (i, requirement) in r.scopes().iter().enumerate() {
        tick(&mut b.visits, b.check)?;
        let scope = &matrix.scopes()[i];
        let key = format!("scope-{i}");
        let unselected = scope
            .gaps
            .contains(&ValidationReleaseScopeGap::NoAlternativeSelected);
        let state = if unselected {
            State::Unselected
        } else if !scope.gaps.is_empty() {
            State::Unknown
        } else {
            State::Met
        };
        b.fact(
            Kind::RequiredScenarios,
            key.clone(),
            requirement.required,
            matrix.content_hash(),
            rules::facts(state, &key, &scope.gaps)?,
            false,
        )?;
        if unselected {
            for (position, c) in requirement.components.iter().enumerate() {
                let key = format!("scope-{i}-component-{position}");
                for (kind, needed) in [
                    (Kind::ModelReadiness, c.model_required),
                    (Kind::CalibrationSupport, c.calibration_required),
                ] {
                    b.fact(
                        kind,
                        key.clone(),
                        needed,
                        matrix.content_hash(),
                        rules::missing(State::Unselected, &key, "no_alternative_selected"),
                        true,
                    )?;
                }
            }
        }
        for (position, bucket) in scope.buckets.iter().enumerate() {
            let key = format!("scope-{i}-stratum-{position}");
            b.fact(
                Kind::RequiredStrata,
                key.clone(),
                requirement.required && bucket.required.is_some(),
                matrix.content_hash(),
                rules::facts(rules::stratum(&bucket.gaps), &key, &bucket.gaps)?,
                false,
            )?;
        }
        for (position, required) in matrix.request().release.required_strata.iter().enumerate() {
            if scope
                .buckets
                .iter()
                .any(|s| s.required.as_ref() == Some(required))
            {
                continue;
            }
            let key = format!("scope-{i}-missing-stratum-{position}");
            b.fact(
                Kind::RequiredStrata,
                key.clone(),
                requirement.required,
                matrix.content_hash(),
                rules::missing(
                    if unselected {
                        State::Unselected
                    } else {
                        State::Unknown
                    },
                    &key,
                    "required_stratum_unavailable",
                ),
                true,
            )?;
        }
    }
    for scenario in matrix.scenarios() {
        let i = scenario.scenario_index;
        let required = &r.scopes()[i + 1];
        let key = format!("scenario-{i}");
        let facts = if rules::scenario(scenario.original.assessment) == State::Met
            && !scenario.original.reasons.is_empty()
        {
            // A valid parameter difference does not erase unavailable complete rolling evidence.
            rules::facts(State::Unknown, &key, &scenario.original.reasons)?
        } else {
            rules::facts(
                rules::scenario(scenario.original.assessment),
                &key,
                &scenario.original.reasons,
            )?
        };
        b.fact(
            Kind::RequiredScenarios,
            key,
            required.required,
            matrix.content_hash(),
            facts,
            false,
        )?;
        let selection = match &matrix.request().manifest.scenarios[i].evaluation {
            ValidationScenarioKind::Main { source }
            | ValidationScenarioKind::TrainingWindow { source, .. }
            | ValidationScenarioKind::ModelVersion {
                alternative: ValidationModelAlternative::Selected { source },
                ..
            } => Some(source),
            _ => None,
        };
        if let Some(selection) = selection {
            let key = format!("scenario-{i}-source-selection");
            let retrospective = matches!(
                selection.as_ref(),
                ValidationSourceSelection::RetrospectiveReview { .. }
            );
            let needed = scenario
                .original
                .source_index
                .is_some_and(|s| r.sources()[s].release_required);
            b.fact(
                Kind::SourceEligibility,
                key.clone(),
                needed,
                matrix.content_hash(),
                if retrospective {
                    rules::missing(State::Exploratory, &key, "retrospective_review")
                } else {
                    (State::Met, vec![])
                },
                false,
            )?;
        }
    }
    Ok(())
}

pub(super) fn protocol<'a>(
    r: &'a ValidationReleaseRequirements<'a>,
    b: &mut Builder<'a, '_>,
) -> Result<()> {
    let matrix = r.original().matrix();
    let hash = matrix.content_hash();
    let complete = matrix.strata().dependency_graph_hash().is_some();
    b.fact(
        Kind::SourceEligibility,
        "complete-dependencies".into(),
        true,
        hash,
        if complete {
            (State::Met, vec![])
        } else {
            rules::missing(
                State::Unknown,
                "complete-dependencies",
                "complete_dependency_graph_unavailable",
            )
        },
        false,
    )?;
    b.fact(
        Kind::CommonPair,
        "protocol-track".into(),
        true,
        hash,
        if matrix.common_pair_applicable() {
            (State::Met, vec![])
        } else {
            rules::missing(
                State::DetectorConditional,
                "protocol-track",
                "detector_conditional_scope",
            )
        },
        false,
    )?;
    for (i, coverage) in matrix.sensitivity().iter().enumerate() {
        let key = format!("sensitivity-kind-{i}");
        let facts = match coverage.gap {
            Some(gap) => rules::facts(State::NotMet, &key, &[gap])?,
            None => (State::Met, vec![]),
        };
        b.fact(Kind::SensitivityCoverage, key, true, hash, facts, false)?;
    }
    Ok(())
}
