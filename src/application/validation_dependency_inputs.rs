//! Complete compact originals and failures, recovered alongside the original statistics plan.
use super::{
    comparison_summary_preparation::budget,
    error::Result,
    validation_dependency_inventory::{
        ValidationDependencyCollector, ValidationDependencyInventory, ValidationDependencyScenario,
        ValidationDependencyScenarioBinding, layout,
    },
    validation_dependency_projection::ValidationDependencyProjection,
    validation_evaluation_source::ValidationEvaluationSource,
    validation_manifest::ValidationManifest,
    validation_planning_failure::ValidationPlanningFailure,
    validation_registered_sources::RegistrationSourceCheck,
    validation_statistics_registration::{
        ValidationStatisticsQuery, ValidationStatisticsRegistration,
    },
};
use crate::domain::{
    policy::content_hash, state_inputs::conflict, validation_rules::ValidationRules,
};
use serde::Serialize;

pub trait ValidationDependencyInputRepository: Sync {
    fn validation_dependency_inputs(
        &self,
        query: ValidationStatisticsQuery<'_>,
        check: RegistrationSourceCheck<'_>,
    ) -> impl Future<Output = Result<VerifiedValidationDependencyInputs>> + Send;
}

#[derive(Serialize)]
pub struct ValidationDependencyInputFailure {
    source_index: usize,
    failure: Box<ValidationPlanningFailure>,
}
impl ValidationDependencyInputFailure {
    pub fn source_index(&self) -> usize {
        self.source_index
    }
    pub fn failure(&self) -> &ValidationPlanningFailure {
        &self.failure
    }
}

/// One complete physical read, including failed sources. Reading does not publish
/// CompleteDependencies or grant an execution lease.
/// ```compile_fail
/// let _: dx::application::validation_dependency_inputs::VerifiedValidationDependencyInputs = serde_json::from_str("{}").unwrap();
/// ```
pub struct VerifiedValidationDependencyInputs {
    statistics: ValidationStatisticsRegistration,
    sources: DependencyInputBuilder,
    retained: usize,
}
impl VerifiedValidationDependencyInputs {
    pub fn statistics(&self) -> &ValidationStatisticsRegistration {
        &self.statistics
    }
    pub fn failures(&self) -> &[ValidationDependencyInputFailure] {
        &self.sources.failures
    }
    pub fn retained_bytes(&self) -> usize {
        self.retained
    }

    /// A terminal failure makes the complete graph unavailable; a successful empty source
    /// still has a complete inventory. Other live objects must be included in `reserved`.
    pub fn inventory(
        &self,
        reserved: usize,
        check: RegistrationSourceCheck<'_>,
    ) -> Result<Option<ValidationDependencyInventory<'_>>> {
        check()?;
        if !self.sources.failures.is_empty() {
            return Ok(None);
        }
        let other = budget(
            ValidationRules::baseline().maximum_frozen_bytes,
            &[reserved, self.inventory_owner_bytes()?],
        )?;
        self.sources.collector.finish(other, check).map(Some)
    }

    /// The inventory already charges its borrowed collector; other owned input metadata is extra.
    pub(super) fn inventory_owner_bytes(&self) -> Result<usize> {
        self.retained
            .checked_sub(self.sources.collector.retained_bytes()?)
            .ok_or_else(|| conflict("validation_dependency_input_workspace").into())
    }

    /// Full compact bodies, not just source hashes. Only the physical reader constructs them.
    pub fn contents(&self) -> impl Serialize + '_ {
        &self.sources
    }

    pub(crate) fn from_actual(
        statistics: ValidationStatisticsRegistration,
        sources: DependencyInputBuilder,
        check: RegistrationSourceCheck<'_>,
    ) -> Result<Self> {
        check()?;
        complete(
            sources.next_source,
            sources.source_count,
            sources.collector.accepted_sources(),
            sources.failures.len(),
            statistics.source_count(),
        )?;
        let retained = budget(
            ValidationRules::baseline().maximum_frozen_bytes,
            &[
                statistics.retained_bytes(),
                sources.retained_bytes()?,
                std::mem::size_of::<Self>(),
            ],
        )?;
        check()?;
        Ok(Self {
            statistics,
            sources,
            retained,
        })
    }
}

#[derive(Serialize)]
pub(crate) struct DependencyInputBuilder {
    version: &'static str,
    manifest_hash: String,
    collector: ValidationDependencyCollector,
    failures: Vec<ValidationDependencyInputFailure>,
    #[serde(skip)]
    scenarios: Vec<ValidationDependencyScenario>,
    #[serde(skip)]
    next_source: usize,
    #[serde(skip)]
    source_count: usize,
}
impl DependencyInputBuilder {
    pub(crate) fn new(
        manifest: &ValidationManifest,
        reserved: usize,
        check: RegistrationSourceCheck<'_>,
    ) -> Result<Self> {
        let collector = ValidationDependencyCollector::new(manifest, reserved, check)?;
        let (scenarios, source_count) = layout(manifest, check)?;
        let out = Self {
            version: "m4-validation-dependency-inputs-v1",
            manifest_hash: content_hash(&manifest.normalized()?)?,
            collector,
            failures: vec![],
            scenarios,
            next_source: 0,
            source_count,
        };
        budget(
            ValidationRules::baseline().maximum_frozen_bytes,
            &[reserved, out.retained_bytes()?],
        )?;
        check()?;
        Ok(out)
    }
    pub(crate) fn retained_bytes(&self) -> Result<usize> {
        let mut bytes = budget(
            ValidationRules::baseline().maximum_frozen_bytes,
            &[
                self.collector.retained_bytes()?,
                super::comparison_samples::size(
                    &self.scenarios,
                    ValidationRules::baseline().maximum_request_bytes,
                )?,
                65536,
            ],
        )?;
        for f in &self.failures {
            bytes = budget(
                ValidationRules::baseline().maximum_frozen_bytes,
                &[bytes, f.failure.retained_bytes(), 128],
            )?;
        }
        Ok(bytes)
    }
    fn slot(&self, ordinal: usize, scenario: &str) -> Result<()> {
        if ordinal != self.next_source
            || ordinal >= self.source_count
            || !self.scenarios.iter().any(|s| {
                s.scenario_id == scenario
                    && s.binding
                        == (ValidationDependencyScenarioBinding::Actual {
                            source_index: ordinal,
                        })
            })
        {
            return Err(conflict("validation_dependency_input_source_order").into());
        }
        Ok(())
    }
    pub(crate) fn published(
        &mut self,
        ordinal: usize,
        source: &ValidationEvaluationSource<'_>,
        projection: ValidationDependencyProjection,
        reserved: usize,
        check: RegistrationSourceCheck<'_>,
    ) -> Result<()> {
        self.slot(ordinal, source.scenario_id())?;
        let extra = self.retained_bytes()? - self.collector.retained_bytes()?;
        self.collector.accept(
            source,
            projection,
            budget(
                ValidationRules::baseline().maximum_frozen_bytes,
                &[reserved, extra],
            )?,
            check,
        )?;
        self.next_source += 1;
        Ok(())
    }
    pub(crate) fn failed(
        &mut self,
        ordinal: usize,
        failure: Box<ValidationPlanningFailure>,
        reserved: usize,
        check: RegistrationSourceCheck<'_>,
    ) -> Result<()> {
        check()?;
        self.slot(ordinal, failure.scenario_id())?;
        if failure.manifest_hash() != self.manifest_hash {
            return Err(conflict("validation_dependency_input_failure_manifest").into());
        }
        budget(
            ValidationRules::baseline().maximum_frozen_bytes,
            &[
                reserved,
                self.retained_bytes()?,
                failure.retained_bytes(),
                128,
            ],
        )?;
        check()?;
        self.failures.push(ValidationDependencyInputFailure {
            source_index: ordinal,
            failure,
        });
        self.next_source += 1;
        Ok(())
    }
}
fn complete(
    next: usize,
    total: usize,
    published: usize,
    failed: usize,
    physical: usize,
) -> Result<()> {
    if total == 0
        || total > 16
        || next != total
        || physical != total
        || published.checked_add(failed) != Some(total)
    {
        return Err(conflict("validation_dependency_input_complete_sources").into());
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn all_original_slots_are_required_even_when_a_source_failed() {
        complete(3, 3, 2, 1, 3).unwrap();
        complete(3, 3, 3, 0, 3).unwrap();
        complete(3, 3, 0, 3, 3).unwrap();
        for values in [
            (2, 3, 2, 0, 3),
            (3, 3, 2, 0, 3),
            (3, 3, 2, 1, 2),
            (0, 0, 0, 0, 0),
            (17, 17, 17, 0, 17),
            (3, 3, usize::MAX, 1, 3),
        ] {
            assert_eq!(
                complete(values.0, values.1, values.2, values.3, values.4)
                    .unwrap_err()
                    .code(),
                "context_conflict"
            );
        }
    }
}
