//! B1 numerical inputs from the exact selected original experiment and sealed M1 bodies.
use super::{
    comparison_request::ComparisonRequest,
    comparison_samples::{ComparisonFeatureInput, size},
    error::Result,
    history_inputs::HistoryDaySource,
    research_market_report::ResearchMarketReport,
    research_queries::{ResearchReadContext, ResearchView},
    research_runs::ResearchRegistration,
};
use crate::domain::{
    comparison_features::{ComparisonFeatureContext, ComparisonSourceReference},
    comparison_price_features::{
        ComparisonPriceInput, ComparisonPriceObservation, ComparisonSecurityPrices, price_features,
    },
    comparison_rules::ComparisonRules,
    market_rules::{CalendarSnapshot, ReturnPolicy},
    policy::content_hash,
    record::Provenance,
    research_capabilities::ResearchFeatureFamily,
    source_read::exchange_for_code,
    state_inputs::conflict,
    time::TimeEvidence,
};
use chrono::NaiveDate;
use serde::Serialize;
use std::collections::{BTreeMap, BTreeSet};

pub trait ComparisonPriceRepository {
    /// Complete original publication and selected pre-trigger price/amount bodies, read only.
    fn comparison_price_day(
        &self,
        request: &ComparisonRequest,
        ordinal: usize,
    ) -> impl Future<Output = Result<ComparisonPriceDay>> + Send;
}

#[derive(Clone, Debug, Serialize)]
pub struct ComparisonPriceCandidate {
    pub sample_id: String,
    pub snapshot_id: String,
    pub members: Vec<String>,
    pub population_member: bool,
}
#[derive(Serialize)]
pub(crate) struct PriceSelection {
    pub original: ResearchReadContext,
    pub ordinal: usize,
    pub candidate_day_hash: String,
    pub context: ComparisonFeatureContext,
    pub calendar: CalendarSnapshot,
    pub candidates: Vec<ComparisonPriceCandidate>,
    pub window: Vec<HistoryDaySource>,
    pub codes: BTreeSet<String>,
}
fn code(member: &str, provenance: Provenance) -> Result<&str> {
    let raw = if provenance == Provenance::Synthetic {
        member
            .strip_prefix("TEST.")
            .ok_or_else(|| conflict("comparison_price_namespace"))?
    } else {
        member
    };
    exchange_for_code(raw)?;
    Ok(raw)
}

pub(crate) fn selection(
    view: &ResearchView,
    original: &ResearchRegistration,
    ordinal: usize,
) -> Result<PriceSelection> {
    let source = &original.prepared.source;
    let day = source
        .day_sources
        .get(ordinal)
        .ok_or_else(|| conflict("comparison_price_day_ordinal"))?;
    if original.prepared.content_hash != view.context.preparation_hash
        || source.content_hash != view.context.source_index_hash
        || original.job_id != view.context.job_id
    {
        return Err(conflict("comparison_price_original").into());
    }
    let indexed = &source.candidates[ordinal];
    let snapshots: BTreeMap<_, _> = source
        .lineage
        .snapshots
        .iter()
        .map(|s| (s.snapshot_id.as_str(), s))
        .collect();
    let mut candidates = Vec::new();
    let mut codes = BTreeSet::new();
    for sample in &indexed.samples {
        let snapshot = snapshots
            .get(sample.snapshot_id.as_str())
            .ok_or_else(|| conflict("comparison_price_original_snapshot"))?;
        if snapshot.context.as_of != day.as_of
            || snapshot.context.mode != day.mode
            || snapshot.observation.provenance != day.provenance
        {
            return Err(conflict("comparison_price_original_snapshot").into());
        }
        for member in &snapshot.observation.members {
            codes.insert(code(member, day.provenance)?.to_owned());
        }
        candidates.push(ComparisonPriceCandidate {
            sample_id: sample.sample_id.clone(),
            snapshot_id: sample.snapshot_id.clone(),
            members: snapshot.observation.members.clone(),
            population_member: sample.population_member,
        });
    }
    let days = day.calendar.trading_days()?;
    let end = days
        .binary_search(&day.session_date)
        .map_err(|_| conflict("comparison_price_original_calendar"))?;
    let first = days[end.saturating_sub(20)];
    let window: Vec<_> = source
        .day_sources
        .iter()
        .filter(|d| {
            d.session_date >= first && d.session_date <= day.session_date && d.as_of <= day.as_of
        })
        .cloned()
        .collect();
    if window.last().is_none_or(|d| d.report_id != day.report_id)
        || window
            .windows(2)
            .any(|d| d[0].session_date >= d[1].session_date)
        || window
            .iter()
            .any(|d| d.mode != day.mode || d.provenance != day.provenance)
    {
        return Err(conflict("comparison_price_original_window").into());
    }
    let plan = PriceSelection {
        original: view.context.clone(),
        ordinal,
        candidate_day_hash: indexed.original_content_hash.clone(),
        context: ComparisonFeatureContext {
            trigger_at: day.as_of,
            mode: day.mode,
            provenance: day.provenance,
        },
        calendar: day.calendar.clone(),
        candidates,
        window,
        codes,
    };
    size(&plan, ComparisonRules::baseline().maximum_frozen_bytes)?;
    Ok(plan)
}

/// Only the physical reader can construct this token. Serialization does not grant provenance.
#[derive(Debug, Serialize)]
pub struct ComparisonPriceDay {
    version: String,
    original: ResearchReadContext,
    ordinal: usize,
    candidate_day_hash: String,
    context: ComparisonFeatureContext,
    calendar: CalendarSnapshot,
    candidates: Vec<ComparisonPriceCandidate>,
    reports: Vec<ResearchMarketReport>,
    sources: BTreeMap<String, ComparisonSourceReference>,
    content_hash: String,
}
impl ComparisonPriceDay {
    pub fn original(&self) -> &ResearchReadContext {
        &self.original
    }
    pub fn ordinal(&self) -> usize {
        self.ordinal
    }
    pub fn candidate_day_hash(&self) -> &str {
        &self.candidate_day_hash
    }
    pub fn context(&self) -> &ComparisonFeatureContext {
        &self.context
    }
    pub fn candidates(&self) -> &[ComparisonPriceCandidate] {
        &self.candidates
    }
    pub fn reports(&self) -> &[ResearchMarketReport] {
        &self.reports
    }
    pub fn sources(&self) -> &BTreeMap<String, ComparisonSourceReference> {
        &self.sources
    }
    pub fn content_hash(&self) -> &str {
        &self.content_hash
    }

    pub(crate) fn from_verified(
        plan: PriceSelection,
        reports: Vec<ResearchMarketReport>,
        mut retained: usize,
    ) -> Result<Self> {
        if reports.len() != plan.window.len() {
            return Err(conflict("comparison_price_reports").into());
        }
        let mut sources = BTreeMap::new();
        for (report, selected) in reports.iter().zip(&plan.window) {
            if report.report.id != selected.report_id
                || report.report.content_hash != selected.report_hash
                || report.report.as_of != selected.as_of
                || report.report.session_date != selected.session_date
                || report.selected_securities.iter().ne(plan.codes.iter())
                || report.market_request.return_policy != ReturnPolicy::source_verified()?
            {
                return Err(conflict("comparison_price_reports").into());
            }
            for feature in &report.features {
                let hash = content_hash(feature)?;
                for family in [
                    ResearchFeatureFamily::PriceHistory,
                    ResearchFeatureFamily::TurnoverHistory,
                ] {
                    let reference = ComparisonSourceReference {
                        family,
                        source_key: reference_key(report, &feature.security_id, family),
                        root_hash: report.report.summary.market_content_hash.clone(),
                        content_hash: hash.clone(),
                        source_as_of: report.report.as_of,
                        known_at: TimeEvidence::Unverified {
                            at: report.report.as_of,
                            reason:
                                "sealed_derived_daily_features_with_unverified_publication_time"
                                    .into(),
                        },
                        received_at: report.latest_received_at,
                        provenance: plan.context.provenance,
                    };
                    reference.validate_for(&plan.context)?;
                    let id = reference.fingerprint()?;
                    retained -= size(&(&id, &reference), retained)?;
                    if sources.insert(id, reference).is_some() {
                        return Err(conflict("comparison_price_duplicate_reference").into());
                    }
                }
            }
        }
        let mut value = Self {
            version: "comparison-original-price-day-v1".into(),
            original: plan.original,
            ordinal: plan.ordinal,
            candidate_day_hash: plan.candidate_day_hash,
            context: plan.context,
            calendar: plan.calendar,
            candidates: plan.candidates,
            reports,
            sources,
            content_hash: String::new(),
        };
        size(&value, ComparisonRules::baseline().maximum_frozen_bytes)?;
        value.content_hash = content_hash(&value)?;
        size(&value, ComparisonRules::baseline().maximum_frozen_bytes)?;
        Ok(value)
    }

    /// The original candidate's complete membership, never a caller-selected successful subset.
    pub fn price_input(&self, sample_id: &str) -> Result<ComparisonPriceInput> {
        let candidate = self
            .candidates
            .iter()
            .find(|c| c.sample_id == sample_id)
            .ok_or_else(|| conflict("comparison_price_sample"))?;
        let references: BTreeMap<_, _> = self
            .sources
            .iter()
            .map(|(id, r)| (r.source_key.as_str(), id))
            .collect();
        let mut securities = Vec::with_capacity(candidate.members.len());
        for member in &candidate.members {
            let raw = code(member, self.context.provenance)?;
            let mut observations = Vec::new();
            for report in &self.reports {
                let Some(feature) = report
                    .features
                    .binary_search_by(|f| f.security_id.as_str().cmp(raw))
                    .ok()
                    .map(|i| &report.features[i])
                else {
                    continue;
                };
                let price = feature.price_context.current.as_ref();
                let amount = (feature.source_status == "accepted")
                    .then_some(feature.activity.current_amount.as_ref())
                    .flatten();
                let reference = |family| {
                    references
                        .get(reference_key(report, raw, family).as_str())
                        .map(|id| (*id).clone())
                };
                observations.push(ComparisonPriceObservation {
                    session_date: report.report.session_date,
                    raw_close: price.map(|p| p.raw_close.clone()),
                    adj_factor: price.and_then(|p| p.adj_factor.clone()),
                    amount_cny: amount.cloned(),
                    price_source: reference(ResearchFeatureFamily::PriceHistory),
                    amount_source: reference(ResearchFeatureFamily::TurnoverHistory),
                });
            }
            securities.push(ComparisonSecurityPrices {
                security_id: member.clone(),
                observations,
            });
        }
        Ok(ComparisonPriceInput {
            context: self.context.clone(),
            members: candidate.members.clone(),
            calendar: self.calendar.clone(),
            selected_sessions: self
                .reports
                .iter()
                .map(|r| r.report.session_date)
                .collect::<Vec<NaiveDate>>(),
            securities,
            return_policy: ReturnPolicy::source_verified()?,
        })
    }
    pub fn features(&self, sample_id: &str) -> Result<ComparisonFeatureInput> {
        let input = self.price_input(sample_id)?;
        let output = ComparisonFeatureInput {
            sample_id: sample_id.into(),
            cells: price_features(&input, &self.sources, &ComparisonRules::baseline())?,
        };
        size(&output, ComparisonRules::baseline().maximum_sample_bytes)?;
        Ok(output)
    }
}
fn reference_key(
    report: &ResearchMarketReport,
    code: &str,
    family: ResearchFeatureFamily,
) -> String {
    format!(
        "market_feature:{}:{code}:{family:?}",
        report.report.market_run_id
    )
}
