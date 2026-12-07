//! Fixed publication inventory. Visibility never changes the original label clocks.
use super::{
    comparison_cohorts::ComparisonCohortSummary,
    comparison_request::ComparisonRequest,
    comparison_runs::ComparisonRegistration,
    comparison_samples::size,
    comparison_work_plan::{ComparisonWorkKind, ComparisonWorkPlanRecord, ComparisonWorkUnit},
    error::Result,
    research_queries::ResearchView,
};
use crate::domain::{
    comparison_rules::ComparisonRules, episode_contract::digest, policy::content_hash,
    state_inputs::conflict, time::validate_timestamp,
};
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use uuid::Uuid;

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ComparisonViewRequest {
    pub job_id: Uuid,
    pub read_as_of: DateTime<Utc>,
    /// Number of complete units, including Summary; None selects once at read time.
    pub through_units: Option<usize>,
}
impl ComparisonViewRequest {
    pub fn validate(&self) -> Result<()> {
        validate_timestamp(self.read_as_of, "comparison_read_as_of")?;
        if self.job_id.is_nil()
            || self
                .through_units
                .is_some_and(|n| n > ComparisonRules::baseline().maximum_work_units)
        {
            return Err(conflict("comparison_view_request").into());
        }
        Ok(())
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ComparisonReadContext {
    pub job_id: Uuid,
    pub read_as_of: DateTime<Utc>,
    pub registered_at: DateTime<Utc>,
    pub build_fingerprint: String,
    pub business_hash: String,
    pub header_hash: String,
    pub rule_hash: String,
    pub through_units: usize,
    pub view_hash: String,
}
impl ComparisonReadContext {
    pub fn validate(&self) -> Result<()> {
        self.request_shape().validate()?;
        validate_timestamp(self.registered_at, "comparison_registered_at")?;
        if self.registered_at > self.read_as_of
            || [
                &self.build_fingerprint,
                &self.business_hash,
                &self.header_hash,
                &self.rule_hash,
                &self.view_hash,
            ]
            .iter()
            .any(|h| !digest(h))
        {
            return Err(conflict("comparison_read_context").into());
        }
        Ok(())
    }
    fn request_shape(&self) -> ComparisonViewRequest {
        ComparisonViewRequest {
            job_id: self.job_id,
            read_as_of: self.read_as_of,
            through_units: Some(self.through_units),
        }
    }
    pub fn request(&self) -> Result<ComparisonViewRequest> {
        self.validate()?;
        Ok(self.request_shape())
    }
}

/// A physically checked directory entry, not a decoded or executable model.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ComparisonUnitIndex {
    pub unit: ComparisonWorkUnit,
    pub available_at: DateTime<Utc>,
    pub content_hash: String,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ComparisonView {
    pub context: ComparisonReadContext,
    pub configuration: ComparisonRequest,
    /// Complete original population, capabilities, partitions and label cutoffs.
    pub original: ResearchView,
    pub cohorts: ComparisonCohortSummary,
    pub plan: ComparisonWorkPlanRecord,
    pub units: Vec<ComparisonUnitIndex>,
    pub published_prediction_samples: usize,
    /// False only if this fixed directory contains the original final Summary.
    /// Does not assert fitting, calibration or research validity.
    pub partial: bool,
}
impl ComparisonView {
    pub(crate) fn from_registration(
        reg: ComparisonRegistration,
        read_as_of: DateTime<Utc>,
        units: Vec<ComparisonUnitIndex>,
    ) -> Result<Self> {
        let maximum = reg.request().rules.maximum_frozen_bytes;
        size(&(&reg, &units), maximum.saturating_sub(4096))?;
        let context = read_context(&reg, read_as_of, units.len())?;
        // Move metadata and release unused source bodies before validation/hash temporaries.
        let ComparisonRegistration {
            request: configuration,
            header,
            ..
        } = reg;
        let super::comparison_frozen_inputs::ComparisonFrozenHeader {
            original,
            cohort_summary: cohorts,
            plan,
            version,
            definitions,
            sources,
            days,
            content_hash,
        } = header;
        drop((version, definitions, sources, days, content_hash));
        let view = Self {
            context,
            configuration,
            original,
            cohorts,
            partial: units.len() != plan.units().len(),
            published_prediction_samples: prediction_samples(&plan, &units)?,
            plan,
            units,
        };
        view.finish()
    }
    fn finish(mut self) -> Result<Self> {
        self.context.view_hash = self.fingerprint()?;
        self.validate()?;
        Ok(self)
    }
    pub fn fingerprint(&self) -> Result<String> {
        size(
            &(self, self, self),
            ComparisonRules::baseline().maximum_frozen_bytes,
        )?;
        let mut context = self.context.clone();
        context.view_hash.clear();
        Ok(content_hash(&(
            "comparison-view-v1",
            context,
            &self.configuration,
            &self.original,
            &self.cohorts,
            &self.plan,
            &self.units,
            self.published_prediction_samples,
            self.partial,
        ))?)
    }
    /// Intrinsic shape only; repository re-reading is required for physical provenance.
    pub fn validate(&self) -> Result<()> {
        let maximum = ComparisonRules::baseline().maximum_frozen_bytes;
        // Original-view validation can clone/hash its metadata. Keep all such
        // temporary material under the same allowance, never a second budget.
        size(&(self, self, self, self), maximum)?;
        self.context.validate()?;
        self.configuration.validate_original(&self.original)?;
        let maximum = self.configuration.rules.maximum_frozen_bytes;
        let held = size(self, maximum)?;
        self.plan.validate(
            &self.configuration.rules,
            maximum.saturating_sub(held),
            &|| Ok(()),
        )?;
        let c = &self.context;
        if c.business_hash != self.configuration.business_hash(&c.build_fingerprint)?
            || c.build_fingerprint != self.plan.build_fingerprint
            || c.business_hash != self.plan.request_hash
            || c.rule_hash != self.configuration.rules.content_hash()?
            || c.through_units != self.units.len()
            || self.units.len() > self.plan.units().len()
            || self.plan.registered_samples() != self.original.counts.registered
            || self.cohorts.original != self.configuration.original
            || self.cohorts.original_counts != self.original.counts
            || self.cohorts.build_fingerprint != c.build_fingerprint
            || self.cohorts.request_hash != c.business_hash
            || self.cohorts.feature_ledger_hash != self.plan.feature_ledger_hash
            || self.cohorts.model_schema_hash != self.plan.model_schema_hash
            || self.cohorts.track != self.original.configuration.track
            || self.partial != (self.units.len() != self.plan.units().len())
            || self.published_prediction_samples != prediction_samples(&self.plan, &self.units)?
            || c.view_hash != self.fingerprint()?
        {
            return Err(conflict("comparison_view").into());
        }
        let mut previous = c.registered_at;
        for (ordinal, entry) in self.units.iter().enumerate() {
            validate_timestamp(entry.available_at, "comparison_unit_available_at")?;
            if self.plan.units().get(ordinal) != Some(&entry.unit)
                || !digest(&entry.content_hash)
                || entry.available_at < previous
                || entry.available_at > c.read_as_of
            {
                return Err(conflict("comparison_view_unit").into());
            }
            previous = entry.available_at;
        }
        Ok(())
    }
}

fn read_context(
    reg: &ComparisonRegistration,
    read_as_of: DateTime<Utc>,
    through_units: usize,
) -> Result<ComparisonReadContext> {
    Ok(ComparisonReadContext {
        job_id: reg.job_id(),
        read_as_of,
        registered_at: reg.registered_at(),
        build_fingerprint: reg.header().plan().build_fingerprint.clone(),
        business_hash: reg
            .request()
            .business_hash(&reg.header().plan().build_fingerprint)?,
        header_hash: reg.header().content_hash().into(),
        rule_hash: reg.request().rules.content_hash()?,
        through_units,
        view_hash: "0".repeat(64),
    })
}

/// A physically verified registration and its fixed directory share one owner.
/// ```compile_fail
/// let _: dx::application::comparison_queries::ComparisonReadOrigin = serde_json::from_str("{}").unwrap();
/// ```
#[derive(Debug)]
pub struct ComparisonReadOrigin {
    registration: ComparisonRegistration,
    view: ComparisonView,
}
impl ComparisonReadOrigin {
    pub(crate) fn new(
        registration: ComparisonRegistration,
        read_as_of: DateTime<Utc>,
        units: Vec<ComparisonUnitIndex>,
    ) -> Result<Self> {
        Self::new_reserved(registration, read_as_of, units, 0)
    }
    pub(crate) fn new_reserved(
        registration: ComparisonRegistration,
        read_as_of: DateTime<Utc>,
        units: Vec<ComparisonUnitIndex>,
        reserved: usize,
    ) -> Result<Self> {
        let reg = &registration;
        let maximum = ComparisonRules::baseline()
            .maximum_frozen_bytes
            .checked_sub(reserved)
            .ok_or_else(|| super::history_inputs::capacity("comparison_origin_workspace"))?;
        let context = read_context(reg, read_as_of, units.len())?;
        // Count the exact metadata values plus fixed field/context overhead before
        // copying them. Large source bodies remain solely in the registration.
        let metadata = size(
            &(
                &context,
                reg.request(),
                reg.header().original(),
                &reg.header().cohort_summary,
                reg.header().plan(),
                &units,
            ),
            maximum,
        )?;
        let retained = size(reg, maximum)?;
        super::comparison_summary_preparation::budget(
            maximum,
            &[retained, metadata, metadata, metadata, metadata, 8192],
        )?;
        let view = ComparisonView {
            context,
            configuration: reg.request().clone(),
            original: reg.header().original().clone(),
            cohorts: reg.header().cohort_summary.clone(),
            plan: reg.header().plan().clone(),
            partial: units.len() != reg.header().plan().units().len(),
            published_prediction_samples: prediction_samples(reg.header().plan(), &units)?,
            units,
        };
        let bytes = size(&view, maximum)?;
        super::comparison_summary_preparation::budget(
            maximum,
            &[retained, bytes, bytes, bytes, bytes, 4096],
        )?;
        Ok(Self {
            registration,
            view: view.finish()?,
        })
    }
    pub fn view(&self) -> &ComparisonView {
        &self.view
    }
    pub(crate) fn registration(&self) -> &ComparisonRegistration {
        &self.registration
    }
    pub(crate) fn into_parts(self) -> (ComparisonRegistration, ComparisonView) {
        (self.registration, self.view)
    }
}
fn prediction_samples(
    plan: &ComparisonWorkPlanRecord,
    units: &[ComparisonUnitIndex],
) -> Result<usize> {
    units.iter().try_fold(0usize, |count, entry| {
        if let ComparisonWorkKind::Prediction { input_page, .. } = entry.unit.work {
            let page = plan
                .input_pages()
                .get(input_page)
                .ok_or_else(|| conflict("comparison_view_prediction"))?;
            count
                .checked_add(page.samples)
                .ok_or_else(|| conflict("comparison_view_prediction").into())
        } else {
            Ok(count)
        }
    })
}

pub trait ComparisonQueryRepository {
    fn comparison_view(
        &self,
        request: &ComparisonViewRequest,
    ) -> impl Future<Output = Result<ComparisonView>> + Send;
    fn comparison_fixed_view(
        &self,
        context: &ComparisonReadContext,
    ) -> impl Future<Output = Result<ComparisonView>> + Send;
    /// Retain the original registration without a second independent read budget.
    fn comparison_fixed_origin(
        &self,
        context: &ComparisonReadContext,
    ) -> impl Future<Output = Result<ComparisonReadOrigin>> + Send;
}
