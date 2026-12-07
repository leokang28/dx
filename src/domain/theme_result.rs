//! Frozen evidence-run requests, typed observations and reproducible output manifests.
use super::{
    daily_report::ReportReadContext,
    error::{DomainError, Result},
    policy::{ReadContext, content_hash},
    replay::RetryPolicy,
    theme_evidence::{LinkKind, MAX_THEME_LINKS, ThemeEvidenceRef, ThemeLinkEvidence, ThemeOrigin},
    theme_market::{MarketProjectionStatus, MarketThemeObservation},
    theme_news::NewsThemeObservation,
    time::{Mode, validate_timestamp},
};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use uuid::Uuid;

pub const THEME_RULE_VERSION: &str = "m2-evidence-v1";
pub const MAX_THEME_OBSERVATIONS: usize = 21024;
pub fn theme_rule_hash() -> Result<String> {
    content_hash(&(
        THEME_RULE_VERSION,
        MAX_THEME_OBSERVATIONS,
        MAX_THEME_LINKS,
        "news_same_clause_unambiguous_subject",
        "group_not_independent_validation",
        "m0_frozen_business_selection",
    ))
}
fn rule_version() -> String {
    THEME_RULE_VERSION.into()
}
fn retry() -> RetryPolicy {
    RetryPolicy {
        unit_timeout_seconds: 300,
        progress_timeout_seconds: 360,
        ..Default::default()
    }
}
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ThemeRunRequest {
    pub intent_key: String,
    pub report_id: Uuid,
    pub context: ReportReadContext,
    pub business_context: Option<ReadContext>,
    #[serde(default = "rule_version")]
    pub rule_version: String,
    #[serde(default = "retry")]
    pub retry: RetryPolicy,
}
impl ThemeRunRequest {
    pub fn validate(&self) -> Result<()> {
        self.retry.validate()?;
        validate_timestamp(self.context.as_of, "as_of")?;
        if self.intent_key.trim().is_empty()
            || self.intent_key.len() > 128
            || self.report_id.is_nil()
            || self.context.input_manifest_id.is_nil()
            || self.rule_version != THEME_RULE_VERSION
        {
            return Err(DomainError::invalid(
                "theme_request",
                "bounded intent and explicit supported context required",
            ));
        }
        if self.context.mode != Mode::Exploratory {
            return Err(DomainError::new(
                "capability_missing",
                "mode",
                "M1-derived evidence supports exploratory only",
            ));
        }
        if let Some(context) = &self.business_context {
            context.validate()?;
            if context.as_of != self.context.as_of || context.mode != self.context.mode {
                return Err(DomainError::new(
                    "context_conflict",
                    "business_context",
                    "business cutoff and mode must match",
                ));
            }
        }
        Ok(())
    }
    pub fn business_hash(&self) -> Result<String> {
        self.validate()?;
        content_hash(&(
            self.report_id,
            &self.context,
            &self.business_context,
            theme_rule_hash()?,
            env!("DX_BUILD_FINGERPRINT"),
        ))
    }
    pub fn dataset_id(&self) -> Option<Uuid> {
        self.business_context.as_ref().map(|c| c.data_version)
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub enum ThemeObservation {
    News {
        news_run_id: Uuid,
        observation: NewsThemeObservation,
    },
    Group {
        market_run_id: Uuid,
        observation: MarketThemeObservation,
    },
    Business {
        link: ThemeLinkEvidence,
    },
}
impl ThemeObservation {
    pub fn origin(&self) -> &ThemeOrigin {
        match self {
            Self::News { observation, .. } => &observation.origin,
            Self::Group { observation, .. } => &observation.origin,
            Self::Business { link } => &link.origin,
        }
    }
    pub fn identity(&self) -> Result<String> {
        self.origin().validate()?;
        match self {
            Self::News {
                news_run_id,
                observation,
            } if !news_run_id.is_nil()
                && observation.candidate_ordinal < 10000
                && !observation.anchor_evidence_id.is_nil()
                && matches!(observation.origin, ThemeOrigin::NewsEvent { .. }) =>
            {
                observation.known_at.validate("known_at")?;
                validate_timestamp(observation.observed_at, "observed_at")?;
                content_hash(&(
                    "theme-news-observation-v1",
                    news_run_id,
                    observation.candidate_ordinal,
                    observation.anchor_evidence_id,
                ))
            }
            Self::Group {
                market_run_id,
                observation,
            } if !market_run_id.is_nil()
                && matches!(observation.origin, ThemeOrigin::MarketGroup { .. }) =>
            {
                observation.known_at.validate("known_at")?;
                validate_timestamp(observation.observed_at, "observed_at")?;
                content_hash(&(
                    "theme-group-observation-v1",
                    market_run_id,
                    &observation.origin,
                ))
            }
            Self::Business { link }
                if link.link_kind == LinkKind::FundamentalLink
                    && matches!(link.origin, ThemeOrigin::BusinessTarget { .. }) =>
            {
                link.validate()?;
                content_hash(&("theme-business-observation-v1", &link.evidence))
            }
            _ => Err(DomainError::invalid(
                "observation",
                "source and observation kind differ",
            )),
        }
    }
}
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct ThemeObservationRow {
    pub id: String,
    pub theme_id: String,
    pub content: ThemeObservation,
}
impl ThemeObservationRow {
    pub fn new(content: ThemeObservation) -> Result<Self> {
        Ok(Self {
            id: content.identity()?,
            theme_id: content.origin().theme_id()?,
            content,
        })
    }
    pub fn validate(&self) -> Result<()> {
        if self.id != self.content.identity()?
            || self.theme_id != self.content.origin().theme_id()?
        {
            return Err(DomainError::new(
                "context_conflict",
                "observation",
                "observation identity differs",
            ));
        }
        if serde_json::to_vec(&self.content)
            .map_err(|_| DomainError::invalid("observation", "cannot encode"))?
            .len()
            > 8192
        {
            return Err(DomainError::new(
                "capacity_exceeded",
                "observation",
                "observation exceeds 8 KiB",
            ));
        }
        Ok(())
    }
}
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct ThemeLinkRow {
    pub id: String,
    pub observation_id: String,
    pub theme_id: String,
    pub evidence: ThemeLinkEvidence,
}
impl ThemeLinkRow {
    pub fn new(observation: &ThemeObservationRow, evidence: ThemeLinkEvidence) -> Result<Self> {
        let row = Self {
            id: content_hash(&(&observation.id, &evidence))?,
            observation_id: observation.id.clone(),
            theme_id: observation.theme_id.clone(),
            evidence,
        };
        row.validate_observation(observation)?;
        Ok(row)
    }
    pub fn validate(&self) -> Result<()> {
        self.evidence.validate()?;
        if self.id != content_hash(&(&self.observation_id, &self.evidence))?
            || self.theme_id != self.evidence.origin.theme_id()?
        {
            return Err(DomainError::new(
                "context_conflict",
                "link",
                "link identity differs",
            ));
        }
        if serde_json::to_vec(&self.evidence)
            .map_err(|_| DomainError::invalid("link", "cannot encode"))?
            .len()
            > 8192
        {
            return Err(DomainError::new(
                "capacity_exceeded",
                "link",
                "link exceeds 8 KiB",
            ));
        }
        Ok(())
    }
    pub fn validate_observation(&self, observation: &ThemeObservationRow) -> Result<()> {
        self.validate()?;
        observation.validate()?;
        let matches = match (&observation.content, &self.evidence.evidence) {
            (
                ThemeObservation::News { observation, .. },
                ThemeEvidenceRef::News {
                    candidate_ordinal,
                    anchor_evidence_id,
                    ..
                },
            ) => {
                observation.candidate_ordinal == *candidate_ordinal
                    && observation.anchor_evidence_id == *anchor_evidence_id
            }
            (
                ThemeObservation::Group { observation, .. },
                ThemeEvidenceRef::Group { group_id, .. },
            ) => {
                observation.origin
                    == ThemeOrigin::MarketGroup {
                        group_id: group_id.clone(),
                    }
            }
            (ThemeObservation::Business { link }, ThemeEvidenceRef::BusinessFact { .. }) => {
                link.evidence == self.evidence.evidence
                    && link.security_id == self.evidence.security_id
            }
            _ => false,
        };
        if !matches
            || self.observation_id != observation.id
            || self.theme_id != observation.theme_id
            || &self.evidence.origin != observation.content.origin()
        {
            return Err(DomainError::new(
                "context_conflict",
                "link_source",
                "link does not belong to observation",
            ));
        }
        Ok(())
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ThemeCounts {
    pub news_observations: usize,
    pub unmapped_news: usize,
    pub ambiguous_news_entities: usize,
    pub unclassified_news: usize,
    pub news_links: usize,
    pub group_observations: usize,
    pub passed_statistical_groups: usize,
    pub trading_links: usize,
    pub business_links: usize,
}
impl ThemeCounts {
    pub fn from_rows(observations: &[ThemeObservationRow], links: &[ThemeLinkRow]) -> Self {
        let linked = links
            .iter()
            .map(|l| &l.observation_id)
            .collect::<std::collections::BTreeSet<_>>();
        let mut counts = Self::default();
        for row in observations {
            match &row.content {
                ThemeObservation::News { observation, .. } => {
                    counts.news_observations += 1;
                    counts.unmapped_news += usize::from(!linked.contains(&row.id));
                    counts.ambiguous_news_entities += observation.ambiguous_entities;
                    counts.unclassified_news += usize::from(observation.event_kind.is_none());
                }
                ThemeObservation::Group { observation, .. } => {
                    counts.group_observations += 1;
                    counts.passed_statistical_groups +=
                        usize::from(observation.statistical_status == "passed_registered_null");
                }
                ThemeObservation::Business { .. } => {}
            }
        }
        for link in links {
            match link.evidence.link_kind {
                LinkKind::NewsLink => counts.news_links += 1,
                LinkKind::TradingLink => counts.trading_links += 1,
                LinkKind::FundamentalLink => counts.business_links += 1,
            }
        }
        counts
    }
}
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct ThemeMarketSummary {
    pub status: MarketProjectionStatus,
    pub graph_status: String,
    pub null_status: String,
    pub null_reason: Option<String>,
}
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct ThemeBusinessSummary {
    pub status: super::theme_business::BusinessProjectionStatus,
    pub dataset_hash: Option<String>,
    pub provenance: Option<super::record::Provenance>,
    pub non_business_relations: usize,
    pub excluded_relations: usize,
    pub retracted_relations: usize,
    pub unavailable_evidence_relations: usize,
    pub source_selection_conflicts: usize,
    pub limitations: Vec<String>,
}
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct ThemeSummary {
    pub counts: ThemeCounts,
    pub market: ThemeMarketSummary,
    pub business: ThemeBusinessSummary,
    pub limitations: Vec<String>,
}
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct ThemeOutputManifest {
    pub business_hash: String,
    pub observation_hashes: BTreeMap<String, String>,
    pub link_hashes: BTreeMap<String, String>,
    pub summary: ThemeSummary,
    pub content_hash: String,
}
impl ThemeOutputManifest {
    pub fn new(
        request: &ThemeRunRequest,
        observations: &[ThemeObservationRow],
        links: &[ThemeLinkRow],
        summary: ThemeSummary,
    ) -> Result<Self> {
        request.validate()?;
        if summary.counts != ThemeCounts::from_rows(observations, links) {
            return Err(DomainError::new(
                "context_conflict",
                "summary",
                "summary counts differ from output",
            ));
        }
        if observations.len() > MAX_THEME_OBSERVATIONS || links.len() > MAX_THEME_LINKS {
            return Err(DomainError::new(
                "capacity_exceeded",
                "theme_output",
                "evidence output budget exceeded",
            ));
        }
        let mut observation_hashes = BTreeMap::new();
        let mut by_id = BTreeMap::new();
        for o in observations {
            o.validate()?;
            if observation_hashes
                .insert(o.id.clone(), content_hash(&o.content)?)
                .is_some()
            {
                return Err(DomainError::invalid(
                    "observations",
                    "duplicate source observation",
                ));
            }
            by_id.insert(&o.id, o);
        }
        let mut link_hashes = BTreeMap::new();
        for l in links {
            l.validate_observation(
                by_id
                    .get(&l.observation_id)
                    .ok_or_else(|| DomainError::invalid("link", "unknown observation"))?,
            )?;
            l.evidence
                .validate_context(request.report_id, request.dataset_id())?;
            if !l
                .evidence
                .visible_at(request.context.as_of, request.context.mode)?
            {
                return Err(DomainError::new(
                    "context_conflict",
                    "link",
                    "link is not visible in requested context",
                ));
            }
            if link_hashes
                .insert(l.id.clone(), content_hash(&l.evidence)?)
                .is_some()
            {
                return Err(DomainError::invalid("links", "duplicate evidence link"));
            }
        }
        let mut out = Self {
            business_hash: request.business_hash()?,
            observation_hashes,
            link_hashes,
            summary,
            content_hash: String::new(),
        };
        out.content_hash = out.fingerprint()?;
        Ok(out)
    }
    fn fingerprint(&self) -> Result<String> {
        content_hash(&(
            THEME_RULE_VERSION,
            &self.business_hash,
            &self.observation_hashes,
            &self.link_hashes,
            &self.summary,
        ))
    }
    pub fn validate(&self) -> Result<()> {
        if self.observation_hashes.len() > MAX_THEME_OBSERVATIONS
            || self.link_hashes.len() > MAX_THEME_LINKS
            || self.content_hash != self.fingerprint()?
        {
            return Err(DomainError::new(
                "context_conflict",
                "theme_output",
                "output manifest changed or exceeds capacity",
            ));
        }
        Ok(())
    }
}
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct ThemeRun {
    pub id: Uuid,
    pub report_id: Uuid,
    pub dataset_id: Option<Uuid>,
    pub context: ReportReadContext,
    pub rule_version: String,
    pub rule_hash: String,
    pub expected_observations: usize,
    pub expected_links: usize,
    pub prepared_hash: String,
    pub sealed: bool,
    pub content_hash: Option<String>,
    pub summary: Option<ThemeSummary>,
}
impl ThemeRun {
    pub fn validate_read(&self, context: &ReportReadContext) -> Result<()> {
        validate_timestamp(context.as_of, "as_of")?;
        if !self.sealed || self.content_hash.is_none() || self.summary.is_none() {
            return Err(DomainError::new(
                "not_ready",
                "theme_run",
                "evidence run is not sealed",
            ));
        }
        if context.as_of != self.context.as_of
            || context.mode != self.context.mode
            || context.input_manifest_id != self.context.input_manifest_id
        {
            return Err(DomainError::new(
                "context_conflict",
                "theme_run",
                "cutoff, mode and input identity must match",
            ));
        }
        Ok(())
    }
}
