//! B2 complete original daily rosters, bound to the same experiment as B1.
use super::{
    comparison_price_sources::{
        ComparisonPriceCandidate, ComparisonPriceDay, ComparisonPriceRepository, PriceSelection,
    },
    comparison_request::ComparisonRequest,
    comparison_samples::{ComparisonFeatureInput, size},
    error::Result,
    history_inputs::HistoryDaySource,
    research_queries::ResearchReadContext,
};
use crate::domain::{
    comparison_features::{ComparisonFeatureContext, ComparisonSourceReference},
    comparison_market_features::{
        ComparisonMarketDay, ComparisonMarketFeatures, ComparisonMarketInput,
        ComparisonMarketObservation, market_features,
    },
    comparison_rules::ComparisonRules,
    daily_report::CandidateReport,
    error::DomainError,
    market_features::MarketDayCoverage,
    market_rules::{CalendarSnapshot, ReturnPolicy},
    market_series::MarketReference,
    policy::content_hash,
    record::Provenance,
    research_capabilities::ResearchFeatureFamily,
    state_inputs::conflict,
    time::TimeEvidence,
};
use chrono::{DateTime, NaiveDate, Utc};
use serde::Serialize;
use std::collections::BTreeMap;

pub trait ComparisonMarketRepository {
    fn comparison_market_day(
        &self,
        request: &ComparisonRequest,
        ordinal: usize,
    ) -> impl Future<Output = Result<ComparisonMarketSourceDay>> + Send;

    /// Both complete projections for the same original day. A database adapter may
    /// share their physical reads while preserving each original body and identity.
    fn comparison_price_market_day<'a>(
        &'a self,
        request: &'a ComparisonRequest,
        ordinal: usize,
    ) -> impl Future<Output = Result<(ComparisonPriceDay, ComparisonMarketSourceDay)>> + Send + 'a
    where
        Self: ComparisonPriceRepository + Sync,
    {
        async move {
            let price = self.comparison_price_day(request, ordinal).await?;
            let market = self.comparison_market_day(request, ordinal).await?;
            Ok((price, market))
        }
    }
}

#[derive(Clone, Debug, Serialize)]
pub struct ComparisonMarketRosterEntry {
    pub observation: ComparisonMarketObservation,
    pub reference: MarketReference,
    pub rejection: Option<DomainError>,
}

#[derive(Clone, Debug, Serialize)]
pub struct ComparisonMarketReport {
    pub report: CandidateReport,
    pub market_material_hash: String,
    pub latest_received_at: DateTime<Utc>,
    pub previous_session: NaiveDate,
    pub complete_market_scope: bool,
    /// Complete multi-day feature inventory, independently verified against the M1 root.
    pub feature_hashes: Vec<(String, String)>,
    /// Original current-day count, including rejected source rows.
    pub coverage: MarketDayCoverage,
    pub roster: Vec<ComparisonMarketRosterEntry>,
}

pub(crate) fn market_window(plan: &PriceSelection) -> Result<Vec<&HistoryDaySource>> {
    let calendar = plan.calendar.trading_days()?;
    let current = plan
        .context
        .trigger_at
        .with_timezone(&chrono_tz::Asia::Shanghai)
        .date_naive();
    let end = calendar
        .binary_search(&current)
        .map_err(|_| conflict("comparison_market_original_calendar"))?;
    let first = calendar[end.saturating_sub(19)];
    Ok(plan
        .window
        .iter()
        .filter(|d| d.session_date >= first)
        .collect())
}

/// Physical-read proof. A caller cannot deserialize or forge this token.
#[derive(Debug, Serialize)]
pub struct ComparisonMarketSourceDay {
    version: String,
    original: ResearchReadContext,
    ordinal: usize,
    candidate_day_hash: String,
    context: ComparisonFeatureContext,
    calendar: CalendarSnapshot,
    selected_sessions: Vec<NaiveDate>,
    candidates: Vec<ComparisonPriceCandidate>,
    reports: Vec<ComparisonMarketReport>,
    sources: BTreeMap<String, ComparisonSourceReference>,
    references: Vec<String>,
    content_hash: String,
}

impl ComparisonMarketSourceDay {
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
    pub fn reports(&self) -> &[ComparisonMarketReport] {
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
        mut reports: Vec<ComparisonMarketReport>,
        mut retained: usize,
    ) -> Result<Self> {
        let window = market_window(&plan)?;
        if reports.len() != window.len() {
            return Err(conflict("comparison_market_reports").into());
        }
        let mut sources = BTreeMap::new();
        let mut references = Vec::new();
        for (report, selected) in reports.iter_mut().zip(window) {
            if report.report.id != selected.report_id
                || report.report.content_hash != selected.report_hash
                || report.report.as_of != selected.as_of
                || report.report.session_date != selected.session_date
                || report.coverage.date != selected.session_date
                || report.roster.len() != report.coverage.observed_rows
            {
                return Err(conflict("comparison_market_reports").into());
            }
            if plan.context.provenance == Provenance::Synthetic {
                for row in &mut report.roster {
                    retained -= size(&"TEST.", retained)?;
                    row.observation.security_id.insert_str(0, "TEST.");
                }
            }
            let reference = ComparisonSourceReference {
                family: ResearchFeatureFamily::MarketProxy,
                source_key: format!("market_roster:{}", report.report.market_run_id),
                root_hash: report.report.summary.market_content_hash.clone(),
                content_hash: content_hash(report)?,
                source_as_of: report.report.as_of,
                known_at: TimeEvidence::Unverified {
                    at: report.report.as_of,
                    reason: "sealed_derived_daily_features_with_unverified_publication_time".into(),
                },
                received_at: report.latest_received_at,
                provenance: plan.context.provenance,
            };
            reference.validate_for(&plan.context)?;
            let id = reference.fingerprint()?;
            retained -= size(&(&id, &id, &reference), retained)?;
            references.push(id.clone());
            if sources.insert(id, reference).is_some() {
                return Err(conflict("comparison_market_duplicate_reference").into());
            }
        }
        let mut value = Self {
            version: "comparison-original-market-day-v1".into(),
            original: plan.original,
            ordinal: plan.ordinal,
            candidate_day_hash: plan.candidate_day_hash,
            context: plan.context,
            calendar: plan.calendar,
            selected_sessions: plan.window.iter().map(|d| d.session_date).collect(),
            candidates: plan.candidates,
            reports,
            sources,
            references,
            content_hash: String::new(),
        };
        size(&value, ComparisonRules::baseline().maximum_frozen_bytes)?;
        value.content_hash = content_hash(&value)?;
        size(&value, ComparisonRules::baseline().maximum_frozen_bytes)?;
        Ok(value)
    }

    pub fn market_input(&self) -> Result<ComparisonMarketInput> {
        let input = ComparisonMarketInput {
            context: self.context.clone(),
            calendar: self.calendar.clone(),
            selected_sessions: self.selected_sessions.clone(),
            days: self
                .reports
                .iter()
                .zip(&self.references)
                .map(|(report, reference)| ComparisonMarketDay {
                    session_date: report.report.session_date,
                    previous_session: report.previous_session,
                    complete_market_scope: report.complete_market_scope,
                    observed_rows: report.coverage.observed_rows,
                    valid_returns: report.coverage.valid_returns,
                    observations: report
                        .roster
                        .iter()
                        .map(|r| r.observation.clone())
                        .collect(),
                    source: reference.clone(),
                })
                .collect(),
            return_policy: ReturnPolicy::source_verified()?,
        };
        size(
            &(self, &input),
            ComparisonRules::baseline().maximum_frozen_bytes,
        )?;
        Ok(input)
    }

    pub fn features(&self) -> Result<ComparisonMarketFeatures> {
        Ok(market_features(
            &self.market_input()?,
            &self.sources,
            &ComparisonRules::baseline(),
        )?)
    }

    pub fn feature_input(&self, sample_id: &str) -> Result<ComparisonFeatureInput> {
        if self.candidates.iter().all(|s| s.sample_id != sample_id) {
            return Err(conflict("comparison_market_candidate").into());
        }
        let value = ComparisonFeatureInput {
            sample_id: sample_id.into(),
            cells: self.features()?.cells,
        };
        size(&value, ComparisonRules::baseline().maximum_sample_bytes)?;
        Ok(value)
    }
}
