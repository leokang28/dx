//! Prepare complete immutable inputs; persistence and execution ownership are separate boundaries.
use super::{
    comparison_samples::size,
    comparison_summary_preparation::budget,
    error::Result,
    validation_dependencies::ValidationDependencySource,
    validation_dependency_inventory::{
        ValidationDependencyScenario, ValidationDependencyScenarioBinding,
    },
    validation_evaluation_pages::{
        ValidationEvaluationContinuation, ValidationEvaluationPage, ValidationEvaluationProgress,
        ValidationEvaluationScan,
    },
    validation_evaluation_source::ValidationEvaluationSource,
    validation_input_document::{self, ValidationStoredInputBody, ValidationStoredInputPage},
    validation_input_reads::{VerifiedValidationInputPage, VerifiedValidationInputs},
};
use crate::domain::{
    policy::content_hash, state_inputs::conflict, validation_rules::ValidationRules,
};
use serde::{Deserialize, Serialize};
use uuid::Uuid;

pub(super) const PAGE_VERSION: &str = "m4-validation-frozen-input-v1";
pub(super) const SCAN_VERSION: &str = "m4-validation-frozen-input-scan-v1";
const SCRATCH: usize = 32 * 1024;
type Check<'a> = &'a (dyn Fn() -> Result<()> + Sync);

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Identity {
    protocol_id: Uuid,
    protocol_hash: String,
    parent_plan_hash: String,
    source_index: usize,
    scenario_id: String,
    source_hash: String,
    dependency_hash: String,
}

fn canonical_source(
    scenarios: &[ValidationDependencyScenario],
    id: &str,
    index: usize,
) -> Result<()> {
    if !scenarios.iter().any(|s| {
        s.scenario_id == id
            && s.binding
                == ValidationDependencyScenarioBinding::Actual {
                    source_index: index,
                }
    }) {
        return Err(conflict("validation_frozen_canonical_source").into());
    }
    Ok(())
}

impl Identity {
    pub(super) fn from_inputs(inputs: &VerifiedValidationInputs) -> Result<Self> {
        let parent = inputs.registration().document().parent();
        canonical_source(
            parent.scenarios(),
            inputs.scenario_id(),
            inputs.source_index(),
        )?;
        Ok(Self {
            protocol_id: inputs.registration().job().id,
            protocol_hash: parent.protocol_hash().into(),
            parent_plan_hash: parent.content_hash().into(),
            source_index: inputs.source_index(),
            scenario_id: inputs.scenario_id().into(),
            source_hash: inputs.source_hash().into(),
            dependency_hash: inputs.dependency_hash().into(),
        })
    }
    fn check_page(
        &self,
        id: Uuid,
        protocol: &str,
        scenario: &str,
        index: usize,
        source: &str,
    ) -> Result<()> {
        if self.protocol_id != id
            || self.protocol_hash != protocol
            || self.scenario_id != scenario
            || self.source_index != index
            || self.source_hash != source
        {
            return Err(conflict("validation_frozen_page_identity").into());
        }
        Ok(())
    }
}

/// All rows and components, with the actual original publication and dependency root.
/// This value grants no publication receipt or first-use eligibility.
/// ```compile_fail
/// let _: dx::application::validation_input_preparation::PreparedValidationInputPage = serde_json::from_str("{}").unwrap();
/// ```
/// ```compile_fail
/// fn change(page: &mut dx::application::validation_input_preparation::PreparedValidationInputPage) {
///     let _row = &mut page.evaluation().rows()[0];
/// }
/// ```
#[derive(Debug, Serialize)]
pub struct PreparedValidationInputPage {
    version: &'static str,
    identity: Identity,
    first_sample: usize,
    evaluation: ValidationEvaluationPage,
    content_hash: String,
    #[serde(skip)]
    retained: usize,
}
impl PreparedValidationInputPage {
    pub(super) fn matches_inputs(&self, inputs: &VerifiedValidationInputs) -> Result<()> {
        if self.identity != Identity::from_inputs(inputs)? {
            return Err(conflict("validation_input_commit_identity").into());
        }
        Ok(())
    }
    pub fn protocol_id(&self) -> Uuid {
        self.identity.protocol_id
    }
    pub fn source_index(&self) -> usize {
        self.identity.source_index
    }
    pub fn first_sample(&self) -> usize {
        self.first_sample
    }
    pub fn evaluation(&self) -> &ValidationEvaluationPage {
        &self.evaluation
    }
    pub fn content_hash(&self) -> &str {
        &self.content_hash
    }
    pub fn retained_bytes(&self) -> usize {
        self.retained
    }

    /// Recheck complete saved data against actual originals; this is not a physical receipt.
    /// `reserved` excludes this prepared value and the saved text, and includes all other held data.
    pub fn verify_saved(
        &self,
        saved: &ValidationStoredInputPage<'_>,
        reserved: usize,
        check: Check<'_>,
    ) -> Result<()> {
        check()?;
        saved
            .body
            .check_source(self.protocol_id(), self.source_index())?;
        if saved.comparison_job_id != self.evaluation.publication().job_id
            || saved.ordinal != self.evaluation.ordinal()
            || saved.first_sample != self.first_sample
            || saved.sample_count != self.evaluation.rows().len()
        {
            return Err(conflict("validation_saved_input_coordinates").into());
        }
        validation_input_document::verify(
            &saved.body,
            self,
            &self.content_hash,
            self.retained,
            reserved,
            validation_input_document::InputDocumentKind::Page,
            check,
        )
    }
}

/// Only a complete ordered preparation can produce this denominator, including actual zero.
/// ```compile_fail
/// let _: dx::application::validation_input_preparation::PreparedValidationInputScan = serde_json::from_str("{}").unwrap();
/// ```
#[derive(Debug, Serialize)]
pub struct PreparedValidationInputScan {
    version: &'static str,
    identity: Identity,
    scan: ValidationEvaluationScan,
    content_hash: String,
}
impl PreparedValidationInputScan {
    pub(super) fn matches_inputs(&self, inputs: &VerifiedValidationInputs) -> Result<()> {
        if self.identity != Identity::from_inputs(inputs)? {
            return Err(conflict("validation_input_commit_identity").into());
        }
        Ok(())
    }
    pub fn scan(&self) -> &ValidationEvaluationScan {
        &self.scan
    }
    pub fn content_hash(&self) -> &str {
        &self.content_hash
    }

    /// Recheck the complete original denominator. Physical completeness is a repository obligation.
    pub fn verify_saved(
        &self,
        saved: &ValidationStoredInputBody<'_>,
        reserved: usize,
        check: Check<'_>,
    ) -> Result<()> {
        check()?;
        saved.check_source(self.identity.protocol_id, self.identity.source_index)?;
        let retained = size(self, ValidationRules::baseline().maximum_frozen_bytes)? + SCRATCH;
        validation_input_document::verify(
            saved,
            self,
            &self.content_hash,
            retained,
            reserved,
            validation_input_document::InputDocumentKind::Scan,
            check,
        )
    }
}

/// Borrows the already verified originals; it neither gathers all pages nor copies the source.
pub struct ValidationInputPreparation<'s, 'a> {
    progress: ValidationEvaluationProgress<'s, 'a>,
    dependencies: &'s ValidationDependencySource<'a>,
    identity: Identity,
    retained: usize,
}

/// Complete original evaluation prefix, owned independently of its read session.
/// ```compile_fail
/// let _: dx::application::validation_input_preparation::ValidationInputContinuation = serde_json::from_str("{}").unwrap();
/// ```
#[derive(Serialize)]
pub struct ValidationInputContinuation {
    version: &'static str,
    identity: Identity,
    progress: ValidationEvaluationContinuation,
}
impl ValidationInputContinuation {
    pub fn accepted_pages(&self) -> usize {
        self.progress.accepted_pages()
    }
    pub fn retained_bytes(&self) -> Result<usize> {
        let maximum = ValidationRules::baseline().maximum_frozen_bytes;
        budget(
            maximum,
            &[
                size(&self.identity, maximum)?,
                self.progress.retained_bytes()?,
                SCRATCH,
            ],
        )
    }
    pub fn resume<'s, 'a>(
        self,
        inputs: &VerifiedValidationInputs,
        source: &'s ValidationEvaluationSource<'a>,
        dependencies: &'s ValidationDependencySource<'a>,
        reserved: usize,
        check: Check<'_>,
    ) -> Result<ValidationInputPreparation<'s, 'a>> {
        check()?;
        let maximum = source.rules.maximum_frozen_bytes;
        budget(
            maximum,
            &[
                dependencies.working_bytes()?,
                reserved,
                self.retained_bytes()?,
            ],
        )?;
        if self.identity != Identity::from_inputs(inputs)?
            || source.scenario_id() != inputs.scenario_id()
            || source.source_scenario_id() != inputs.scenario_id()
            || source.content_hash() != inputs.source_hash()
            || dependencies.source_hash() != inputs.source_hash()
            || dependencies.content_hash() != inputs.dependency_hash()
        {
            return Err(conflict("validation_input_continuation_originals").into());
        }
        let retained = budget(maximum, &[size(&self.identity, maximum)?, SCRATCH])?;
        let progress = self.progress.resume(
            source,
            budget(
                maximum,
                &[reserved, dependencies.retained_bytes(), retained],
            )?,
            check,
        )?;
        check()?;
        Ok(ValidationInputPreparation {
            progress,
            dependencies,
            identity: self.identity,
            retained,
        })
    }
}
impl<'s, 'a> ValidationInputPreparation<'s, 'a> {
    pub fn into_continuation(
        self,
        reserved: usize,
        check: Check<'_>,
    ) -> Result<ValidationInputContinuation> {
        let held = budget(
            ValidationRules::baseline().maximum_frozen_bytes,
            &[reserved, self.retained, self.dependencies.retained_bytes()],
        )?;
        let progress = self.progress.into_continuation(held, check)?;
        check()?;
        Ok(ValidationInputContinuation {
            version: "m4-validation-input-continuation-v1",
            identity: self.identity,
            progress,
        })
    }
    pub fn new(
        inputs: &VerifiedValidationInputs,
        source: &'s ValidationEvaluationSource<'a>,
        dependencies: &'s ValidationDependencySource<'a>,
        reserved: usize,
        check: Check<'_>,
    ) -> Result<Self> {
        check()?;
        let identity = Identity::from_inputs(inputs)?;
        if source.scenario_id() != inputs.scenario_id()
            || source.source_scenario_id() != inputs.scenario_id()
            || source.content_hash() != inputs.source_hash()
            || dependencies.source_hash() != inputs.source_hash()
            || dependencies.content_hash() != inputs.dependency_hash()
        {
            return Err(conflict("validation_frozen_originals").into());
        }
        let maximum = source.rules.maximum_frozen_bytes;
        let retained = budget(maximum, &[size(&identity, maximum)?, SCRATCH])?;
        budget(
            maximum,
            &[dependencies.working_bytes()?, reserved, retained],
        )?;
        let progress = ValidationEvaluationProgress::new(source)?;
        check()?;
        Ok(Self {
            progress,
            dependencies,
            identity,
            retained,
        })
    }

    pub fn accepted_pages(&self) -> usize {
        self.progress.accepted_pages()
    }
    /// Additional workspace beyond the borrowed source and complete dependency proof.
    pub fn retained_bytes(&self) -> usize {
        self.retained
    }

    pub fn accept(
        &mut self,
        page: &VerifiedValidationInputPage,
        reserved: usize,
        check: Check<'_>,
    ) -> Result<PreparedValidationInputPage> {
        self.accept_with(page, reserved, check, |prepared, _| Ok(prepared))
    }

    /// Restore one saved page without advancing either original counter on any failure.
    /// The saved text is charged in addition to `reserved`; this does not establish publication.
    pub fn accept_saved(
        &mut self,
        page: &VerifiedValidationInputPage,
        saved: &ValidationStoredInputPage<'_>,
        reserved: usize,
        check: Check<'_>,
    ) -> Result<PreparedValidationInputPage> {
        let text_bytes = saved.body.content.capacity();
        let held = budget(
            ValidationRules::baseline().maximum_frozen_bytes,
            &[reserved, text_bytes],
        )?;
        self.accept_with(page, held, check, |prepared, held| {
            let other = held
                .checked_sub(text_bytes)
                .ok_or_else(|| conflict("validation_saved_input_workspace"))?;
            prepared.verify_saved(saved, other, check)?;
            Ok(prepared)
        })
    }

    fn accept_with(
        &mut self,
        page: &VerifiedValidationInputPage,
        reserved: usize,
        check: Check<'_>,
        finalize: impl FnOnce(PreparedValidationInputPage, usize) -> Result<PreparedValidationInputPage>,
    ) -> Result<PreparedValidationInputPage> {
        check()?;
        self.identity.check_page(
            page.protocol_id(),
            page.protocol_hash(),
            page.scenario_id(),
            page.source_index(),
            page.source_hash(),
        )?;
        let maximum = ValidationRules::baseline().maximum_frozen_bytes;
        let extra = budget(
            maximum,
            &[reserved, self.retained, self.dependencies.retained_bytes()],
        )?;
        let identity = &self.identity;
        let dependencies = self.dependencies;
        self.progress.accept_with(
            page.input(),
            page.prediction(),
            page.publication(),
            extra,
            check,
            |evaluation, held| {
                let other = held
                    .checked_sub(dependencies.working_bytes()?)
                    .ok_or_else(|| conflict("validation_frozen_workspace"))?;
                dependencies.verify_page(&evaluation, other, check)?;
                let first_sample = evaluation
                    .rows()
                    .first()
                    .ok_or_else(|| conflict("validation_frozen_empty_page"))?
                    .original()
                    .ordinal;
                // The original immutable page root already binds the complete body. Hashing
                // its root avoids allocating another JSON tree containing all original rows.
                budget(
                    maximum,
                    &[
                        held,
                        size(&evaluation, maximum)?,
                        size(identity, maximum)?,
                        SCRATCH,
                    ],
                )?;
                let hash = content_hash(&(
                    PAGE_VERSION,
                    identity,
                    first_sample,
                    evaluation.content_hash(),
                ))?;
                let retained = budget(
                    maximum,
                    &[
                        size(&evaluation, maximum)?,
                        size(identity, maximum)?,
                        SCRATCH,
                    ],
                )?;
                budget(maximum, &[held, retained])?;
                let prepared = PreparedValidationInputPage {
                    version: PAGE_VERSION,
                    identity: identity.clone(),
                    first_sample,
                    evaluation,
                    content_hash: hash,
                    retained,
                };
                finalize(prepared, held)
            },
        )
    }

    pub fn finish(self, reserved: usize, check: Check<'_>) -> Result<PreparedValidationInputScan> {
        check()?;
        budget(
            ValidationRules::baseline().maximum_frozen_bytes,
            &[
                self.dependencies.working_bytes()?,
                reserved,
                self.retained,
                SCRATCH,
            ],
        )?;
        let scan = self.progress.finish(check)?;
        let content_hash = content_hash(&(SCAN_VERSION, &self.identity, &scan))?;
        check()?;
        Ok(PreparedValidationInputScan {
            version: SCAN_VERSION,
            identity: self.identity,
            scan,
            content_hash,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn one_canonical_input_per_actual_source_threshold_reuses_and_unselected_stays_absent() {
        use ValidationDependencyScenarioBinding::*;
        let scenarios: Vec<_> = [
            ("main", Actual { source_index: 0 }),
            ("window", Actual { source_index: 1 }),
            ("threshold", ReusedMain { source_index: 0 }),
            ("unselected", NoAlternativeSelected),
        ]
        .into_iter()
        .map(|(id, binding)| ValidationDependencyScenario {
            scenario_id: id.into(),
            fold_id: "fold".into(),
            binding,
        })
        .collect();
        for (id, index) in [("main", 0), ("window", 1)] {
            canonical_source(&scenarios, id, index).unwrap();
        }
        for (id, index) in [
            ("main", 1),
            ("window", 0),
            ("threshold", 0),
            ("unselected", 0),
            ("missing", 0),
        ] {
            assert_eq!(
                canonical_source(&scenarios, id, index).unwrap_err().code(),
                "context_conflict"
            );
        }
    }

    #[test]
    fn same_source_body_cannot_substitute_parent_protocol_scenario_or_coordinate() {
        let identity = Identity {
            protocol_id: Uuid::from_u128(1),
            protocol_hash: "a".repeat(64),
            parent_plan_hash: "b".repeat(64),
            source_index: 0,
            scenario_id: "main".into(),
            source_hash: "c".repeat(64),
            dependency_hash: "d".repeat(64),
        };
        identity
            .check_page(
                identity.protocol_id,
                &identity.protocol_hash,
                "main",
                0,
                &identity.source_hash,
            )
            .unwrap();
        for case in 0..5 {
            let mut changed = identity.clone();
            match case {
                0 => changed.protocol_id = Uuid::from_u128(2),
                1 => changed.protocol_hash = "e".repeat(64),
                2 => changed.scenario_id = "threshold".into(),
                3 => changed.source_index = 1,
                _ => changed.source_hash = "f".repeat(64),
            }
            assert_eq!(
                identity
                    .check_page(
                        changed.protocol_id,
                        &changed.protocol_hash,
                        &changed.scenario_id,
                        changed.source_index,
                        &changed.source_hash
                    )
                    .unwrap_err()
                    .code(),
                "context_conflict"
            );
        }
    }
}
