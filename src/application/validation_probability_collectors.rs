//! Original collectors share borrowed calibrations once; each current mapped page stays consumable.
use super::*;
use crate::application::{
    validation_calibration::ValidationCalibrationPopulation,
    validation_component_probability::{
        ValidationComponentProbabilityCollector, ValidationComponentProbabilityPage,
        ValidationComponentProbabilityPopulation,
    },
    validation_evaluation_pages::{ValidationEvaluationPage, ValidationEvaluationScan},
    validation_evaluation_source::ValidationEvaluationSource,
    validation_probability_source::{
        ValidationProbabilityCollector, ValidationProbabilityEvaluationPage,
        ValidationProbabilityPopulation,
    },
};
use std::collections::BTreeMap;
type Pair = (ValidationComponent, ValidationComponent);

struct Single<'a, 'o> {
    collector: ValidationComponentProbabilityCollector<'a, 'o>,
    borrowed: usize,
}
struct Paired<'a, 'o> {
    collector: ValidationProbabilityCollector<'a, 'o>,
    borrowed: usize,
    scopes: Vec<usize>,
}
pub(super) struct ProbabilityCollectors<'a, 'o> {
    single: Vec<Single<'a, 'o>>,
    pairs: Vec<Paired<'a, 'o>>,
}
#[derive(Debug, Serialize)]
pub(super) struct PairResult {
    pub scope_indices: Vec<usize>,
    pub original_policy: ValidationProbabilityPopulation,
}
impl<'a, 'o> ProbabilityCollectors<'a, 'o> {
    pub fn new(
        source: &'a ValidationEvaluationSource<'o>,
        original: &'a RestoredValidationSourceCalibrations,
        pairs: BTreeMap<Pair, Vec<usize>>,
        common: usize,
        check: RegistrationSourceCheck<'_>,
    ) -> Result<Self> {
        check()?;
        if original.calibrations().len() != ValidationComponent::ALL.len()
            || original
                .calibrations()
                .iter()
                .zip(ValidationComponent::ALL)
                .any(|(c, expected)| c.prepared().component() != expected)
        {
            return Err(conflict("validation_probability_calibration_components").into());
        }
        let find = |component| -> Result<&'a ValidationCalibrationPopulation> {
            original
                .calibrations()
                .iter()
                .find(|c| c.prepared().component() == component)
                .map(|c| c.prepared().calibration())
                .ok_or_else(|| conflict("validation_probability_calibration_component").into())
        };
        let mut result = Self {
            single: Vec::with_capacity(8),
            pairs: Vec::with_capacity(pairs.len()),
        };
        for c in original.calibrations() {
            check()?;
            let calibration = c.prepared().calibration();
            let borrowed = calibration.retained_bytes();
            let extra = other(common, result.owned_bytes()?, 0, borrowed)?;
            let collector =
                ValidationComponentProbabilityCollector::new(source, calibration, extra, check)?;
            result.single.push(Single {
                collector,
                borrowed,
            });
        }
        for ((candidate, baseline), scopes) in pairs {
            check()?;
            let a = find(candidate)?;
            let b = find(baseline)?;
            let borrowed = space(&[a.retained_bytes(), b.retained_bytes()])?;
            let extra = other(common, result.owned_bytes()?, 0, borrowed)?;
            let collector = ValidationProbabilityCollector::new(source, a, b, extra, check)?;
            result.pairs.push(Paired {
                collector,
                borrowed,
                scopes,
            });
        }
        space(&[
            source.reserved,
            source.retained,
            common,
            result.owned_bytes()?,
        ])?;
        check()?;
        Ok(result)
    }
    pub fn component_count(&self) -> usize {
        self.single.len()
    }
    pub fn pair_count(&self) -> usize {
        self.pairs.len()
    }
    /// Calibrations are charged by the caller's complete restored source, never per contrast.
    pub fn owned_bytes(&self) -> Result<usize> {
        let mut total = SCRATCH;
        for entry in &self.single {
            total = space(&[
                total,
                owned(entry.collector.retained_bytes()?, entry.borrowed)?,
            ])?;
        }
        for entry in &self.pairs {
            total = space(&[
                total,
                owned(entry.collector.retained_bytes()?, entry.borrowed)?,
                entry.scopes.capacity() * std::mem::size_of::<usize>(),
            ])?;
        }
        Ok(total)
    }
    pub fn component_page<'p>(
        &mut self,
        index: usize,
        page: &'p ValidationEvaluationPage,
        common: usize,
        check: RegistrationSourceCheck<'_>,
    ) -> Result<ValidationComponentProbabilityPage<'p>> {
        let total = self.owned_bytes()?;
        let entry = &mut self.single[index];
        let retained = owned(entry.collector.retained_bytes()?, entry.borrowed)?;
        entry
            .collector
            .accept(page, other(common, total, retained, entry.borrowed)?, check)
    }
    pub fn paired_page<'p>(
        &mut self,
        index: usize,
        page: &'p ValidationEvaluationPage,
        common: usize,
        check: RegistrationSourceCheck<'_>,
    ) -> Result<ValidationProbabilityEvaluationPage<'p>> {
        let total = self.owned_bytes()?;
        let entry = &mut self.pairs[index];
        let retained = owned(entry.collector.retained_bytes()?, entry.borrowed)?;
        entry
            .collector
            .accept(page, other(common, total, retained, entry.borrowed)?, check)
    }
    pub fn finish(
        &self,
        scan: &ValidationEvaluationScan,
        common: usize,
        check: RegistrationSourceCheck<'_>,
    ) -> Result<(
        Vec<ValidationComponentProbabilityPopulation>,
        Vec<PairResult>,
        usize,
    )> {
        let mut components = Vec::with_capacity(self.single.len());
        let mut pairs = Vec::with_capacity(self.pairs.len());
        let total = self.owned_bytes()?;
        let mut output = SCRATCH;
        for entry in &self.single {
            check()?;
            let retained = owned(entry.collector.retained_bytes()?, entry.borrowed)?;
            let extra = other(space(&[common, output])?, total, retained, entry.borrowed)?;
            let result = entry.collector.finish(scan, extra, check)?;
            output = space(&[
                output,
                4 * size(&result, ValidationRules::baseline().maximum_frozen_bytes)?,
                SCRATCH,
            ])?;
            space(&[common, total, output])?;
            components.push(result);
        }
        for entry in &self.pairs {
            check()?;
            let retained = owned(entry.collector.retained_bytes()?, entry.borrowed)?;
            let extra = other(space(&[common, output])?, total, retained, entry.borrowed)?;
            let result = entry.collector.finish(scan, extra, check)?;
            output = space(&[
                output,
                4 * size(&result, ValidationRules::baseline().maximum_frozen_bytes)?,
                entry.scopes.len() * std::mem::size_of::<usize>(),
                SCRATCH,
            ])?;
            space(&[common, total, output])?;
            pairs.push(PairResult {
                scope_indices: entry.scopes.clone(),
                original_policy: result,
            });
        }
        check()?;
        Ok((components, pairs, output))
    }
}
fn owned(retained: usize, borrowed: usize) -> Result<usize> {
    retained
        .checked_sub(borrowed)
        .ok_or_else(|| conflict("validation_probability_shared_workspace").into())
}
fn other(common: usize, total: usize, current: usize, borrowed: usize) -> Result<usize> {
    // The selected collector includes its own state and borrowed calibration internally.
    space(&[owned(common, borrowed)?, owned(total, current)?])
}
