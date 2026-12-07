//! Source capability is independent of sample sufficiency, model implementation and validity.
//! These server-derived indexes bind complete family reference sets in the frozen source
//! inventory. Hash shape checks here do not establish the existence of external evidence.
use super::{
    episode_contract::digest,
    error::{DomainError, Result},
    policy::content_hash,
    record::Provenance,
    research_request::ResearchResponse,
    research_rules::ResearchRules,
    state_inputs::bounded_encoding,
    time::{Mode, TimeEvidence, validate_timestamp},
};
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ResearchFeatureFamily {
    PriceHistory,
    TurnoverHistory,
    MarketProxy,
    HistoricalIndustry,
    HistoricalStyle,
    HistoricalConcept,
    News,
    AbnormalGroups,
    DynamicLinks,
    ValidatedMembers,
    States,
}
impl ResearchFeatureFamily {
    pub const ALL: [Self; 11] = [
        Self::PriceHistory,
        Self::TurnoverHistory,
        Self::MarketProxy,
        Self::HistoricalIndustry,
        Self::HistoricalStyle,
        Self::HistoricalConcept,
        Self::News,
        Self::AbnormalGroups,
        Self::DynamicLinks,
        Self::ValidatedMembers,
        Self::States,
    ];

    fn name(self) -> &'static str {
        match self {
            Self::PriceHistory => "price_history",
            Self::TurnoverHistory => "turnover_history",
            Self::MarketProxy => "market_proxy",
            Self::HistoricalIndustry => "historical_industry",
            Self::HistoricalStyle => "historical_style",
            Self::HistoricalConcept => "historical_concept",
            Self::News => "news",
            Self::AbnormalGroups => "abnormal_groups",
            Self::DynamicLinks => "dynamic_links",
            Self::ValidatedMembers => "validated_members",
            Self::States => "states",
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "status", rename_all = "snake_case", deny_unknown_fields)]
pub enum ResearchCapabilityEvidence {
    Available {
        source_ref_hash: String,
        rule_hash: String,
        known_at: TimeEvidence,
        /// Actual receipt is retained even when exploratory publication precedes it.
        received_at: DateTime<Utc>,
        limitations: Vec<String>,
    },
    Missing {
        reason: String,
    },
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ResearchCapabilityDay {
    pub source_day_hash: String,
    pub as_of: DateTime<Utc>,
    pub mode: Mode,
    pub provenance: Provenance,
    pub families: BTreeMap<ResearchFeatureFamily, ResearchCapabilityEvidence>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
pub enum ResearchBaseline {
    B0,
    B1,
    B2,
    B3,
    B4,
    B5,
    B6,
}
impl ResearchBaseline {
    pub const ALL: [Self; 7] = [
        Self::B0,
        Self::B1,
        Self::B2,
        Self::B3,
        Self::B4,
        Self::B5,
        Self::B6,
    ];
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ResearchCapabilityStatus {
    Supported,
    Degraded,
    Unsupported,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ResearchBaselineCapability {
    pub status: ResearchCapabilityStatus,
    /// Includes partly covered families; partial_families identifies their scope.
    pub actual_feature_families: Vec<ResearchFeatureFamily>,
    pub actual_name: String,
    pub missing_families: Vec<ResearchFeatureFamily>,
    pub partial_families: Vec<ResearchFeatureFamily>,
    pub limitations: Vec<String>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ResearchCapabilities {
    pub sources: Vec<ResearchCapabilityDay>,
    pub response: ResearchResponse,
    pub random_seed: String,
    pub rule_version: String,
    pub rule_hash: String,
    pub baselines: BTreeMap<ResearchBaseline, ResearchBaselineCapability>,
    pub limited_scope: bool,
    pub research_eligible: bool,
    pub content_hash: String,
}

fn invalid(field: &str) -> DomainError {
    DomainError::invalid(
        field,
        "complete bounded source capability evidence required",
    )
}
fn capacity() -> DomainError {
    DomainError::new(
        "capacity_exceeded",
        "research_capability_bytes",
        "capability evidence and matrix exceed the registered frozen byte budget",
    )
}

fn validate_sources(sources: &[ResearchCapabilityDay], rules: &ResearchRules) -> Result<()> {
    if sources.is_empty() {
        return Err(invalid("research_capability_sources"));
    }
    if sources.len() > rules.maximum_sessions {
        return Err(DomainError::new(
            "capacity_exceeded",
            "research_capability_sources",
            "capability sources exceed the registered session budget",
        ));
    }
    bounded_encoding(&sources, rules.maximum_frozen_bytes).map_err(|_| capacity())?;
    let first = &sources[0];
    let mut hashes = BTreeSet::new();
    let mut previous = None;
    for day in sources {
        validate_timestamp(day.as_of, "research_capability_as_of")?;
        if !digest(&day.source_day_hash)
            || !hashes.insert(&day.source_day_hash)
            || previous.is_some_and(|as_of| as_of >= day.as_of)
            || day.mode != Mode::Exploratory
            || day.mode != first.mode
            || day.provenance != first.provenance
        {
            return Err(invalid("research_capability_context"));
        }
        previous = Some(day.as_of);
        if day.families.len() != ResearchFeatureFamily::ALL.len()
            || ResearchFeatureFamily::ALL
                .iter()
                .any(|family| !day.families.contains_key(family))
        {
            return Err(invalid("research_capability_families"));
        }
        for evidence in day.families.values() {
            match evidence {
                ResearchCapabilityEvidence::Available {
                    source_ref_hash,
                    rule_hash,
                    known_at,
                    received_at,
                    limitations,
                } => {
                    known_at.validate("research_capability_known_at")?;
                    validate_timestamp(*received_at, "research_capability_received_at")?;
                    if !digest(source_ref_hash)
                        || !digest(rule_hash)
                        || known_at.at().is_none_or(|at| at > day.as_of)
                        || limitations.iter().any(|reason| reason.trim().is_empty())
                    {
                        return Err(invalid("research_capability_evidence"));
                    }
                }
                ResearchCapabilityEvidence::Missing { reason } if reason.trim().is_empty() => {
                    return Err(invalid("research_capability_missing_reason"));
                }
                ResearchCapabilityEvidence::Missing { .. } => {}
            }
        }
    }
    Ok(())
}

fn families(
    baseline: ResearchBaseline,
) -> (Vec<ResearchFeatureFamily>, Vec<ResearchFeatureFamily>) {
    use ResearchBaseline::*;
    use ResearchFeatureFamily::*;
    if baseline == B0 {
        return (vec![], vec![]);
    }
    let mut required = vec![PriceHistory, TurnoverHistory];
    let mut optional = vec![];
    if baseline != B1 {
        required.push(MarketProxy);
        optional.extend([HistoricalIndustry, HistoricalStyle]);
    }
    match baseline {
        B3 => required.push(HistoricalConcept),
        B4 => required.push(News),
        B5 => required.push(AbnormalGroups),
        B6 => {
            required.extend([News, AbnormalGroups, DynamicLinks, States]);
            optional.push(ValidatedMembers);
        }
        _ => {}
    }
    (required, optional)
}

fn actual_name(
    baseline: ResearchBaseline,
    actual: &[ResearchFeatureFamily],
    response: &ResearchResponse,
) -> String {
    use ResearchFeatureFamily::{PriceHistory, TurnoverHistory};
    if baseline == ResearchBaseline::B0 {
        return match response {
            ResearchResponse::Binary { .. } => "seeded_random+training_target_rate",
            ResearchResponse::Continuous {} => "seeded_random+training_target_mean",
        }
        .into();
    }
    let b1 = actual.contains(&PriceHistory) && actual.contains(&TurnoverHistory);
    let mut parts = if b1 { vec!["B1"] } else { vec![] };
    parts.extend(
        actual
            .iter()
            .filter(|family| !b1 || !matches!(family, PriceHistory | TurnoverHistory))
            .map(|family| family.name()),
    );
    if parts.is_empty() {
        "unavailable".into()
    } else {
        parts.join("+")
    }
}

/// Only accepts server-derived source evidence, never a requested capability status.
/// Per-sample missing prices, empty pools and insufficient training counts belong in
/// the sample ledger. Available PriceHistory permits later momentum/volatility
/// derivation from the price sequence; it does not claim those models already exist.
pub fn derive_capabilities(
    sources: Vec<ResearchCapabilityDay>,
    response: &ResearchResponse,
    random_seed: &str,
    rules: &ResearchRules,
) -> Result<ResearchCapabilities> {
    rules.validate()?;
    validate_sources(&sources, rules)?;
    if random_seed.len() != 16
        || !random_seed
            .bytes()
            .all(|byte| byte.is_ascii_digit() || (b'a'..=b'f').contains(&byte))
    {
        return Err(invalid("research_random_seed"));
    }
    let threshold = response.threshold()?;
    let mut response = response.clone();
    if let ResearchResponse::Binary {
        threshold: value, ..
    } = &mut response
    {
        *value = threshold.expect("binary threshold").normalize().to_string();
    }
    let counts: BTreeMap<_, _> = ResearchFeatureFamily::ALL
        .into_iter()
        .map(|family| {
            let available = sources
                .iter()
                .filter(|day| {
                    matches!(
                        day.families[&family],
                        ResearchCapabilityEvidence::Available { .. }
                    )
                })
                .count();
            (family, available)
        })
        .collect();
    let mut baselines = BTreeMap::new();
    for baseline in ResearchBaseline::ALL {
        let (required, optional) = families(baseline);
        let selected: BTreeSet<_> = required.iter().chain(&optional).copied().collect();
        let actual: Vec<_> = selected.iter().copied().filter(|f| counts[f] > 0).collect();
        let missing_families: Vec<_> = selected
            .iter()
            .copied()
            .filter(|f| counts[f] == 0)
            .collect();
        let partial_families: Vec<_> = selected
            .iter()
            .copied()
            .filter(|f| counts[f] > 0 && counts[f] < sources.len())
            .collect();
        let status = if required.iter().any(|f| counts[f] == 0) {
            ResearchCapabilityStatus::Unsupported
        } else if !missing_families.is_empty() || !partial_families.is_empty() {
            ResearchCapabilityStatus::Degraded
        } else {
            ResearchCapabilityStatus::Supported
        };
        let mut limitations = BTreeSet::from(["exploratory_not_research_eligible".to_string()]);
        if sources[0].provenance == Provenance::Synthetic {
            limitations.insert("synthetic_evidence_not_source_capability_proof".into());
        }
        if baseline == ResearchBaseline::B0 {
            limitations.insert("training_partition_only_sample_sufficiency_not_evaluated".into());
        }
        for family in selected {
            if partial_families.contains(&family) {
                limitations.insert(format!("partial_source_days:{}", family.name()));
            }
            for day in &sources {
                match &day.families[&family] {
                    ResearchCapabilityEvidence::Available {
                        limitations: reasons,
                        known_at,
                        ..
                    } => {
                        limitations.extend(reasons.iter().cloned());
                        if matches!(known_at, TimeEvidence::Unverified { .. }) {
                            limitations.insert(format!("unverified_known_at:{}", family.name()));
                        }
                    }
                    ResearchCapabilityEvidence::Missing { reason } => {
                        limitations.insert(format!("{}:{reason}", family.name()));
                    }
                }
            }
        }
        baselines.insert(
            baseline,
            ResearchBaselineCapability {
                status,
                actual_name: actual_name(baseline, &actual, &response),
                actual_feature_families: actual,
                missing_families,
                partial_families,
                limitations: limitations.into_iter().collect(),
            },
        );
        bounded_encoding(&(&sources, &baselines), rules.maximum_frozen_bytes)
            .map_err(|_| capacity())?;
    }
    let limited_scope = baselines
        .values()
        .any(|baseline| baseline.status != ResearchCapabilityStatus::Supported);
    let mut result = ResearchCapabilities {
        sources,
        response,
        random_seed: random_seed.into(),
        rule_version: rules.version.clone(),
        rule_hash: rules.content_hash()?,
        baselines,
        limited_scope,
        research_eligible: false,
        content_hash: "0".repeat(64),
    };
    bounded_encoding(&result, rules.maximum_frozen_bytes).map_err(|_| capacity())?;
    result.content_hash = content_hash(&(
        "research-capabilities-v1",
        &result.sources,
        &result.response,
        &result.random_seed,
        &result.rule_version,
        &result.rule_hash,
        &result.baselines,
        result.limited_scope,
        result.research_eligible,
    ))?;
    Ok(result)
}

#[cfg(test)]
#[path = "research_capability_tests.rs"]
mod tests;
