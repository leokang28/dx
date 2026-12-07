//! One original candidate day's complete, fixed numeric feature inventory.
use super::{
    comparison_group_sources::ComparisonGroupDay,
    comparison_link_sources::ComparisonLinkDay,
    comparison_market_sources::ComparisonMarketSourceDay,
    comparison_member_sources::ComparisonMemberDay,
    comparison_news_sources::ComparisonNewsDay,
    comparison_price_sources::{ComparisonPriceCandidate, ComparisonPriceDay, PriceSelection},
    comparison_request::ComparisonRequest,
    comparison_samples::{ComparisonFeatureInput, size},
    comparison_state_sources::ComparisonStateProjection,
    error::Result,
    research_queries::ResearchReadContext,
};
use crate::domain::{
    comparison_concept_features::{ComparisonConceptInput, concept_features},
    comparison_features::{
        ComparisonFeatureCell, ComparisonFeatureContext, ComparisonSourceReference,
    },
    comparison_group_features::{PreparedGroupWindow, group_features},
    comparison_link_features::{PreparedLinkWindow, link_features},
    comparison_market_features::market_features,
    comparison_models::{ComparisonModelSchema, comparison_model_schema},
    comparison_news_features::{PreparedNewsWindow, news_features},
    comparison_price_features::price_features,
    comparison_rules::ComparisonRules,
    policy::content_hash,
    research_capabilities::{
        ResearchCapabilities, ResearchCapabilityEvidence, ResearchFeatureFamily,
    },
    state_inputs::conflict,
};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

pub trait ComparisonFeatureRepository {
    fn comparison_feature_day(
        &self,
        request: &ComparisonRequest,
        ordinal: usize,
    ) -> impl Future<Output = Result<ComparisonFeatureDay>> + Send;
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ComparisonMaterialKind {
    Price,
    Market,
    News,
    Groups,
    Links,
    Members,
    States,
}
impl ComparisonMaterialKind {
    pub const ALL: [Self; 7] = [
        Self::Price,
        Self::Market,
        Self::News,
        Self::Groups,
        Self::Links,
        Self::Members,
        Self::States,
    ];
}

/// Only actual source readers can create the constituent tokens.
#[derive(Serialize)]
pub(crate) enum OriginalFeatureMaterial {
    Price(Box<ComparisonPriceDay>),
    Market(Box<ComparisonMarketSourceDay>),
    News(Box<ComparisonNewsDay>),
    Groups(Box<ComparisonGroupDay>),
    Links(Box<ComparisonLinkDay>),
    Members(Box<ComparisonMemberDay>),
    States(Box<ComparisonStateProjection>),
}
macro_rules! field {
    ($value:expr, $name:ident) => {
        match $value {
            OriginalFeatureMaterial::Price(d) => d.$name(),
            OriginalFeatureMaterial::Market(d) => d.$name(),
            OriginalFeatureMaterial::News(d) => d.$name(),
            OriginalFeatureMaterial::Groups(d) => d.$name(),
            OriginalFeatureMaterial::Links(d) => d.$name(),
            OriginalFeatureMaterial::Members(d) => d.$name(),
            OriginalFeatureMaterial::States(d) => d.$name(),
        }
    };
}
impl OriginalFeatureMaterial {
    fn kind(&self) -> ComparisonMaterialKind {
        match self {
            Self::Price(_) => ComparisonMaterialKind::Price,
            Self::Market(_) => ComparisonMaterialKind::Market,
            Self::News(_) => ComparisonMaterialKind::News,
            Self::Groups(_) => ComparisonMaterialKind::Groups,
            Self::Links(_) => ComparisonMaterialKind::Links,
            Self::Members(_) => ComparisonMaterialKind::Members,
            Self::States(_) => ComparisonMaterialKind::States,
        }
    }
    fn same_candidates(&self, expected: &[ComparisonPriceCandidate]) -> bool {
        macro_rules! same {
            ($day:expr, $($path:tt)+) => {
                $day.candidates().len() == expected.len() &&
                $day.candidates().iter().zip(expected).all(|(a,b)|
                    a.sample_id == b.sample_id && a.snapshot_id == b.snapshot_id &&
                    a.population_member == b.population_member && a.$($path)+ == b.members)
            };
        }
        match self {
            Self::Price(d) => same!(d, members),
            Self::Market(d) => same!(d, members),
            Self::News(d) => same!(d, observation.members),
            Self::Groups(d) => same!(d, observation.members),
            Self::Links(d) => same!(d, observation.members),
            Self::Members(d) => same!(d, observation.members),
            Self::States(d) => same!(d, snapshot.observation.members),
        }
    }

    fn cells(
        &self,
        sample_id: &str,
        allowance: usize,
        raw_bytes: usize,
    ) -> Result<Vec<ComparisonFeatureCell>> {
        let rules = ComparisonRules::baseline();
        // Existing projections cap each complete result at one sample. Reserve that
        // workspace in the enclosing allowance, not as an additional byte budget.
        let input_limit = allowance
            .checked_sub(rules.maximum_sample_bytes)
            .and_then(|n| n.checked_sub(raw_bytes + 3))
            .ok_or_else(|| super::history_inputs::capacity("comparison_feature_projection"))?;
        let cells = match self {
            Self::Price(d) => {
                let input = d.price_input(sample_id)?;
                size(&input, input_limit)?;
                price_features(&input, d.sources(), &rules)?
            }
            Self::Market(d) => {
                let input = d.market_input()?;
                size(&input, input_limit)?;
                market_features(&input, d.sources(), &rules)?.cells
            }
            Self::News(d) => {
                let c = d
                    .candidates()
                    .iter()
                    .find(|c| c.sample_id == sample_id)
                    .ok_or_else(|| conflict("comparison_feature_candidate"))?;
                size(&(d.window(), &c.observation), input_limit)?;
                let input = d.news_input(sample_id)?;
                size(&input, input_limit)?;
                news_features(&input, d.sources(), &rules)?.cells
            }
            Self::Groups(d) => {
                let c = d
                    .candidates()
                    .iter()
                    .find(|c| c.sample_id == sample_id)
                    .ok_or_else(|| conflict("comparison_feature_candidate"))?;
                size(&(d.window(), &c.observation), input_limit)?;
                let input = d.group_input(sample_id)?;
                size(&input, input_limit)?;
                group_features(&input, d.sources(), &rules)?.cells
            }
            Self::Links(d) => {
                let c = d
                    .candidates()
                    .iter()
                    .find(|c| c.sample_id == sample_id)
                    .ok_or_else(|| conflict("comparison_feature_candidate"))?;
                size(&(d.window(), &c.observation), input_limit)?;
                let input = d.link_input(sample_id)?;
                size(&input, input_limit)?;
                link_features(&input, d.sources(), &rules)?.cells
            }
            Self::Members(d) => d.features(sample_id)?.cells,
            Self::States(d) => d.features(sample_id)?.cells,
        };
        size(&cells, rules.maximum_sample_bytes)?;
        Ok(cells)
    }
}

#[derive(Debug, Serialize)]
pub struct ComparisonFeatureDay {
    version: String,
    original: ResearchReadContext,
    ordinal: usize,
    candidate_day_hash: String,
    context: ComparisonFeatureContext,
    schema: ComparisonModelSchema,
    candidates: Vec<ComparisonPriceCandidate>,
    source_material_hashes: BTreeMap<ComparisonMaterialKind, String>,
    sources: BTreeMap<String, ComparisonSourceReference>,
    samples: Vec<ComparisonFeatureInput>,
    content_hash: String,
}
impl ComparisonFeatureDay {
    pub(super) fn into_range_parts(self) -> super::comparison_feature_range::DayParts {
        super::comparison_feature_range::DayParts {
            receipt: super::comparison_feature_range::ComparisonFeatureDayReceipt {
                ordinal: self.ordinal,
                candidate_day_hash: self.candidate_day_hash,
                context: self.context,
                candidates: self.candidates.len(),
                source_material_hashes: self.source_material_hashes,
                content_hash: self.content_hash,
            },
            sources: self.sources,
            samples: self.samples,
        }
    }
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
    pub fn schema(&self) -> &ComparisonModelSchema {
        &self.schema
    }
    pub fn candidates(&self) -> &[ComparisonPriceCandidate] {
        &self.candidates
    }
    pub fn source_material_hashes(&self) -> &BTreeMap<ComparisonMaterialKind, String> {
        &self.source_material_hashes
    }
    pub fn sources(&self) -> &BTreeMap<String, ComparisonSourceReference> {
        &self.sources
    }
    pub fn samples(&self) -> &[ComparisonFeatureInput] {
        &self.samples
    }
    pub fn content_hash(&self) -> &str {
        &self.content_hash
    }
}

pub(crate) struct FeatureDayBuilder {
    value: ComparisonFeatureDay,
    maximum: usize,
    next: usize,
    /// Exact encoded prefix size. Immutable material is counted once per family.
    value_bytes: usize,
}
impl FeatureDayBuilder {
    pub(crate) fn new_while_retaining(
        plan: PriceSelection,
        capabilities: &ResearchCapabilities,
        maximum: usize,
        reserved: usize,
    ) -> Result<Self> {
        let available = maximum
            .checked_sub(reserved)
            .ok_or_else(|| super::history_inputs::capacity("comparison_feature_projection"))?;
        let mut result = Self::new(plan, capabilities, available)?;
        result.maximum = maximum;
        Ok(result)
    }

    pub(crate) fn new(
        plan: PriceSelection,
        capabilities: &ResearchCapabilities,
        maximum: usize,
    ) -> Result<Self> {
        if capabilities.sources.iter().any(|d| {
            matches!(
                d.families[&ResearchFeatureFamily::HistoricalConcept],
                ResearchCapabilityEvidence::Available { .. }
            )
        }) {
            return Err(crate::domain::error::DomainError::new(
                "capability_missing",
                "comparison_feature_historical_concepts",
                "current source adapter has no verified historical concept material",
            )
            .into());
        }
        let schema = comparison_model_schema(capabilities, &ComparisonRules::baseline())?;
        let samples = plan
            .candidates
            .iter()
            .map(|c| ComparisonFeatureInput {
                sample_id: c.sample_id.clone(),
                cells: vec![],
            })
            .collect();
        let value = ComparisonFeatureDay {
            version: "comparison-feature-source-day-v1".into(),
            original: plan.original,
            ordinal: plan.ordinal,
            candidate_day_hash: plan.candidate_day_hash,
            context: plan.context,
            schema,
            candidates: plan.candidates,
            source_material_hashes: BTreeMap::new(),
            sources: BTreeMap::new(),
            samples,
            content_hash: "0".repeat(64),
        };
        let value_bytes = size(&value, maximum)?;
        Ok(Self {
            value,
            maximum,
            next: 0,
            value_bytes,
        })
    }
    pub(crate) fn remaining(&self) -> Result<usize> {
        Ok(self.maximum - self.value_bytes)
    }

    pub(crate) fn remaining_while_retaining(&self, reserved: usize) -> Result<usize> {
        self.remaining()?
            .checked_sub(reserved)
            .ok_or_else(|| super::history_inputs::capacity("comparison_feature_projection").into())
    }

    fn grow(&mut self, bytes: usize) -> Result<()> {
        self.value_bytes = self
            .value_bytes
            .checked_add(bytes)
            .filter(|n| *n <= self.maximum)
            .ok_or_else(|| super::history_inputs::capacity("comparison_feature_projection"))?;
        Ok(())
    }

    fn append_cells(&mut self, index: usize, cells: Vec<ComparisonFeatureCell>) -> Result<()> {
        // Array brackets already exist in the prefix; only a nonempty prefix needs a comma.
        let bytes = size(&cells, self.maximum)? - 2
            + usize::from(!cells.is_empty() && !self.value.samples[index].cells.is_empty());
        self.grow(bytes)?;
        self.value.samples[index].cells.extend(cells);
        Ok(())
    }

    fn workspace(&self, bytes: usize) -> Result<()> {
        self.remaining()?
            .checked_sub(bytes)
            .ok_or_else(|| super::history_inputs::capacity("comparison_feature_projection"))?;
        Ok(())
    }

    /// Other already-read material stays live during this family's projection.
    pub(crate) fn accept_while_retaining(
        mut self,
        material: OriginalFeatureMaterial,
        retained_bytes: usize,
        check: impl Fn() -> Result<()>,
    ) -> Result<Self> {
        self.workspace(retained_bytes)?;
        let maximum = self.maximum;
        self.maximum -= retained_bytes;
        let mut result = self.accept(material, check)?;
        result.maximum = maximum;
        Ok(result)
    }

    /// Consume on failure: a rejected family cannot leave a publishable partial result.
    pub(crate) fn accept(
        mut self,
        material: OriginalFeatureMaterial,
        check: impl Fn() -> Result<()>,
    ) -> Result<Self> {
        check()?;
        let kind = material.kind();
        let started = std::time::Instant::now();
        tracing::debug!(target: "dx::comparison", phase="projection_start", day=self.value.ordinal, ?kind, candidates=self.value.candidates.len());
        if ComparisonMaterialKind::ALL.get(self.next) != Some(&kind)
            || field!(&material, original) != &self.value.original
            || field!(&material, ordinal) != self.value.ordinal
            || field!(&material, candidate_day_hash) != self.value.candidate_day_hash
            || !material.same_candidates(&self.value.candidates)
        {
            return Err(conflict("comparison_feature_source_binding").into());
        }
        let raw_bytes = size(&material, self.remaining()?)?;
        // Validate the whole copied inventory against the remaining live workspace.
        size(field!(&material, sources), self.remaining()? - raw_bytes)?;
        for (id, reference) in field!(&material, sources) {
            reference.validate_for(&self.value.context)?;
            if reference.fingerprint()? != *id {
                return Err(conflict("comparison_feature_source_identity").into());
            }
            if let Some(existing) = self.value.sources.get(id) {
                if content_hash(existing)? != content_hash(reference)? {
                    return Err(conflict("comparison_feature_source_collision").into());
                }
            } else {
                // A serialized (key,value) tuple and a one-entry map have equal length.
                self.grow(
                    size(&(id, reference), self.maximum)? - 2
                        + usize::from(!self.value.sources.is_empty()),
                )?;
                self.value.sources.insert(id.clone(), reference.clone());
            }
        }
        let material_hash = field!(&material, content_hash);
        self.grow(
            size(&(kind, material_hash), self.maximum)? - 2
                + usize::from(!self.value.source_material_hashes.is_empty()),
        )?;
        self.value
            .source_material_hashes
            .insert(kind, field!(&material, content_hash).into());
        self.workspace(raw_bytes + 3)?;
        let rules = ComparisonRules::baseline();
        let news = match &material {
            OriginalFeatureMaterial::News(day) if !day.candidates().is_empty() => {
                let available = self
                    .remaining()?
                    .checked_sub(raw_bytes + rules.maximum_sample_bytes + 4)
                    .ok_or_else(|| {
                        super::history_inputs::capacity("comparison_news_preparation")
                    })?;
                Some(PreparedNewsWindow::prepare_checked(
                    day.context(),
                    day.window(),
                    day.sources(),
                    &rules,
                    available,
                    &check,
                )?)
            }
            _ => None,
        };
        let groups = match &material {
            OriginalFeatureMaterial::Groups(day) if !day.candidates().is_empty() => {
                let available = self
                    .remaining()?
                    .checked_sub(raw_bytes + rules.maximum_sample_bytes + 4)
                    .ok_or_else(|| {
                        super::history_inputs::capacity("comparison_group_preparation")
                    })?;
                Some(PreparedGroupWindow::prepare_checked(
                    day.context(),
                    day.window(),
                    day.sources(),
                    &rules,
                    available,
                    &check,
                )?)
            }
            _ => None,
        };
        let links = match &material {
            OriginalFeatureMaterial::Links(day) if !day.candidates().is_empty() => {
                let available = self
                    .remaining()?
                    .checked_sub(raw_bytes + rules.maximum_sample_bytes + 4)
                    .ok_or_else(|| {
                        super::history_inputs::capacity("comparison_link_preparation")
                    })?;
                Some(PreparedLinkWindow::prepare_checked(
                    day.context(),
                    day.window(),
                    day.sources(),
                    &rules,
                    available,
                    &check,
                )?)
            }
            _ => None,
        };
        let prepared_bytes = news.as_ref().map_or(0, PreparedNewsWindow::retained_bytes)
            + groups
                .as_ref()
                .map_or(0, PreparedGroupWindow::retained_bytes)
            + links.as_ref().map_or(0, PreparedLinkWindow::retained_bytes);
        // The market proxy is identical for every candidate on this original day.
        let market = if kind == ComparisonMaterialKind::Market && !self.value.candidates.is_empty()
        {
            Some(material.cells(
                &self.value.candidates[0].sample_id,
                self.remaining()?,
                raw_bytes,
            )?)
        } else {
            None
        };
        let market_bytes = size(&market, self.remaining()?)?;
        for index in 0..self.value.candidates.len() {
            check()?;
            let id = &self.value.candidates[index].sample_id;
            let allowance = self
                .remaining()?
                .checked_sub(market_bytes + prepared_bytes)
                .ok_or_else(|| super::history_inputs::capacity("comparison_feature_projection"))?;
            let cells =
                if let (Some(prepared), OriginalFeatureMaterial::News(day)) = (&news, &material) {
                    self.workspace(
                        raw_bytes + market_bytes + prepared_bytes + rules.maximum_sample_bytes + 4,
                    )?;
                    let candidate = &day.candidates()[index];
                    prepared.features(&candidate.observation)?.cells
                } else if let (Some(prepared), OriginalFeatureMaterial::Groups(day)) =
                    (&groups, &material)
                {
                    self.workspace(
                        raw_bytes + market_bytes + prepared_bytes + rules.maximum_sample_bytes + 4,
                    )?;
                    let candidate = &day.candidates()[index];
                    prepared.features(&candidate.observation)?.cells
                } else if let (Some(prepared), OriginalFeatureMaterial::Links(day)) =
                    (&links, &material)
                {
                    self.workspace(
                        raw_bytes + market_bytes + prepared_bytes + rules.maximum_sample_bytes + 4,
                    )?;
                    let candidate = &day.candidates()[index];
                    prepared.features(&candidate.observation)?.cells
                } else if let Some(cells) = &market {
                    cells.clone()
                } else {
                    material.cells(id, allowance, raw_bytes)?
                };
            let definitions = self.value.schema.definitions();
            let offset = self.value.samples[index].cells.len();
            for (i, cell) in cells.iter().enumerate() {
                let definition = definitions
                    .get(offset + i)
                    .ok_or_else(|| conflict("comparison_feature_columns"))?;
                if cell.key != definition.key {
                    return Err(conflict("comparison_feature_columns").into());
                }
                cell.validate(
                    definition,
                    &self.value.sources,
                    &self.value.context,
                    &ComparisonRules::baseline(),
                )?;
            }
            size(
                &cells,
                allowance.checked_sub(raw_bytes).ok_or_else(|| {
                    super::history_inputs::capacity("comparison_feature_projection")
                })?,
            )?;
            self.append_cells(index, cells)?;
            size(
                &self.value.samples[index],
                ComparisonRules::baseline().maximum_sample_bytes,
            )?;
            if kind == ComparisonMaterialKind::Market {
                let candidate = &self.value.candidates[index];
                let input = ComparisonConceptInput {
                    context: self.value.context.clone(),
                    members: candidate.members.clone(),
                    snapshot: None,
                };
                let cells =
                    concept_features(&input, &BTreeMap::new(), &ComparisonRules::baseline())?;
                size(
                    &(&input, &cells),
                    self.remaining()?
                        .checked_sub(raw_bytes + market_bytes)
                        .ok_or_else(|| {
                            super::history_inputs::capacity("comparison_feature_projection")
                        })?,
                )?;
                self.append_cells(index, cells)?;
            }
            self.workspace(raw_bytes + market_bytes + prepared_bytes + 4)?;
            check()?;
        }
        self.next += 1;
        if size(&self.value, self.maximum)? != self.value_bytes {
            return Err(conflict("comparison_feature_byte_accounting").into());
        }
        check()?;
        tracing::debug!(target: "dx::comparison", phase="projection_complete", day=self.value.ordinal, ?kind, elapsed_ms=started.elapsed().as_millis() as u64, raw_bytes);
        Ok(self)
    }

    pub(crate) fn finish(mut self) -> Result<ComparisonFeatureDay> {
        if self.next != ComparisonMaterialKind::ALL.len()
            || self.value.source_material_hashes.len() != 7
        {
            return Err(conflict("comparison_feature_incomplete_sources").into());
        }
        for sample in &self.value.samples {
            if sample.cells.len() != self.value.schema.definitions().len() {
                return Err(conflict("comparison_feature_columns").into());
            }
            for (cell, definition) in sample.cells.iter().zip(self.value.schema.definitions()) {
                cell.validate(
                    definition,
                    &self.value.sources,
                    &self.value.context,
                    &ComparisonRules::baseline(),
                )?;
            }
            size(sample, ComparisonRules::baseline().maximum_sample_bytes)?;
        }
        self.value.content_hash = content_hash(&self.value)?;
        size(&self.value, self.maximum)?;
        Ok(self.value)
    }
}

#[cfg(test)]
#[path = "comparison_feature_sources_tests.rs"]
mod tests;
