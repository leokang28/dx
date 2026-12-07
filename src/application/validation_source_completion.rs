//! Bounded complete-source preparation from original opaque evidence, never a physical receipt.
use super::{
    comparison_samples::size,
    comparison_summary_preparation::budget,
    error::{AppError, Result},
    validation_calibration_preparation::PreparedValidationCalibration,
    validation_discovery_preparation::PreparedValidationDiscovery,
    validation_input_preparation::PreparedValidationInputPage,
    validation_original_day_preparation::PreparedValidationOriginalDay,
    validation_page_audit_preparation::PreparedValidationPageAudit,
    validation_preparation_encoding::encode,
    validation_raw_diagnostics::PreparedValidationRawDiagnostics,
    validation_registered_sources::RegistrationSourceCheck,
    validation_source_preparation::ValidationPublishedInputReference,
    validation_statistics_encoding::ValidationStatisticsEncoding,
    validation_statistics_registration::ValidationStatisticsUsage,
    validation_work_plan::{
        ValidationStatisticsPlan, ValidationStatisticsWork, ValidationStatisticsWorkUnit,
    },
};
use crate::domain::{
    policy::content_hash, state_inputs::conflict, validation_rules::ValidationRules,
};
use serde::Serialize;
use std::{
    sync::atomic::{AtomicUsize, Ordering},
    time::{Duration, Instant},
};
use uuid::Uuid;

#[path = "validation_source_completion_state.rs"]
mod state;
const VERSION: &str = "m4-validation-source-completion-v1";
const SCRATCH: usize = 65536;
fn space(parts: &[usize]) -> Result<usize> {
    budget(ValidationRules::baseline().maximum_frozen_bytes, parts)
}

pub struct ValidationSourceCompletionQuery<'a> {
    pub protocol_id: Uuid,
    pub source_index: usize,
    pub plan: &'a ValidationStatisticsPlan,
    pub encoding: &'a ValidationStatisticsEncoding,
    pub previous_usage: ValidationStatisticsUsage,
    /// Other fixed live values; plan/encoding/current evidence/collector are charged separately.
    pub reserved_bytes: usize,
    pub timeout_seconds: u32,
}
pub enum ValidationSourceEvidence<'a> {
    OriginalDay(&'a PreparedValidationOriginalDay),
    EvaluationPage {
        input: &'a PreparedValidationInputPage,
        audit: &'a PreparedValidationPageAudit,
    },
    RawDiagnostics(&'a PreparedValidationRawDiagnostics),
    Calibration(&'a PreparedValidationCalibration),
}

struct Facts<'a> {
    protocol: Uuid,
    source: usize,
    statistics: Option<&'a str>,
    plan: Option<&'a str>,
    ordinal: usize,
    unit_hash: &'a str,
    result_hash: &'a str,
    audit_hash: Option<&'a str>,
    input: Option<&'a ValidationPublishedInputReference>,
    retained: usize,
    usage: ValidationStatisticsUsage,
}
impl<'a> ValidationSourceEvidence<'a> {
    fn facts(self, expected: &ValidationStatisticsWorkUnit) -> Result<Facts<'a>> {
        let facts = match self {
            Self::OriginalDay(v) => {
                if !matches!(expected.work, ValidationStatisticsWork::OriginalDay { day_ordinal, candidates, .. }
                    if day_ordinal == v.day_ordinal() && candidates == v.candidates())
                {
                    return Err(conflict("validation_source_completion_day").into());
                }
                Facts {
                    protocol: v.protocol_id(),
                    source: v.source_index(),
                    statistics: Some(v.statistics_hash()),
                    plan: Some(v.plan_hash()),
                    ordinal: v.unit_ordinal(),
                    unit_hash: v.unit_hash(),
                    result_hash: v.content_hash(),
                    audit_hash: None,
                    input: None,
                    retained: v.retained_bytes(),
                    usage: v.usage(),
                }
            }
            Self::EvaluationPage { input, audit } => {
                if !matches!(expected.work, ValidationStatisticsWork::EvaluationPage { page_ordinal, first_sample, samples, .. }
                    if page_ordinal == audit.page_ordinal() && first_sample == audit.first_sample() && samples == audit.samples())
                    || input.protocol_id() != audit.protocol_id()
                    || input.source_index() != audit.source_index()
                    || input.content_hash() != audit.input_hash()
                    || input.first_sample() != audit.first_sample()
                    || input.evaluation().ordinal() != audit.page_ordinal()
                    || input.evaluation().rows().len() != audit.samples()
                {
                    return Err(conflict("validation_source_completion_page").into());
                }
                Facts {
                    protocol: audit.protocol_id(),
                    source: audit.source_index(),
                    statistics: None,
                    plan: None,
                    ordinal: audit.unit_ordinal(),
                    unit_hash: audit.unit_hash(),
                    result_hash: input.content_hash(),
                    audit_hash: Some(audit.content_hash()),
                    input: None,
                    retained: space(&[input.retained_bytes(), audit.retained_bytes()])?,
                    usage: audit.usage(),
                }
            }
            Self::RawDiagnostics(v) => {
                if !matches!(expected.work, ValidationStatisticsWork::SourceRawDiagnostics { component, .. } if component == v.component())
                {
                    return Err(conflict("validation_source_completion_diagnostics").into());
                }
                Facts {
                    protocol: v.protocol_id(),
                    source: v.source_index(),
                    statistics: Some(v.statistics_hash()),
                    plan: Some(v.plan_hash()),
                    ordinal: v.unit_ordinal(),
                    unit_hash: v.unit_hash(),
                    result_hash: v.content_hash(),
                    audit_hash: None,
                    input: Some(v.input()),
                    retained: v.retained_bytes(),
                    usage: v.usage(),
                }
            }
            Self::Calibration(v) => {
                if !matches!(expected.work, ValidationStatisticsWork::Calibration { component, .. } if component == v.component())
                {
                    return Err(conflict("validation_source_completion_calibration").into());
                }
                Facts {
                    protocol: v.protocol_id(),
                    source: v.source_index(),
                    statistics: Some(v.statistics_hash()),
                    plan: Some(v.plan_hash()),
                    ordinal: v.unit_ordinal(),
                    unit_hash: v.unit_hash(),
                    result_hash: v.content_hash(),
                    audit_hash: None,
                    input: Some(v.input()),
                    retained: v.retained_bytes(),
                    usage: v.usage(),
                }
            }
        };
        Ok(facts)
    }
}

struct Meter {
    source_bytes: usize,
    visits: AtomicUsize,
    deadline: Instant,
}
impl Meter {
    fn usage(&self) -> ValidationStatisticsUsage {
        ValidationStatisticsUsage {
            source_bytes: self.source_bytes,
            reference_visits: self.visits.load(Ordering::Relaxed),
            workspace_peak_bytes: ValidationRules::baseline().maximum_frozen_bytes,
        }
    }
    fn tick(&self, check: RegistrationSourceCheck<'_>) -> Result<()> {
        check()?;
        if Instant::now() >= self.deadline {
            return Err(AppError::WorkTimeout);
        }
        self.visits
            .fetch_update(Ordering::Relaxed, Ordering::Relaxed, |n| {
                n.checked_add(1)
                    .filter(|v| *v <= ValidationRules::baseline().maximum_visits)
            })
            .map_err(|_| super::history_inputs::capacity("validation_source_completion_visits"))?;
        Ok(())
    }
    fn import(
        &mut self,
        previous: ValidationStatisticsUsage,
        evidence: ValidationStatisticsUsage,
    ) -> Result<()> {
        previous.validate()?;
        evidence.validate()?;
        let floor = self.usage().merge(evidence)?;
        if previous.source_bytes < floor.source_bytes
            || previous.reference_visits < floor.reference_visits
            || previous.workspace_peak_bytes < floor.workspace_peak_bytes
        {
            return Err(conflict("validation_source_completion_reset_usage").into());
        }
        self.source_bytes = previous.source_bytes;
        self.visits
            .store(previous.reference_visits, Ordering::Relaxed);
        Ok(())
    }
}

/// Receives original evidence in source-unit order; a rejection never advances its prefix.
/// ```compile_fail
/// let _: dx::application::validation_source_completion::ValidationSourceCompletion<'_> = serde_json::from_str("{}").unwrap();
/// ```
pub struct ValidationSourceCompletion<'a> {
    query: ValidationSourceCompletionQuery<'a>,
    layout: state::Layout,
    state: state::State,
    meter: Meter,
    base: usize,
}
impl<'a> ValidationSourceCompletion<'a> {
    pub fn new(
        query: ValidationSourceCompletionQuery<'a>,
        check: RegistrationSourceCheck<'_>,
    ) -> Result<Self> {
        check()?;
        query.previous_usage.validate()?;
        if !(1..=300).contains(&query.timeout_seconds)
            || query.plan.content_hash() != query.encoding.plan_hash()
            || query.plan.parent_hash() != query.encoding.parent_hash()
            || query.plan.protocol_hash() != query.encoding.protocol_hash()
            || query.previous_usage.reference_visits
                < query
                    .plan
                    .reference_visits()
                    .max(query.encoding.reference_visits())
        {
            return Err(conflict("validation_source_completion_plan").into());
        }
        let meter = Meter {
            source_bytes: query.previous_usage.source_bytes,
            visits: AtomicUsize::new(query.previous_usage.reference_visits),
            deadline: Instant::now()
                + Duration::from_secs(
                    query
                        .timeout_seconds
                        .min(query.plan.retry().unit_timeout_seconds)
                        .into(),
                ),
        };
        let layout = state::layout(query.plan.units(), query.source_index, &|| {
            meter.tick(check)
        })?;
        let base = space(&[
            query.reserved_bytes,
            query.plan.retained_bytes(),
            query.encoding.retained_bytes(),
            SCRATCH,
        ])?;
        space(&[
            base,
            (layout.end - layout.start) * std::mem::size_of::<state::Reference>(),
            SCRATCH,
        ])?;
        let state = state::State {
            references: Vec::with_capacity(layout.end - layout.start),
            published_input_hash: None,
        };
        meter.tick(check)?;
        Ok(Self {
            query,
            layout,
            state,
            meter,
            base,
        })
    }
    pub fn accepted_units(&self) -> usize {
        self.state.references.len()
    }
    /// Collector metadata only; the borrowed plan/encoding and caller data remain separate owners.
    pub fn retained_bytes(&self) -> usize {
        self.state.retained()
    }
    pub fn usage(&self) -> ValidationStatisticsUsage {
        self.meter.usage()
    }

    /// `previous` includes all intervening physical preparation/restoration work.
    /// `reserved` covers additional live objects beyond the fixed query reservation/current input.
    pub fn accept(
        &mut self,
        evidence: ValidationSourceEvidence<'_>,
        previous: ValidationStatisticsUsage,
        reserved: usize,
        check: RegistrationSourceCheck<'_>,
    ) -> Result<()> {
        check()?;
        let expected = self
            .query
            .plan
            .units()
            .get(self.layout.start + self.state.references.len())
            .ok_or_else(|| conflict("validation_source_completion_order"))?;
        let facts = evidence.facts(expected)?;
        self.meter.import(previous, facts.usage)?;
        self.meter.tick(check)?;
        let tick = || self.meter.tick(check);
        let q = &self.query;
        if facts.protocol != q.protocol_id
            || facts.source != q.source_index
            || facts
                .statistics
                .is_some_and(|v| v != q.encoding.content_hash())
            || facts.plan.is_some_and(|v| v != q.plan.content_hash())
        {
            return Err(conflict("validation_source_completion_evidence_identity").into());
        }
        let held = space(&[
            self.base,
            self.state.retained(),
            facts.retained,
            reserved,
            SCRATCH,
        ])?;
        let reference = state::Reference {
            ordinal: facts.ordinal,
            unit_hash: facts.unit_hash.into(),
            result_hash: facts.result_hash.into(),
            page_audit_hash: facts.audit_hash.map(str::to_owned),
        };
        self.state
            .check_reference(&self.layout, expected, &reference, &tick)?;
        let publication = if let Some(input) = facts.input {
            self.state.input_matches(&self.layout, input, &tick)?;
            let bytes = size(input, ValidationRules::baseline().maximum_frozen_bytes)?;
            space(&[held, bytes, bytes, bytes, bytes, bytes, SCRATCH])?;
            let root = content_hash(input)?;
            self.state.check_input_hash(&root)?;
            Some(root)
        } else {
            None
        };
        space(&[held, 1024])?;
        tick()?;
        self.state.references.push(reference);
        if self.state.published_input_hash.is_none() {
            self.state.published_input_hash = publication;
        }
        Ok(())
    }

    pub fn finish(
        &mut self,
        discovery: &PreparedValidationDiscovery,
        previous: ValidationStatisticsUsage,
        reserved: usize,
        check: RegistrationSourceCheck<'_>,
    ) -> Result<PreparedValidationSourceComplete> {
        self.meter.import(previous, discovery.usage())?;
        let tick = || self.meter.tick(check);
        self.state.complete(&self.layout, &tick)?;
        let q = &self.query;
        let unit = &q.plan.units()[self.layout.end];
        if discovery.protocol_id() != q.protocol_id
            || discovery.source_index() != q.source_index
            || discovery.statistics_hash() != q.encoding.content_hash()
            || discovery.plan_hash() != q.plan.content_hash()
            || discovery.unit_ordinal() != unit.ordinal
            || discovery.unit_hash() != unit.content_hash
            || discovery.registered_samples() != self.layout.samples
        {
            return Err(conflict("validation_source_completion_discovery").into());
        }
        let body = Body {
            version: VERSION,
            protocol_id: q.protocol_id,
            source_index: q.source_index,
            statistics_hash: q.encoding.content_hash(),
            plan_hash: q.plan.content_hash(),
            unit_ordinal: unit.ordinal,
            unit_hash: &unit.content_hash,
            original_days: self.layout.days,
            evaluation_pages: self.layout.pages,
            registered_samples: self.layout.samples,
            dependencies: &self.state.references,
            published_input_hash: self.state.published_input_hash.as_deref().unwrap(),
            discovery_hash: discovery.content_hash(),
            discovery_content: discovery.content(),
        };
        let bytes = size(&body, ValidationRules::baseline().maximum_frozen_bytes)?;
        space(&[
            self.base,
            self.state.retained(),
            discovery.retained_bytes(),
            reserved,
            bytes,
            bytes,
            bytes,
            bytes,
            bytes,
            SCRATCH,
        ])?;
        tick()?;
        let root = content_hash(&body)?;
        let content = encode(&body, bytes, &tick)?;
        let retained = space(&[content.capacity(), SCRATCH])?;
        tick()?;
        Ok(PreparedValidationSourceComplete {
            protocol_id: q.protocol_id,
            source_index: q.source_index,
            statistics_hash: q.encoding.content_hash().into(),
            plan_hash: q.plan.content_hash().into(),
            unit_ordinal: unit.ordinal,
            unit_hash: unit.content_hash.clone(),
            dependencies: self.state.references.len(),
            content,
            content_hash: root,
            retained,
            usage: self.usage(),
        })
    }
}

#[derive(Serialize)]
struct Body<'a> {
    version: &'static str,
    protocol_id: Uuid,
    source_index: usize,
    statistics_hash: &'a str,
    plan_hash: &'a str,
    unit_ordinal: usize,
    unit_hash: &'a str,
    original_days: usize,
    evaluation_pages: usize,
    registered_samples: usize,
    dependencies: &'a [state::Reference],
    published_input_hash: &'a str,
    discovery_hash: &'a str,
    /// Complete canonical original Summary preparation, not just its digest.
    discovery_content: &'a str,
}
/// All original typed dependencies; persistence must still verify the actual bodies/receipts.
/// ```compile_fail
/// let _: dx::application::validation_source_completion::PreparedValidationSourceComplete = serde_json::from_str("{}").unwrap();
/// ```
#[derive(Debug)]
pub struct PreparedValidationSourceComplete {
    protocol_id: Uuid,
    source_index: usize,
    statistics_hash: String,
    plan_hash: String,
    unit_ordinal: usize,
    unit_hash: String,
    dependencies: usize,
    content: String,
    content_hash: String,
    retained: usize,
    usage: ValidationStatisticsUsage,
}
impl PreparedValidationSourceComplete {
    pub fn protocol_id(&self) -> Uuid {
        self.protocol_id
    }
    pub fn source_index(&self) -> usize {
        self.source_index
    }
    pub fn statistics_hash(&self) -> &str {
        &self.statistics_hash
    }
    pub fn plan_hash(&self) -> &str {
        &self.plan_hash
    }
    pub fn unit_ordinal(&self) -> usize {
        self.unit_ordinal
    }
    pub fn unit_hash(&self) -> &str {
        &self.unit_hash
    }
    pub fn dependency_count(&self) -> usize {
        self.dependencies
    }
    pub fn content(&self) -> &str {
        &self.content
    }
    pub fn content_hash(&self) -> &str {
        &self.content_hash
    }
    pub fn retained_bytes(&self) -> usize {
        self.retained
    }
    pub fn usage(&self) -> ValidationStatisticsUsage {
        self.usage
    }
}

#[cfg(test)]
#[path = "validation_source_completion_tests.rs"]
mod tests;
