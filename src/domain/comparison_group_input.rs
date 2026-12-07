//! Original group inventories and current residual bodies. Repository roots are verified by adapters.
use super::{
    comparison_features::{ComparisonFeatureContext, ComparisonSourceReference, feature_conflict},
    comparison_rules::ComparisonRules,
    daily_report::ReportReadContext,
    episode_contract::{EpisodeObservation, EpisodeRules, capacity, digest},
    error::Result,
    market_features::SecurityFeature,
    market_graph::{CandidateGroup, GraphResult},
    market_result::{GraphSummary, MarketRun},
    market_rules::{MAX_GRAPH_CANDIDATES, MarketCapabilities},
    policy::content_hash,
    research_capabilities::ResearchFeatureFamily,
    source_read::exchange_for_code,
    state_inputs::bounded_encoding,
    state_numeric as n,
    theme_evidence::MAX_THEME_LINKS,
    theme_market::{MarketEvidenceProjection, MarketProjectionStatus, project_market_groups},
};
use rust_decimal::Decimal;
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};
use uuid::Uuid;

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ComparisonGroupWindow {
    pub report_id: Uuid,
    pub run: MarketRun,
    pub rule_hash: String,
    pub capabilities: MarketCapabilities,
    pub graph: GraphSummary,
    pub complete_inventory: bool,
    pub expected_groups: usize,
    pub groups: Vec<CandidateGroup>,
    pub projection: MarketEvidenceProjection,
    /// None is unavailable; Some must contain the full union of all original group members.
    pub member_features: Option<Vec<SecurityFeature>>,
    pub source: String,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ComparisonGroupInput {
    pub context: ComparisonFeatureContext,
    pub report_id: Uuid,
    pub observation: EpisodeObservation,
    pub window: Option<ComparisonGroupWindow>,
}

#[derive(Serialize)]
pub(super) struct ValidatedGroups {
    pub missing: Option<&'static str>,
    pub complete: bool,
    #[serde(serialize_with = "serialize_residuals")]
    pub abs_z: BTreeMap<String, Option<Decimal>>,
}

fn serialize_residuals<S: serde::Serializer>(
    values: &BTreeMap<String, Option<Decimal>>,
    serializer: S,
) -> std::result::Result<S::Ok, S::Error> {
    use serde::ser::SerializeMap;
    let mut map = serializer.serialize_map(Some(values.len()))?;
    for (key, value) in values {
        map.serialize_entry(key, &value.map(n::store))?;
    }
    map.end()
}

/// These are the original M1 serialized analytics; no source money is converted to float.
pub(super) fn analytic(value: &str) -> Result<Decimal> {
    let v = n::number(value)?;
    if v.scale() > 12 || n::store(v) != value {
        return Err(feature_conflict("comparison_group_original_analytic"));
    }
    Ok(v)
}

impl ComparisonGroupInput {
    pub(super) fn validate(&self, rules: &ComparisonRules) -> Result<()> {
        GroupInputView::from(self).validate_context(rules)
    }
}

/// Borrowed shape has the exact encoding of the public owned input.
#[derive(Serialize)]
pub(super) struct GroupInputView<'a> {
    pub context: &'a ComparisonFeatureContext,
    pub report_id: Uuid,
    pub observation: &'a EpisodeObservation,
    pub window: Option<&'a ComparisonGroupWindow>,
}
impl<'a> From<&'a ComparisonGroupInput> for GroupInputView<'a> {
    fn from(input: &'a ComparisonGroupInput) -> Self {
        Self {
            context: &input.context,
            report_id: input.report_id,
            observation: &input.observation,
            window: input.window.as_ref(),
        }
    }
}
impl GroupInputView<'_> {
    pub(super) fn validate_context(&self, rules: &ComparisonRules) -> Result<()> {
        rules.validate()?;
        self.context.validate()?;
        self.observation.validate(&EpisodeRules::baseline())?;
        bounded_encoding(self, rules.maximum_batch_bytes)?;
        if self.report_id.is_nil() || self.observation.provenance != self.context.provenance {
            return Err(feature_conflict("comparison_group_original_context"));
        }
        Ok(())
    }
}

fn member(feature: &SecurityFeature, window: &ComparisonGroupWindow) -> Result<Option<Decimal>> {
    exchange_for_code(&feature.security_id)?;
    if feature.session_date != window.run.session_date
        || feature.residuals.windows(2).any(|p| p[0].date >= p[1].date)
        || !["accepted", "missing_current", "rejected_current"]
            .contains(&feature.source_status.as_str())
    {
        return Err(feature_conflict("comparison_group_member_context"));
    }
    if feature.residuals.len() > 60 {
        return Err(capacity("comparison_group_residuals"));
    }
    for point in &feature.residuals {
        if point.date > window.run.session_date
            || ![
                "anomaly",
                "normal",
                "boundary_ambiguous",
                "insufficient_history",
                "return_unavailable",
                "factor_coverage_insufficient",
                "singular_design",
            ]
            .contains(&point.status.as_str())
        {
            return Err(feature_conflict("comparison_group_residual_context"));
        }
        for value in [&point.residual, &point.z].into_iter().flatten() {
            analytic(value)?;
        }
        if let Some(fit) = &point.fit {
            if fit.training_from > fit.training_to
                || fit.training_to >= point.date
                || !(3..=200).contains(&fit.observations)
                || !digest(&fit.training_hash)
                || analytic(&fit.residual_scale)? <= Decimal::ZERO
            {
                return Err(feature_conflict("comparison_group_training_context"));
            }
            for v in [&fit.intercept, &fit.market_slope, &fit.residual_center] {
                analytic(v)?;
            }
        }
    }
    let Some(point) = feature.residuals.last() else {
        return Ok(None);
    };
    if feature.source_status != "accepted"
        || !feature.graph_qualified
        || !feature.candidate
        || point.date != window.run.session_date
        || point.fit.is_none()
        || point.residual.is_none()
        || !["anomaly", "normal", "boundary_ambiguous"].contains(&point.status.as_str())
    {
        return Ok(None);
    }
    point
        .z
        .as_deref()
        .map(|v| analytic(v).map(|v| v.abs()))
        .transpose()
}

pub(super) fn validate_window(
    context: &ComparisonFeatureContext,
    report_id: Uuid,
    window: &ComparisonGroupWindow,
    inventory: &BTreeMap<String, ComparisonSourceReference>,
    rules: &ComparisonRules,
) -> Result<ValidatedGroups> {
    bounded_encoding(&inventory, rules.maximum_frozen_bytes)?;
    if window.expected_groups > MAX_GRAPH_CANDIDATES
        || window.groups.len() > MAX_GRAPH_CANDIDATES
        || window.run.security_count > 10000
        || window.graph.candidate_count > 10000
        || window.graph.null.requested > 9999
        || window.graph.null.maxima.len() > 9999
        || window
            .member_features
            .as_ref()
            .is_some_and(|v| v.len() > 10000)
    {
        return Err(capacity("comparison_group_inventory"));
    }
    let run = &window.run;
    if window.report_id != report_id
        || run.id.is_nil()
        || run.input_manifest_id.is_nil()
        || run.as_of != context.trigger_at
        || !run.sealed
        || run.content_hash.as_deref().is_none_or(|h| !digest(h))
        || !digest(&window.rule_hash)
        || run.session_date
            != run
                .as_of
                .with_timezone(&chrono_tz::Asia::Shanghai)
                .date_naive()
        || run.as_of < super::outcome_plan::session_close(run.session_date)?
        || window.expected_groups != window.groups.len()
        || window.groups.windows(2).any(|p| p[0].id >= p[1].id)
    {
        return Err(feature_conflict("comparison_group_window_context"));
    }
    let source = inventory
        .get(&window.source)
        .ok_or_else(|| feature_conflict("comparison_group_reference"))?;
    source.validate_for(context)?;
    if source.fingerprint()? != window.source
        || source.family != ResearchFeatureFamily::AbnormalGroups
        || source.source_as_of != run.as_of
        || source.known_at.at().is_some_and(|at| at < run.as_of)
    {
        return Err(feature_conflict("comparison_group_reference"));
    }
    let graph = &window.graph;
    let null = &graph.null;
    let evaluated = graph
        .compared_pairs
        .checked_add(graph.insufficient_overlap_pairs)
        .and_then(|v| v.checked_add(graph.constant_pairs))
        .ok_or_else(|| capacity("comparison_group_pairs"))?;
    if graph.candidate_count > run.security_count
        || null.universe_size > run.security_count
        || graph.candidate_count > null.universe_size
        || graph.possible_pairs
            != graph.candidate_count * graph.candidate_count.saturating_sub(1) / 2
        || evaluated > graph.possible_pairs
        || (graph.status == "complete" && evaluated != graph.possible_pairs)
        || (graph.status == "complete" && graph.candidate_count > MAX_GRAPH_CANDIDATES)
        || !(19..=9999).contains(&null.requested)
        || null.completed > null.requested
        || null.capacity_exceeded > null.completed
        || null.maxima.len() != null.completed
        || (null.status == "not_evaluated" && null.completed != 0)
        || !digest(&null.input_hash)
        || (null.status == "complete"
            && (null.completed != null.requested || null.capacity_exceeded * 20 > null.requested))
        || !["complete", "null_unavailable", "not_evaluated"].contains(&null.status.as_str())
    {
        return Err(feature_conflict("comparison_group_graph_summary"));
    }
    for value in &null.maxima {
        if !(Decimal::ZERO..=Decimal::ONE).contains(&analytic(value)?) {
            return Err(feature_conflict("comparison_group_null_maximum"));
        }
    }
    let mut members = BTreeSet::new();
    let mut references = 0usize;
    for group in &window.groups {
        references = references
            .checked_add(group.members.len())
            .ok_or_else(|| capacity("comparison_group_members"))?;
        if references > MAX_THEME_LINKS {
            return Err(capacity("comparison_group_members"));
        }
        let count = group.members.len();
        if !(3..=MAX_GRAPH_CANDIDATES).contains(&count)
            || group.members.windows(2).any(|p| p[0] >= p[1])
            || group.id != content_hash(&(run.session_date, &window.rule_hash, &group.members))?
            || group.edge_count < count - 1
            || group.edge_count > count * (count - 1) / 2
            || group.bridges > count - 1
            || group.edge_count > graph.compared_pairs
            || !(Decimal::ZERO..=Decimal::ONE).contains(&analytic(&group.density)?)
            || analytic(&group.weakest_edge)? <= Decimal::ZERO
            || analytic(&group.weakest_edge)? > Decimal::ONE
        {
            return Err(feature_conflict("comparison_group_body"));
        }
        // Verify the original M1 analytic formula exactly; new aggregates below use Decimal.
        if group.density
            != super::market_numeric::store(
                2. * group.edge_count as f64 / (count * (count - 1)) as f64,
            )?
        {
            return Err(feature_conflict("comparison_group_density"));
        }
        for code in &group.members {
            exchange_for_code(code)?;
            members.insert(code.clone());
        }
    }
    if members.len() > graph.candidate_count {
        return Err(feature_conflict("comparison_group_candidate_universe"));
    }
    let projection = project_market_groups(
        window.report_id,
        &ReportReadContext {
            as_of: run.as_of,
            mode: context.mode,
            input_manifest_id: run.input_manifest_id,
        },
        source.received_at,
        run,
        &GraphResult {
            status: graph.status.clone(),
            candidate_count: graph.candidate_count,
            possible_pairs: graph.possible_pairs,
            compared_pairs: graph.compared_pairs,
            insufficient_overlap_pairs: graph.insufficient_overlap_pairs,
            constant_pairs: graph.constant_pairs,
            edges: vec![],
            groups: window.groups.clone(),
            null: null.clone(),
        },
        &window.capabilities,
    )?;
    if content_hash(&projection)? != content_hash(&window.projection)? {
        return Err(feature_conflict("comparison_group_original_projection"));
    }
    let mut abs_z = BTreeMap::new();
    if let Some(features) = &window.member_features {
        if features.len() != members.len()
            || features.iter().map(|f| &f.security_id).ne(members.iter())
        {
            return Err(feature_conflict("comparison_group_member_inventory"));
        }
        for feature in features {
            abs_z.insert(feature.security_id.clone(), member(feature, window)?);
        }
    }
    let complete =
        window.complete_inventory && projection.status != MarketProjectionStatus::Unavailable;
    let missing = if !complete {
        Some("original_group_inventory_incomplete")
    } else if source.known_at.at().is_none() {
        Some("group_source_time_unknown")
    } else {
        None
    };
    Ok(ValidatedGroups {
        missing,
        complete,
        abs_z,
    })
}
