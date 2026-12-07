//! Collect every declared actual source once, without retaining its large upstream bodies.
use super::{
    comparison_samples::size,
    comparison_summary_preparation::budget,
    error::Result,
    history_inputs::capacity,
    validation_dependency_projection::ValidationDependencyProjection,
    validation_evaluation_source::ValidationEvaluationSource,
    validation_manifest::{ValidationManifest, ValidationModelAlternative, ValidationScenarioKind},
};
use crate::domain::{
    policy::content_hash, state_inputs::conflict, validation_rules::ValidationRules,
};
use serde::Serialize;

const VERSION: &str = "m4-validation-dependency-inventory-v1";
const SCRATCH: usize = 64 * 1024;
type Check<'a> = &'a (dyn Fn() -> Result<()> + Sync);

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum ValidationDependencyScenarioBinding {
    Actual { source_index: usize },
    ReusedMain { source_index: usize },
    NoAlternativeSelected,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct ValidationDependencyScenario {
    pub scenario_id: String,
    pub fold_id: String,
    pub binding: ValidationDependencyScenarioBinding,
}

#[derive(Debug, Serialize)]
pub struct ValidationDependencyPublication<'a> {
    pub scenario_id: &'a str,
    pub source_hash: &'a str,
    pub dependency_source_hash: &'a str,
    pub projection_hash: &'a str,
    pub registered_samples: usize,
}

/// No caller-supplied facts can fill an actual source slot.
/// ```compile_fail
/// let _: dx::application::validation_dependency_inventory::ValidationDependencyCollector = serde_json::from_str("{}").unwrap();
/// ```
#[derive(Serialize)]
pub struct ValidationDependencyCollector {
    manifest: ValidationManifest,
    scenarios: Vec<ValidationDependencyScenario>,
    sources: Vec<Option<ValidationDependencyProjection>>,
    #[serde(skip)]
    base_bytes: usize,
}

/// A borrowed complete inventory; an unavailable selection is distinct from an actual zero source.
/// ```compile_fail
/// let _: dx::application::validation_dependency_inventory::ValidationDependencyInventory<'_> = serde_json::from_str("{}").unwrap();
/// ```
#[derive(Serialize)]
pub struct ValidationDependencyInventory<'a> {
    version: &'static str,
    manifest: &'a ValidationManifest,
    scenarios: &'a [ValidationDependencyScenario],
    sources: Vec<ValidationDependencyPublication<'a>>,
    registered_samples: usize,
    declared_scenario_samples: usize,
    content_hash: String,
    #[serde(skip)]
    collector: &'a ValidationDependencyCollector,
    #[serde(skip)]
    retained: usize,
}

impl ValidationDependencyInventory<'_> {
    pub fn manifest(&self) -> &ValidationManifest {
        self.manifest
    }
    pub fn scenarios(&self) -> &[ValidationDependencyScenario] {
        self.scenarios
    }
    pub fn sources(&self) -> &[ValidationDependencyPublication<'_>] {
        &self.sources
    }
    pub fn registered_samples(&self) -> usize {
        self.registered_samples
    }
    pub fn declared_scenario_samples(&self) -> usize {
        self.declared_scenario_samples
    }
    pub fn content_hash(&self) -> &str {
        &self.content_hash
    }
    /// Includes all compact originals and the borrowed collector; upstream readers are separate.
    pub fn retained_bytes(&self) -> usize {
        self.retained
    }
    pub fn projection(&self, scenario_id: &str) -> Result<Option<&ValidationDependencyProjection>> {
        let scenario = self
            .scenarios
            .iter()
            .find(|s| s.scenario_id == scenario_id)
            .ok_or_else(|| conflict("validation_dependency_scenario"))?;
        let index = match scenario.binding {
            ValidationDependencyScenarioBinding::Actual { source_index }
            | ValidationDependencyScenarioBinding::ReusedMain { source_index } => source_index,
            ValidationDependencyScenarioBinding::NoAlternativeSelected => return Ok(None),
        };
        Ok(Some(
            self.collector.sources[index]
                .as_ref()
                .expect("complete immutable source inventory"),
        ))
    }
}

impl ValidationDependencyCollector {
    /// Reservation covers all other live material, and is supplied afresh on each operation.
    pub fn new(manifest: &ValidationManifest, reserved: usize, check: Check<'_>) -> Result<Self> {
        check()?;
        let rules = ValidationRules::baseline();
        let bytes = size(manifest, rules.maximum_request_bytes)?;
        budget(
            rules.maximum_frozen_bytes,
            &[reserved, bytes, bytes, bytes, SCRATCH],
        )?;
        let manifest = manifest.normalized()?;
        let (scenarios, sources) = layout(&manifest, check)?;
        let base_bytes = budget(
            rules.maximum_frozen_bytes,
            &[
                size(&manifest, rules.maximum_request_bytes)?,
                size(&scenarios, rules.maximum_request_bytes)?,
                SCRATCH,
            ],
        )?;
        budget(rules.maximum_frozen_bytes, &[reserved, base_bytes, bytes])?;
        check()?;
        Ok(Self {
            manifest,
            scenarios,
            sources: (0..sources).map(|_| None).collect(),
            base_bytes,
        })
    }

    pub fn retained_bytes(&self) -> Result<usize> {
        self.sources.iter().try_fold(self.base_bytes, |held, p| {
            budget(
                ValidationRules::baseline().maximum_frozen_bytes,
                &[held, p.as_ref().map_or(0, |p| p.retained_bytes())],
            )
        })
    }

    pub fn accepted_sources(&self) -> usize {
        self.sources.iter().filter(|p| p.is_some()).count()
    }

    /// `reserved` includes other live inputs, excluding this collector, source and candidate.
    /// The source's own reservation remains charged. Failure leaves all accepted slots unchanged.
    pub fn accept(
        &mut self,
        source: &ValidationEvaluationSource<'_>,
        projection: ValidationDependencyProjection,
        reserved: usize,
        check: Check<'_>,
    ) -> Result<()> {
        check()?;
        let rules = ValidationRules::baseline();
        budget(
            rules.maximum_frozen_bytes,
            &[
                reserved,
                source.reserved,
                source.retained_bytes(),
                source.retained_bytes(), // Identity encoding and small actual template copies.
                self.retained_bytes()?,
                projection.retained_bytes(),
                self.base_bytes,
                self.base_bytes,
                SCRATCH,
            ],
        )?;
        let counts = self.counts();
        let index = intake_slot(
            &self.scenarios,
            &counts,
            source.scenario_id(),
            projection.facts().rows.len(),
            check,
        )?;
        if source.source_scenario_id() != source.scenario_id()
            || projection.source_hash() != source.content_hash()
            || projection.facts().rows.len() != source.view().original.counts.registered
        {
            return Err(conflict("validation_dependency_inventory_source").into());
        }
        source.verify_dependency_manifest(&self.manifest, check)?;
        check()?;
        self.sources[index] = Some(projection);
        Ok(())
    }

    /// Can be retried after cancellation or missing inputs; no progress or source is consumed.
    pub fn finish(
        &self,
        reserved: usize,
        check: Check<'_>,
    ) -> Result<ValidationDependencyInventory<'_>> {
        check()?;
        let maximum = ValidationRules::baseline().maximum_frozen_bytes;
        let held = self.retained_bytes()?;
        budget(
            maximum,
            &[reserved, held, self.base_bytes, self.base_bytes, SCRATCH],
        )?;
        let (registered_samples, declared_scenario_samples) =
            count_inventory(&self.scenarios, &self.counts(), true, check)?;
        let mut sources = Vec::with_capacity(self.sources.len());
        for scenario in &self.scenarios {
            check()?;
            if let ValidationDependencyScenarioBinding::Actual { source_index } = scenario.binding {
                let p = self.sources[source_index]
                    .as_ref()
                    .expect("complete counts checked above");
                sources.push(ValidationDependencyPublication {
                    scenario_id: &scenario.scenario_id,
                    source_hash: p.source_hash(),
                    dependency_source_hash: p.dependency_source_hash(),
                    projection_hash: p.content_hash(),
                    registered_samples: p.facts().rows.len(),
                });
            }
        }
        let mut result = ValidationDependencyInventory {
            version: VERSION,
            manifest: &self.manifest,
            scenarios: &self.scenarios,
            sources,
            registered_samples,
            declared_scenario_samples,
            content_hash: String::new(),
            collector: self,
            retained: 0,
        };
        let bytes = size(&result, maximum)?;
        budget(maximum, &[reserved, held, bytes, bytes, bytes, SCRATCH])?;
        check()?;
        result.content_hash = content_hash(&(VERSION, &result))?;
        result.retained = budget(maximum, &[held, size(&result, maximum)?, SCRATCH])?;
        check()?;
        Ok(result)
    }

    fn counts(&self) -> Vec<Option<usize>> {
        self.sources
            .iter()
            .map(|p| p.as_ref().map(|p| p.facts().rows.len()))
            .collect()
    }
}

pub(super) fn layout(
    manifest: &ValidationManifest,
    check: Check<'_>,
) -> Result<(Vec<ValidationDependencyScenario>, usize)> {
    let mut result: Vec<ValidationDependencyScenario> =
        Vec::with_capacity(manifest.scenarios.len());
    let mut sources = 0;
    for scenario in &manifest.scenarios {
        check()?;
        let binding = match &scenario.evaluation {
            ValidationScenarioKind::Threshold {
                main_scenario_id, ..
            } => {
                let main = result
                    .iter()
                    .find(|s| &s.scenario_id == main_scenario_id)
                    .ok_or_else(|| conflict("validation_dependency_reuse"))?;
                let ValidationDependencyScenarioBinding::Actual { source_index } = main.binding
                else {
                    return Err(conflict("validation_dependency_reuse").into());
                };
                ValidationDependencyScenarioBinding::ReusedMain { source_index }
            }
            ValidationScenarioKind::ModelVersion {
                alternative: ValidationModelAlternative::NoAlternativeSelected {},
                ..
            } => ValidationDependencyScenarioBinding::NoAlternativeSelected,
            _ => {
                let source_index = sources;
                sources += 1;
                ValidationDependencyScenarioBinding::Actual { source_index }
            }
        };
        result.push(ValidationDependencyScenario {
            scenario_id: scenario.scenario_id.clone(),
            fold_id: scenario.fold_id.clone(),
            binding,
        });
    }
    Ok((result, sources))
}

// These helpers manipulate counts only; they cannot create or admit physical source proofs.
fn intake_slot(
    scenarios: &[ValidationDependencyScenario],
    counts: &[Option<usize>],
    scenario_id: &str,
    samples: usize,
    check: Check<'_>,
) -> Result<usize> {
    check()?;
    let scenario = scenarios
        .iter()
        .find(|s| s.scenario_id == scenario_id)
        .ok_or_else(|| conflict("validation_dependency_scenario"))?;
    let ValidationDependencyScenarioBinding::Actual { source_index } = scenario.binding else {
        return Err(conflict("validation_dependency_nonactual_source").into());
    };
    if counts.get(source_index) != Some(&None) {
        return Err(conflict("validation_dependency_duplicate_source").into());
    }
    let mut candidate = counts.to_vec();
    candidate[source_index] = Some(samples);
    count_inventory(scenarios, &candidate, false, check)?;
    check()?;
    Ok(source_index)
}

fn count_inventory(
    scenarios: &[ValidationDependencyScenario],
    counts: &[Option<usize>],
    require_complete: bool,
    check: Check<'_>,
) -> Result<(usize, usize)> {
    let rules = ValidationRules::baseline();
    let mut registered = 0;
    let mut declared = 0;
    for count in counts {
        check()?;
        match count {
            Some(n) if *n <= rules.maximum_samples => {
                registered = budget(rules.maximum_total_samples, &[registered, *n])?;
            }
            Some(_) => return Err(capacity("validation_dependency_source_samples").into()),
            None if require_complete => {
                return Err(conflict("validation_dependency_missing_source").into());
            }
            None => {}
        }
    }
    for scenario in scenarios {
        check()?;
        let index = match scenario.binding {
            ValidationDependencyScenarioBinding::Actual { source_index }
            | ValidationDependencyScenarioBinding::ReusedMain { source_index } => source_index,
            ValidationDependencyScenarioBinding::NoAlternativeSelected => continue,
        };
        let count = counts
            .get(index)
            .ok_or_else(|| conflict("validation_dependency_source_index"))?;
        declared = budget(rules.maximum_total_samples, &[declared, count.unwrap_or(0)])?;
    }
    check()?;
    Ok((registered, declared))
}

#[cfg(test)]
#[path = "validation_dependency_inventory_tests.rs"]
mod tests;
