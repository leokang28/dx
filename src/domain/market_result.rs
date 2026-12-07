use super::{
    error::{DomainError, Result},
    market_features::FeatureSet,
    market_graph::GraphResult,
    market_rules::{CalendarSnapshot, MarketCapabilities, MarketRules, ReturnPolicy},
    policy::content_hash,
    source_read::DailyReadRequest,
    time::Mode,
};
use chrono::{DateTime, NaiveDate, Utc};
use serde::{Deserialize, Serialize};
use uuid::Uuid;
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct MarketRunRequest {
    pub intent_key: String,
    pub input_manifest_id: Uuid,
    pub session_date: NaiveDate,
    pub as_of: DateTime<Utc>,
    pub mode: Mode,
    pub rules: MarketRules,
    pub return_policy: ReturnPolicy,
    pub calendar: CalendarSnapshot,
    pub numeric_environment: String,
}
impl MarketRunRequest {
    fn validate_shape(&self) -> Result<()> {
        self.rules.validate()?;
        self.return_policy.validate()?;
        self.calendar.validate()?;
        if self.intent_key.is_empty()
            || self.intent_key.len() > 128
            || self.input_manifest_id.is_nil()
        {
            return Err(DomainError::invalid(
                "intent",
                "explicit bounded intent and manifest required",
            ));
        }
        if self.mode != Mode::Exploratory {
            return Err(DomainError::new(
                "capability_missing",
                "mode",
                "observed_daily market baseline currently supports exploratory only",
            ));
        }
        Ok(())
    }
    pub fn validate(&self) -> Result<()> {
        self.validate_shape()?;
        if self.numeric_environment != env!("DX_NUMERIC_ENV") {
            return Err(DomainError::new(
                "version_mismatch",
                "numeric_environment",
                "frozen numeric environment differs from this executable",
            ));
        }
        self.validate_coordinates()
    }
    pub(crate) fn validate_recorded(&self) -> Result<()> {
        self.validate_shape()?;
        if !super::episode_contract::digest(&self.numeric_environment) {
            return Err(DomainError::new(
                "version_mismatch",
                "numeric_environment",
                "recorded numeric environment digest required",
            ));
        }
        self.validate_coordinates()
    }
    fn validate_coordinates(&self) -> Result<()> {
        if self.calendar.to
            != self
                .session_date
                .succ_opt()
                .ok_or_else(|| DomainError::invalid("session", "date overflow"))?
            || self.calendar.days.get(&self.session_date) != Some(&true)
        {
            return Err(DomainError::invalid(
                "calendar",
                "calendar must end on scoring session",
            ));
        }
        DailyReadRequest {
            from: self.session_date,
            to: self.calendar.to,
            as_of: self.as_of,
            securities: None,
        }
        .validate()?;
        Ok(())
    }
    pub fn identity_hash(&self) -> Result<String> {
        self.validate()?;
        content_hash(&(
            self.input_manifest_id,
            self.session_date,
            self.as_of,
            self.mode,
            &self.rules,
            &self.return_policy,
            &self.calendar,
            &self.numeric_environment,
            env!("DX_BUILD_FINGERPRINT"),
        ))
    }
}
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct MarketRun {
    pub id: Uuid,
    pub input_manifest_id: Uuid,
    pub session_date: NaiveDate,
    pub as_of: DateTime<Utc>,
    pub sealed: bool,
    pub security_count: usize,
    pub content_hash: Option<String>,
}
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct MarketRunResult {
    pub run: MarketRun,
    pub capabilities: MarketCapabilities,
    pub features: FeatureSet,
    pub graph: GraphResult,
}

/// Hash rows before opening a final transaction; the seal compares compact digests.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct MarketOutputManifest {
    pub feature_hashes: Vec<String>,
    pub edge_hashes: Vec<String>,
    pub group_hashes: Vec<String>,
    pub feature_summary: FeatureSummary,
    pub graph_summary: GraphSummary,
    pub capabilities: MarketCapabilities,
    pub material_hash: String,
}
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct FeatureSummary {
    pub coverage: Vec<super::market_features::MarketDayCoverage>,
    pub factor_level: String,
    pub rule_hash: String,
}
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct GraphSummary {
    pub status: String,
    pub candidate_count: usize,
    pub possible_pairs: usize,
    pub compared_pairs: usize,
    pub insufficient_overlap_pairs: usize,
    pub constant_pairs: usize,
    pub null: super::market_graph::NullSummary,
}
impl MarketOutputManifest {
    pub fn new(
        features: &FeatureSet,
        graph: &GraphResult,
        capabilities: &MarketCapabilities,
    ) -> Result<Self> {
        if features
            .features
            .windows(2)
            .any(|w| w[0].security_id >= w[1].security_id)
        {
            return Err(DomainError::invalid(
                "features",
                "unique sorted security identities required",
            ));
        }
        let feature_hashes = features
            .features
            .iter()
            .map(content_hash)
            .collect::<Result<_>>()?;
        let mut edges = graph.edges.iter().collect::<Vec<_>>();
        edges.sort_by(|a, b| a.left.cmp(&b.left).then(a.right.cmp(&b.right)));
        let edge_hashes = edges.iter().map(content_hash).collect::<Result<_>>()?;
        let mut groups = graph.groups.iter().collect::<Vec<_>>();
        groups.sort_by(|a, b| a.id.cmp(&b.id));
        let group_hashes = groups.iter().map(content_hash).collect::<Result<_>>()?;
        let feature_summary = FeatureSummary {
            coverage: features.coverage.clone(),
            factor_level: features.factor_level.clone(),
            rule_hash: features.rule_hash.clone(),
        };
        let graph_summary = GraphSummary {
            status: graph.status.clone(),
            candidate_count: graph.candidate_count,
            possible_pairs: graph.possible_pairs,
            compared_pairs: graph.compared_pairs,
            insufficient_overlap_pairs: graph.insufficient_overlap_pairs,
            constant_pairs: graph.constant_pairs,
            null: graph.null.clone(),
        };
        let material_hash = content_hash(&(
            "market-output-v1",
            &feature_hashes,
            &edge_hashes,
            &group_hashes,
            &feature_summary,
            &graph_summary,
            capabilities,
        ))?;
        Ok(Self {
            feature_hashes,
            edge_hashes,
            group_hashes,
            feature_summary,
            graph_summary,
            capabilities: capabilities.clone(),
            material_hash,
        })
    }
    pub fn validate(&self) -> Result<()> {
        if self.material_hash
            != content_hash(&(
                "market-output-v1",
                &self.feature_hashes,
                &self.edge_hashes,
                &self.group_hashes,
                &self.feature_summary,
                &self.graph_summary,
                &self.capabilities,
            ))?
        {
            return Err(DomainError::new(
                "context_conflict",
                "market_output",
                "market output manifest changed",
            ));
        }
        Ok(())
    }
}
