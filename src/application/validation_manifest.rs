//! Complete declared evaluation inventory; actual original publications are verified separately.
use super::{error::Result, validation_sources::ValidationSourceSelection};
use crate::domain::{
    comparison_rules::ComparisonThreshold,
    error::DomainError,
    research_request::{ResearchPartitions, ResearchTarget, ResearchTrack},
    state_inputs::bounded_encoding,
    validation_rules::ValidationRules,
    validation_scope::{
        ValidationComponent, ValidationFold, validate_id, validate_validation_folds,
    },
};
use serde::{Deserialize, Serialize};
use std::collections::BTreeSet;
use uuid::Uuid;

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub enum ValidationModelAlternative {
    Selected {
        source: Box<ValidationSourceSelection>,
    },
    /// A retained selection gap, not a claim that no registered algorithm exists.
    NoAlternativeSelected {},
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub enum ValidationScenarioKind {
    Main {
        source: Box<ValidationSourceSelection>,
    },
    Threshold {
        main_scenario_id: String,
        score_threshold: ComparisonThreshold,
    },
    TrainingWindow {
        main_scenario_id: String,
        partitions: ResearchPartitions,
        source: Box<ValidationSourceSelection>,
    },
    ModelVersion {
        main_scenario_id: String,
        alternative: ValidationModelAlternative,
    },
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ValidationScenario {
    pub scenario_id: String,
    pub fold_id: String,
    pub evaluation: ValidationScenarioKind,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ValidationManifest {
    pub target: ResearchTarget,
    pub track: ResearchTrack,
    pub components: [ValidationComponent; 8],
    pub folds: Vec<ValidationFold>,
    pub final_holdout_fold_id: String,
    pub scenarios: Vec<ValidationScenario>,
}

fn invalid(field: &str, reason: &str) -> DomainError {
    DomainError::invalid(field, reason)
}

#[derive(Default)]
struct SourceIdentities {
    registered: Option<bool>,
    intents: BTreeSet<String>,
    comparisons: BTreeSet<Uuid>,
}

impl SourceIdentities {
    fn check(
        &mut self,
        source: &ValidationSourceSelection,
        target: &ResearchTarget,
        track: ResearchTrack,
        partitions: &ResearchPartitions,
    ) -> Result<()> {
        source.validate()?;
        let registered = matches!(source, ValidationSourceSelection::RegisteredRun { .. });
        if self.registered.is_some_and(|mode| mode != registered) {
            return Err(invalid(
                "validation_source_mode",
                "all actual sources must use the same protocol mode",
            )
            .into());
        }
        self.registered = Some(registered);
        match source {
            ValidationSourceSelection::RegisteredRun {
                research,
                comparison,
                ..
            } => {
                if research.track != track
                    || research.target.normalized()? != *target
                    || research.partitions != *partitions
                {
                    return Err(invalid("validation_source_scope", "original research target, track and complete partitions must match the manifest").into());
                }
                if !self.intents.insert(research.intent_key.clone())
                    || !self.intents.insert(comparison.intent_key.clone())
                {
                    return Err(invalid(
                        "validation_child_intents",
                        "each actual child intent must belong to exactly one scenario",
                    )
                    .into());
                }
            }
            ValidationSourceSelection::RetrospectiveReview { comparison } => {
                if !self.comparisons.insert(comparison.job_id) {
                    return Err(invalid(
                        "validation_original_comparisons",
                        "each original comparison must occupy exactly one actual scenario",
                    )
                    .into());
                }
                // Expected target, track and times are checked against actual bodies at registration.
            }
        }
        Ok(())
    }
}

fn check_scenario_id<'a>(
    scenario: &'a ValidationScenario,
    ids: &mut BTreeSet<&'a str>,
) -> Result<()> {
    validate_id(&scenario.scenario_id, "validation_scenario_id")?;
    if !ids.insert(&scenario.scenario_id) {
        return Err(invalid(
            "validation_scenario_id",
            "scenario identities must be globally unique",
        )
        .into());
    }
    Ok(())
}

fn check_threshold(
    threshold: &ComparisonThreshold,
    main: &ValidationSourceSelection,
) -> Result<()> {
    let value = threshold.value()?;
    if let ValidationSourceSelection::RegisteredRun { comparison, .. } = main
        && (threshold.comparison != comparison.score_threshold.comparison
            || value == comparison.score_threshold.value()?)
    {
        return Err(invalid(
            "validation_threshold_scenario",
            "a threshold neighborhood preserves direction and changes the exact cutoff",
        )
        .into());
    }
    // A retrospective source's original cutoff is available only through its actual publication.
    Ok(())
}

fn check_version(
    main: &ValidationSourceSelection,
    alternative: &ValidationSourceSelection,
) -> Result<()> {
    if let (
        ValidationSourceSelection::RegisteredRun {
            research: main_research,
            comparison: main_comparison,
            ..
        },
        ValidationSourceSelection::RegisteredRun {
            research,
            comparison,
            ..
        },
    ) = (main, alternative)
        && research.rules == main_research.rules
        && comparison.rules == main_comparison.rules
    {
        return Err(invalid(
            "validation_model_version",
            "build, intent or retry changes alone are not an alternative algorithm",
        )
        .into());
    }
    // Existing artifacts require physical algorithm/feature-version verification, not hash shape.
    Ok(())
}

impl ValidationManifest {
    pub fn validate(&self) -> Result<()> {
        let rules = ValidationRules::baseline();
        bounded_encoding(self, rules.maximum_request_bytes).map_err(|_| {
            DomainError::new(
                "capacity_exceeded",
                "validation_manifest_bytes",
                "complete manifest exceeds the protocol request budget",
            )
        })?;
        self.target.validate()?;
        let target = self.target.normalized()?;
        if self.components != ValidationComponent::ALL {
            return Err(invalid(
                "validation_components",
                "all eight components in their registered order are required",
            )
            .into());
        }
        validate_validation_folds(&self.folds, &self.final_holdout_fold_id, &rules)?;
        if self.scenarios.is_empty() {
            return Err(invalid(
                "validation_scenarios",
                "at least one complete declared scenario required",
            )
            .into());
        }
        if self.scenarios.len() > rules.maximum_scenarios {
            return Err(DomainError::new(
                "capacity_exceeded",
                "validation_scenarios",
                "complete scenario count exceeds the registered budget",
            )
            .into());
        }
        let final_start = self
            .folds
            .last()
            .expect("validated nonempty folds")
            .partitions
            .test
            .start;
        let mut identities = SourceIdentities::default();
        let mut ids = BTreeSet::new();
        let mut cursor = 0;
        for fold in &self.folds {
            let Some(main) = self.scenarios.get(cursor) else {
                return Err(invalid(
                    "validation_main_scenario",
                    "every fold requires its complete main scenario",
                )
                .into());
            };
            let ValidationScenarioKind::Main {
                source: main_source,
            } = &main.evaluation
            else {
                return Err(invalid(
                    "validation_main_scenario",
                    "each fold group must begin with its main scenario",
                )
                .into());
            };
            if main.fold_id != fold.fold_id {
                return Err(invalid(
                    "validation_scenario_order",
                    "scenario groups must follow the declared fold order",
                )
                .into());
            }
            check_scenario_id(main, &mut ids)?;
            identities.check(main_source, &target, self.track, &fold.partitions)?;
            cursor += 1;
            while let Some(scenario) = self
                .scenarios
                .get(cursor)
                .filter(|s| s.fold_id == fold.fold_id)
            {
                check_scenario_id(scenario, &mut ids)?;
                let reference = match &scenario.evaluation {
                    ValidationScenarioKind::Main { .. } => {
                        return Err(invalid(
                            "validation_main_scenario",
                            "a fold has exactly one main scenario",
                        )
                        .into());
                    }
                    ValidationScenarioKind::Threshold {
                        main_scenario_id,
                        score_threshold,
                    } => {
                        check_threshold(score_threshold, main_source)?;
                        main_scenario_id
                    }
                    ValidationScenarioKind::TrainingWindow {
                        main_scenario_id,
                        partitions,
                        source,
                    } => {
                        partitions.validate()?;
                        if (partitions.train.start, partitions.train.end)
                            == (fold.partitions.train.start, fold.partitions.train.end)
                        {
                            return Err(invalid(
                                "validation_training_window",
                                "a training-window scenario must change the Train interval",
                            )
                            .into());
                        }
                        if partitions.ordered()[..3]
                            .iter()
                            .any(|p| p.end > final_start || p.label_read_as_of > final_start)
                        {
                            return Err(invalid("validation_final_holdout", "no fit or selection partition may consume the final Test interval or a later label cutoff").into());
                        }
                        identities.check(source, &target, self.track, partitions)?;
                        main_scenario_id
                    }
                    ValidationScenarioKind::ModelVersion {
                        main_scenario_id,
                        alternative,
                    } => {
                        if let ValidationModelAlternative::Selected { source } = alternative {
                            identities.check(source, &target, self.track, &fold.partitions)?;
                            check_version(main_source, source)?;
                        }
                        main_scenario_id
                    }
                };
                if reference != &main.scenario_id {
                    return Err(invalid("validation_scenario_reference", "sensitivity scenarios must refer directly to their own fold's main scenario").into());
                }
                cursor += 1;
            }
        }
        if cursor != self.scenarios.len() {
            return Err(invalid(
                "validation_scenario_order",
                "no unknown, reordered or unassigned scenarios may remain",
            )
            .into());
        }
        Ok(())
    }

    /// No sorting, filtering or inferred supported-only inventory is permitted.
    pub fn normalized(&self) -> Result<Self> {
        self.validate()?;
        let mut result = self.clone();
        result.target = self.target.normalized()?;
        for scenario in &mut result.scenarios {
            match &mut scenario.evaluation {
                ValidationScenarioKind::Main { source }
                | ValidationScenarioKind::TrainingWindow { source, .. } => {
                    **source = source.normalized()?
                }
                ValidationScenarioKind::Threshold {
                    score_threshold, ..
                } => *score_threshold = score_threshold.normalized()?,
                ValidationScenarioKind::ModelVersion {
                    alternative: ValidationModelAlternative::Selected { source },
                    ..
                } => **source = source.normalized()?,
                ValidationScenarioKind::ModelVersion {
                    alternative: ValidationModelAlternative::NoAlternativeSelected {},
                    ..
                } => {}
            }
        }
        Ok(result)
    }
}

#[cfg(test)]
#[path = "validation_manifest_tests.rs"]
pub(crate) mod tests;
