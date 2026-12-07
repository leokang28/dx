//! Untrusted storage representation; it cannot create a fresh actual-source work plan.
use super::*;

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ComparisonWorkPlanRecord {
    pub(crate) version: String,
    pub(crate) request_hash: String,
    pub(crate) build_fingerprint: String,
    pub(crate) range_hash: String,
    pub(crate) feature_ledger_hash: String,
    pub(crate) cohort_ledger_hash: String,
    pub(crate) model_schema_hash: String,
    pub(crate) registered_samples: usize,
    pub(crate) input_pages: Vec<ComparisonInputPage>,
    pub(crate) units: Vec<ComparisonWorkUnit>,
    pub(crate) content_hash: String,
}

impl From<ComparisonWorkPlan> for ComparisonWorkPlanRecord {
    fn from(plan: ComparisonWorkPlan) -> Self {
        Self {
            version: plan.version,
            request_hash: plan.request_hash,
            build_fingerprint: plan.build_fingerprint,
            range_hash: plan.range_hash,
            feature_ledger_hash: plan.feature_ledger_hash,
            cohort_ledger_hash: plan.cohort_ledger_hash,
            model_schema_hash: plan.model_schema_hash,
            registered_samples: plan.registered_samples,
            input_pages: plan.input_pages,
            units: plan.units,
            content_hash: plan.content_hash,
        }
    }
}

impl ComparisonWorkPlanRecord {
    /// Only intrinsic shape/determinism. The frozen header binds the database root and origin.
    pub(crate) fn validate(
        &self,
        rules: &ComparisonRules,
        temporary: usize,
        check: &dyn Fn() -> Result<()>,
    ) -> Result<()> {
        check_count(self.registered_samples, rules)?;
        if self.version != COMPARISON_WORK_VERSION
            || [
                &self.request_hash,
                &self.build_fingerprint,
                &self.range_hash,
                &self.feature_ledger_hash,
                &self.cohort_ledger_hash,
                &self.model_schema_hash,
                &self.content_hash,
            ]
            .iter()
            .any(|s| !digest(s))
            || self.input_pages.len() > rules.maximum_batches
            || self.units.len() > rules.maximum_work_units
        {
            return Err(conflict("comparison_work_record").into());
        }
        // Reserve the clone plus the deterministically recomputed unit vector.
        size(&(self, self), temporary)?;
        check()?;
        let mut unsigned = self.clone();
        unsigned.content_hash = "0".repeat(64);
        if content_hash(&unsigned)? != self.content_hash {
            return Err(conflict("comparison_work_record_hash").into());
        }
        let units = std::mem::take(&mut unsigned.units);
        let identity = content_hash(&unsigned)?;
        let remaining = temporary
            .checked_sub(size(&(&unsigned, &units), temporary)?)
            .and_then(|n| n.checked_sub(3))
            .ok_or_else(capacity)?;
        let expected = schedule(
            &identity,
            self.registered_samples,
            &self.input_pages,
            rules,
            remaining,
            check,
        )?;
        if expected != units {
            return Err(conflict("comparison_work_record_units").into());
        }
        check()
    }

    pub fn content_hash(&self) -> &str {
        &self.content_hash
    }
    pub fn input_pages(&self) -> &[ComparisonInputPage] {
        &self.input_pages
    }
    pub fn units(&self) -> &[ComparisonWorkUnit] {
        &self.units
    }
    pub fn registered_samples(&self) -> usize {
        self.registered_samples
    }
}

#[cfg(test)]
#[path = "comparison_work_record_tests.rs"]
mod tests;
