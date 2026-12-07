//! A real terminal child is distinct from a missing source and from a successful empty result.
use super::{
    comparison_runs::ComparisonRegistration,
    comparison_samples::size,
    comparison_summary_preparation::budget,
    error::Result,
    history_inputs::capacity,
    research_queries::ResearchReadContext,
    research_runs::ResearchRegistration,
    validation_manifest::{ValidationManifest, ValidationModelAlternative, ValidationScenarioKind},
    validation_sources::{ValidationComparisonTemplate, ValidationSourceSelection},
};
use crate::domain::{
    m1_job::M1Job, policy::content_hash, state_inputs::conflict, time::validate_timestamp,
    validation_rules::ValidationRules,
};
use chrono::{DateTime, Utc};
use serde::Serialize;
use uuid::Uuid;

const VERSION: &str = "m4-validation-planning-failure-v1";
const SCRATCH: usize = 64 * 1024;
pub type ValidationFailureCheck<'a> = &'a (dyn Fn() -> Result<()> + Sync);

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum ValidationFailedChildKind {
    Research,
    Comparison,
}
impl ValidationFailedChildKind {
    pub(crate) fn job_kind(self) -> &'static str {
        match self {
            Self::Research => "research_experiment",
            Self::Comparison => "research_comparison",
        }
    }
}
pub struct ValidationFailureQuery<'a> {
    pub manifest: &'a ValidationManifest,
    pub scenario_id: &'a str,
    pub kind: ValidationFailedChildKind,
    pub job_id: Uuid,
    /// All other live values, excluding the borrowed manifest (charged by this reader).
    pub reserved_bytes: usize,
}
pub trait ValidationPlanningFailureRepository {
    fn validation_planning_failure(
        &self,
        query: ValidationFailureQuery<'_>,
        check: ValidationFailureCheck<'_>,
    ) -> impl Future<Output = Result<ValidationPlanningFailure>> + Send;
}

/// Only the physical reader can construct this fact. It carries no sample count or prediction page.
/// ```compile_fail
/// let _: dx::application::validation_planning_failure::ValidationPlanningFailure = serde_json::from_str("{}").unwrap();
/// ```
/// ```compile_fail
/// fn change(p: &mut dx::application::validation_planning_failure::ValidationPlanningFailure) {
///     p.job().state = "failed".into();
/// }
/// ```
#[derive(Debug, Serialize)]
pub struct ValidationPlanningFailure {
    version: &'static str,
    manifest_hash: String,
    scenario_id: String,
    kind: ValidationFailedChildKind,
    job: M1Job,
    /// Registration time is not the time of failure; publication time belongs to the parent receipt.
    registered_at: DateTime<Utc>,
    original_request_hash: String,
    registration_root: String,
    original: Option<ResearchReadContext>,
    content_hash: String,
    #[serde(skip)]
    retained: usize,
}
impl ValidationPlanningFailure {
    pub fn manifest_hash(&self) -> &str {
        &self.manifest_hash
    }
    pub fn scenario_id(&self) -> &str {
        &self.scenario_id
    }
    pub fn kind(&self) -> ValidationFailedChildKind {
        self.kind
    }
    pub fn job(&self) -> &M1Job {
        &self.job
    }
    pub fn registered_at(&self) -> DateTime<Utc> {
        self.registered_at
    }
    pub fn original_request_hash(&self) -> &str {
        &self.original_request_hash
    }
    pub fn registration_root(&self) -> &str {
        &self.registration_root
    }
    pub fn original_context(&self) -> Option<&ResearchReadContext> {
        self.original.as_ref()
    }
    pub fn content_hash(&self) -> &str {
        &self.content_hash
    }
    pub fn retained_bytes(&self) -> usize {
        self.retained
    }
}

pub(crate) struct FailureBinding {
    manifest: ValidationManifest,
    scenario: usize,
    kind: ValidationFailedChildKind,
    job_id: Uuid,
    held: usize,
}
struct RegistrationFacts {
    registered_at: DateTime<Utc>,
    request_hash: String,
    root: String,
    original: Option<ResearchReadContext>,
}
impl FailureBinding {
    pub(crate) fn new(
        query: &ValidationFailureQuery<'_>,
        check: ValidationFailureCheck<'_>,
    ) -> Result<Self> {
        check()?;
        let rules = ValidationRules::baseline();
        let n = size(query.manifest, rules.maximum_request_bytes)?;
        let held = budget(
            rules.maximum_frozen_bytes,
            &[query.reserved_bytes, n, n, n, n, n, n, SCRATCH],
        )?;
        if query.job_id.is_nil() {
            return Err(conflict("validation_failure_job").into());
        }
        let manifest = query.manifest.normalized()?;
        let scenario = manifest
            .scenarios
            .iter()
            .position(|s| s.scenario_id == query.scenario_id)
            .ok_or_else(|| conflict("validation_failure_scenario"))?;
        let out = Self {
            manifest,
            scenario,
            kind: query.kind,
            job_id: query.job_id,
            held,
        };
        out.selection()?;
        check()?;
        Ok(out)
    }
    fn selection(&self) -> Result<&ValidationSourceSelection> {
        let source = match &self.manifest.scenarios[self.scenario].evaluation {
            ValidationScenarioKind::Main { source }
            | ValidationScenarioKind::TrainingWindow { source, .. }
            | ValidationScenarioKind::ModelVersion {
                alternative: ValidationModelAlternative::Selected { source },
                ..
            } => source.as_ref(),
            _ => return Err(conflict("validation_failure_nonactual_source").into()),
        };
        if !matches!(source, ValidationSourceSelection::RegisteredRun { .. }) {
            return Err(conflict("validation_failure_mode").into());
        }
        Ok(source)
    }
    /// Conservative space for raw driver values, decoding, full original validation and hashes.
    /// Original readers enforce their own body limits as well; no large read starts before this.
    pub(crate) fn admit(&self, original_bytes: usize) -> Result<usize> {
        let copies = original_bytes
            .checked_mul(6)
            .ok_or_else(|| capacity("validation_failure_bytes"))?;
        budget(
            ValidationRules::baseline().maximum_frozen_bytes,
            &[self.held, copies, SCRATCH],
        )
    }
    pub(crate) fn check_job(&self, job: &M1Job) -> Result<()> {
        terminal_job(job, self.job_id, self.kind)?;
        let ValidationSourceSelection::RegisteredRun {
            research,
            research_build_fingerprint,
            comparison,
            comparison_build_fingerprint,
        } = self.selection()?
        else {
            unreachable!()
        };
        let (build, retry) = match self.kind {
            ValidationFailedChildKind::Research => (research_build_fingerprint, &research.retry),
            ValidationFailedChildKind::Comparison => {
                (comparison_build_fingerprint, &comparison.retry)
            }
        };
        if &job.build_fingerprint != build || &job.retry != retry {
            return Err(conflict("validation_failure_job_identity").into());
        }
        Ok(())
    }
    pub(crate) fn research(
        &self,
        job: M1Job,
        reg: &ResearchRegistration,
        working: usize,
        check: ValidationFailureCheck<'_>,
    ) -> Result<ValidationPlanningFailure> {
        self.check_job(&job)?;
        let ValidationSourceSelection::RegisteredRun {
            research,
            research_build_fingerprint,
            ..
        } = self.selection()?
        else {
            unreachable!()
        };
        if self.kind != ValidationFailedChildKind::Research
            || reg.job_id != job.id
            || &reg.request.normalized()? != research.as_ref()
            || &reg.prepared.build_fingerprint != research_build_fingerprint
            || reg.business_hash != research.business_hash(research_build_fingerprint)?
            || job.total_units != reg.prepared.preparation.batches.len() + 1
        {
            return Err(conflict("validation_failure_research").into());
        }
        self.finish(
            job,
            RegistrationFacts {
                registered_at: reg.registered_at,
                request_hash: content_hash(&reg.request.normalized()?)?,
                root: reg.prepared.content_hash.clone(),
                original: None,
            },
            working,
            check,
        )
    }
    pub(crate) fn comparison(
        &self,
        job: M1Job,
        reg: &ComparisonRegistration,
        working: usize,
        check: ValidationFailureCheck<'_>,
    ) -> Result<ValidationPlanningFailure> {
        self.check_job(&job)?;
        let ValidationSourceSelection::RegisteredRun {
            research,
            research_build_fingerprint,
            comparison,
            ..
        } = self.selection()?
        else {
            unreachable!()
        };
        let actual = reg.request().normalized()?;
        let template = ValidationComparisonTemplate {
            intent_key: actual.intent_key.clone(),
            score_threshold: actual.score_threshold.clone(),
            outcome_event: actual.outcome_event.clone(),
            rules: actual.rules.clone(),
            retry: actual.retry.clone(),
        };
        let original = reg.header().original();
        if self.kind != ValidationFailedChildKind::Comparison
            || reg.job_id() != job.id
            || template != **comparison
            || original.configuration.normalized()? != **research
            || original.context.build_fingerprint != *research_build_fingerprint
            || actual.original != original.context
            || job.total_units != reg.header().plan().units().len()
        {
            return Err(conflict("validation_failure_comparison").into());
        }
        self.finish(
            job,
            RegistrationFacts {
                registered_at: reg.registered_at(),
                request_hash: content_hash(&actual)?,
                root: reg.header().content_hash().into(),
                original: Some(actual.original),
            },
            working,
            check,
        )
    }
    fn finish(
        &self,
        job: M1Job,
        facts: RegistrationFacts,
        working: usize,
        check: ValidationFailureCheck<'_>,
    ) -> Result<ValidationPlanningFailure> {
        check()?;
        let RegistrationFacts {
            registered_at,
            request_hash,
            root: registration_root,
            original,
        } = facts;
        validate_timestamp(registered_at, "validation_failure_registered_at")?;
        if registered_at > job.deadline_at {
            return Err(conflict("validation_failure_registration_time").into());
        }
        let mut out = ValidationPlanningFailure {
            version: VERSION,
            manifest_hash: content_hash(&self.manifest)?,
            scenario_id: self.manifest.scenarios[self.scenario].scenario_id.clone(),
            kind: self.kind,
            job,
            registered_at,
            original_request_hash: request_hash,
            registration_root,
            original,
            content_hash: String::new(),
            retained: 0,
        };
        let max = ValidationRules::baseline().maximum_frozen_bytes;
        let n = size(&out, max)?;
        budget(max, &[working, n, n, n, SCRATCH])?;
        out.content_hash = content_hash(&(VERSION, &out))?;
        out.retained = budget(max, &[size(&out, max)?, SCRATCH])?;
        check()?;
        Ok(out)
    }
}
fn terminal_job(job: &M1Job, id: Uuid, kind: ValidationFailedChildKind) -> Result<()> {
    job.retry.validate()?;
    validate_timestamp(job.deadline_at, "validation_failure_deadline")?;
    if job.id != id
        || job.kind != kind.job_kind()
        || job.manifest_id.is_nil()
        || job.total_units == 0
        || job.total_units > 1024
        || job.checkpoint >= job.total_units
        || job.generation < 0
        || job.attempt_count < 0
        || !matches!(job.state.as_str(), "failed" | "cancelled")
        || (job.state == "failed" && job.last_error.as_ref().is_none_or(|s| s.is_empty()))
    {
        return Err(conflict("validation_failure_terminal_job").into());
    }
    Ok(())
}

#[cfg(test)]
#[path = "validation_planning_failure_tests.rs"]
mod tests;
