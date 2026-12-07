//! Actual original market inputs; this does not prove state membership or grant capability.
use super::{
    research_market_report::ResearchMarketReport,
    research_states::{ResearchStateInventory, ResearchStateRun},
};
use crate::domain::{
    error::Result,
    policy::content_hash,
    research_rules::ResearchRules,
    state_inputs::{bounded_encoding, conflict},
    state_projection::{merge_calendars, project_market_feature},
};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};
use uuid::Uuid;

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ResearchStateMarketInputs {
    pub inventory: ResearchStateInventory,
    /// Deduplicated original reports, with complete feature hashes and explicit missing securities.
    pub reports: Vec<ResearchMarketReport>,
    pub content_hash: String,
}
impl ResearchStateMarketInputs {
    pub fn fingerprint(&self, rules: &ResearchRules) -> Result<String> {
        rules.validate()?;
        bounded_encoding(self, rules.maximum_frozen_bytes)?;
        content_hash(&(
            "research-state-market-inputs-v1",
            &self.inventory,
            &self.reports,
        ))
    }
}

/// Reuse the original M3 projection after the adapter proves the full report roots.
/// This function alone cannot establish physical source existence or membership qualification.
pub fn verify_market_projection(
    run: &ResearchStateRun,
    reports: &BTreeMap<Uuid, ResearchMarketReport>,
) -> Result<()> {
    let input = &run.input.input;
    let mut calendars = Vec::with_capacity(input.days.len());
    let codes: BTreeSet<_> = input.pool.iter().map(|m| m.security_id.as_str()).collect();
    for day in &input.days {
        let report = reports
            .get(&day.report_id)
            .ok_or_else(|| conflict("research_state_market_report"))?;
        if report.report.id != day.report_id
            || report.report.content_hash != day.report_hash
            || report.report.as_of != day.as_of
            || report.report.session_date != day.session_date
            || report.report.mode != input.mode
            || codes.iter().any(|c| {
                report
                    .selected_securities
                    .binary_search_by(|s| s.as_str().cmp(c))
                    .is_err()
            })
        {
            return Err(conflict("research_state_market_context"));
        }
        calendars.push(&report.market_request.calendar);
        let expected = report
            .features
            .iter()
            .filter(|f| codes.contains(f.security_id.as_str()))
            .map(|f| Ok(project_market_feature(f, content_hash(f)?, day.as_of)))
            .collect::<Result<Vec<_>>>()?;
        if content_hash(&expected)? != content_hash(&day.observations)? {
            return Err(conflict("research_state_market_projection"));
        }
    }
    if content_hash(&merge_calendars(&calendars)?)? != content_hash(&input.calendar)? {
        return Err(conflict("research_state_market_calendar"));
    }
    Ok(())
}
