//! Complete original M2 link bodies, not reconstructed from capability counts alone.
use super::{
    comparison_features::{ComparisonFeatureContext, ComparisonSourceReference, feature_conflict},
    comparison_rules::ComparisonRules,
    episode_contract::{EpisodeObservation, EpisodeRules, capacity, digest},
    error::Result,
    policy::content_hash,
    research_capabilities::ResearchFeatureFamily,
    state_inputs::bounded_encoding,
    theme_business::BusinessProjectionStatus,
    theme_evidence::{
        EvidenceQuality, EvidenceSupport, LinkKind, MAX_THEME_LINKS, ThemeEvidenceRef,
    },
    theme_market::MarketProjectionStatus,
    theme_result::{
        MAX_THEME_OBSERVATIONS, THEME_RULE_VERSION, ThemeCounts, ThemeLinkRow, ThemeObservation,
        ThemeObservationRow, ThemeOutputManifest, ThemeRun, theme_rule_hash,
    },
};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};
use uuid::Uuid;

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ComparisonLinkWindow {
    pub run: ThemeRun,
    /// Frozen original business identity; never recomputed with today's build fingerprint.
    pub business_hash: String,
    pub news_run_id: Uuid,
    pub market_run_id: Uuid,
    pub complete_inventory: bool,
    pub observations: Vec<ThemeObservationRow>,
    pub links: Vec<ThemeLinkRow>,
    pub observed_news_links: Option<usize>,
    pub observed_trading_links: Option<usize>,
    pub observed_business_links: Option<usize>,
    pub source: String,
}
impl ComparisonLinkWindow {
    pub fn material_hash(&self) -> Result<String> {
        bounded_encoding(self, ComparisonRules::baseline().maximum_batch_bytes)?;
        content_hash(&(
            "comparison-original-links-v1",
            &self.run,
            &self.business_hash,
            self.news_run_id,
            self.market_run_id,
            self.complete_inventory,
            &self.observations,
            &self.links,
            self.observed_news_links,
            self.observed_trading_links,
            self.observed_business_links,
        ))
    }
    pub(super) fn observed_counts(&self) -> [Option<usize>; 3] {
        [
            self.observed_news_links,
            self.observed_trading_links,
            self.observed_business_links,
        ]
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ComparisonLinkInput {
    pub context: ComparisonFeatureContext,
    pub report_id: Uuid,
    pub observation: EpisodeObservation,
    pub window: Option<ComparisonLinkWindow>,
}
impl ComparisonLinkInput {
    pub(super) fn validate(&self, rules: &ComparisonRules) -> Result<()> {
        LinkInputView::from(self).validate_context(rules)
    }
}

#[derive(Serialize)]
pub(super) struct LinkInputView<'a> {
    pub context: &'a ComparisonFeatureContext,
    pub report_id: Uuid,
    pub observation: &'a EpisodeObservation,
    pub window: Option<&'a ComparisonLinkWindow>,
}
impl<'a> From<&'a ComparisonLinkInput> for LinkInputView<'a> {
    fn from(input: &'a ComparisonLinkInput) -> Self {
        Self {
            context: &input.context,
            report_id: input.report_id,
            observation: &input.observation,
            window: input.window.as_ref(),
        }
    }
}
impl LinkInputView<'_> {
    pub(super) fn validate_context(&self, rules: &ComparisonRules) -> Result<()> {
        rules.validate()?;
        self.context.validate()?;
        self.observation.validate(&EpisodeRules::baseline())?;
        bounded_encoding(self, rules.maximum_batch_bytes)?;
        if self.report_id.is_nil() || self.observation.provenance != self.context.provenance {
            return Err(feature_conflict("comparison_link_context"));
        }
        Ok(())
    }
}
pub(super) fn kind_index(kind: LinkKind) -> usize {
    match kind {
        LinkKind::NewsLink => 0,
        LinkKind::TradingLink => 1,
        LinkKind::FundamentalLink => 2,
    }
}
pub(super) struct ValidatedLinks {
    pub missing: [Option<&'static str>; 3],
    pub counts: [usize; 3],
    pub complete: [bool; 3],
}

#[derive(Serialize)]
pub(super) struct ValidatedLinkWindow {
    global_missing: Option<&'static str>,
    type_missing: [Option<&'static str>; 3],
    counts: [usize; 3],
    complete: [bool; 3],
}
impl ValidatedLinkWindow {
    pub(super) fn for_observation(&self, observation: &EpisodeObservation) -> ValidatedLinks {
        let global = self.global_missing.or(observation
            .members
            .is_empty()
            .then_some("link_target_members_missing"));
        ValidatedLinks {
            missing: self.type_missing.map(|reason| global.or(reason)),
            counts: self.counts,
            complete: self.complete,
        }
    }
}

pub(super) fn validate_window(
    input: &LinkInputView<'_>,
    w: &ComparisonLinkWindow,
    inventory: &BTreeMap<String, ComparisonSourceReference>,
    rules: &ComparisonRules,
) -> Result<ValidatedLinks> {
    // The original single-candidate path retains its binding/error order.
    Ok(validate_window_body(
        input.context,
        input.report_id,
        Some(input.observation),
        w,
        inventory,
        rules,
    )?
    .for_observation(input.observation))
}

pub(super) fn validate_window_body(
    feature_context: &ComparisonFeatureContext,
    report_id: Uuid,
    original: Option<&EpisodeObservation>,
    w: &ComparisonLinkWindow,
    inventory: &BTreeMap<String, ComparisonSourceReference>,
    rules: &ComparisonRules,
) -> Result<ValidatedLinkWindow> {
    bounded_encoding(&inventory, rules.maximum_frozen_bytes)?;
    if w.observations.len() > MAX_THEME_OBSERVATIONS
        || w.links.len() > MAX_THEME_LINKS
        || w.run.expected_observations > MAX_THEME_OBSERVATIONS
        || w.run.expected_links > MAX_THEME_LINKS
    {
        return Err(capacity("comparison_link_inventory"));
    }
    let context = super::daily_report::ReportReadContext {
        as_of: feature_context.trigger_at,
        mode: feature_context.mode,
        input_manifest_id: w.run.context.input_manifest_id,
    };
    w.run.validate_read(&context)?;
    if w.run.id.is_nil()
        || w.run.context.input_manifest_id.is_nil()
        || w.run.report_id != report_id
        || w.news_run_id.is_nil()
        || w.market_run_id.is_nil()
        || !digest(&w.business_hash)
        || w.run.dataset_id.is_some_and(|id| id.is_nil())
        || w.run.rule_version != THEME_RULE_VERSION
        || w.run.rule_hash != theme_rule_hash()?
        || w.run
            .content_hash
            .as_deref()
            .is_none_or(|h| !digest(h) || h != w.run.prepared_hash.as_str())
        || w.run.expected_observations != w.observations.len()
        || w.run.expected_links != w.links.len()
        || w.observations.windows(2).any(|p| p[0].id >= p[1].id)
        || w.links.windows(2).any(|p| p[0].id >= p[1].id)
    {
        return Err(feature_conflict("comparison_link_window_context"));
    }
    let source = inventory
        .get(&w.source)
        .ok_or_else(|| feature_conflict("comparison_link_reference"))?;
    source.validate_for(feature_context)?;
    if source.fingerprint()? != w.source
        || source.family != ResearchFeatureFamily::DynamicLinks
        || source.source_as_of != context.as_of
        || source.known_at.at().is_some_and(|at| at < context.as_of)
        || Some(source.root_hash.as_str()) != w.run.content_hash.as_deref()
        || source.content_hash != w.material_hash()?
    {
        return Err(feature_conflict("comparison_link_reference"));
    }
    let summary = w
        .run
        .summary
        .as_ref()
        .ok_or_else(|| feature_conflict("comparison_link_summary"))?;
    let business = &summary.business;
    let trading_available = summary.market.status != MarketProjectionStatus::Unavailable;
    let business_available = business.status != BusinessProjectionStatus::Unavailable;
    let market_shape = match summary.market.status {
        MarketProjectionStatus::Complete => {
            summary.market.graph_status == "complete" && summary.market.null_status == "complete"
        }
        MarketProjectionStatus::Partial => {
            summary.market.graph_status == "complete"
                && ["null_unavailable", "not_evaluated"]
                    .contains(&summary.market.null_status.as_str())
        }
        MarketProjectionStatus::Unavailable => {
            [
                "graph_capacity_exceeded",
                "graph_time_or_cancellation_budget",
            ]
            .contains(&summary.market.graph_status.as_str())
                && summary.counts.group_observations == 0
                && summary.counts.trading_links == 0
        }
    };
    if !market_shape
        || w.observed_trading_links.is_some() != trading_available
        || w.observed_business_links.is_some() != business_available
        || if business_available {
            w.run.dataset_id.is_none()
                || business.dataset_hash.as_deref().is_none_or(|h| !digest(h))
                || business.provenance != Some(feature_context.provenance)
        } else {
            w.run.dataset_id.is_some()
                || business.dataset_hash.is_some()
                || business.provenance.is_some()
                || summary.counts.business_links != 0
        }
    {
        return Err(feature_conflict("comparison_link_source_status"));
    }
    let mut by_id = BTreeMap::new();
    let mut own_observations = Vec::new();
    let mut observation_hashes = BTreeMap::new();
    for observation in &w.observations {
        observation.validate()?;
        let (available, received) = match &observation.content {
            ThemeObservation::News {
                news_run_id,
                observation,
            } => {
                if *news_run_id != w.news_run_id || observation.ambiguous_entities >= 100000 {
                    return Err(feature_conflict("comparison_link_news_observation"));
                }
                (observation.known_at.at(), observation.observed_at)
            }
            ThemeObservation::Group {
                market_run_id,
                observation,
            } => {
                if *market_run_id != w.market_run_id
                    || observation.session_date
                        != context
                            .as_of
                            .with_timezone(&chrono_tz::Asia::Shanghai)
                            .date_naive()
                    || !["unvalidated_candidate", "passed_registered_null"]
                        .contains(&observation.statistical_status.as_str())
                    || (observation.statistical_status == "passed_registered_null"
                        && summary.market.status != MarketProjectionStatus::Complete)
                {
                    return Err(feature_conflict("comparison_link_group_observation"));
                }
                (observation.known_at.at(), observation.observed_at)
            }
            ThemeObservation::Business { link } => {
                link.validate_context(w.run.report_id, w.run.dataset_id)?;
                (link.available_at(context.mode)?, link.observed_at)
            }
        };
        if available.is_none_or(|at| at > context.as_of) || received > source.received_at {
            return Err(feature_conflict("comparison_link_observation_time"));
        }
        if original.is_some_and(|o| observation.content.origin() == &o.origin) {
            own_observations.push(observation.id.clone());
        }
        observation_hashes.insert(observation.id.clone(), content_hash(&observation.content)?);
        by_id.insert(observation.id.as_str(), observation);
    }
    let mut own_members = BTreeSet::new();
    let mut own_hints = 0usize;
    let mut link_hashes = BTreeMap::new();
    let mut linked = BTreeMap::<&str, usize>::new();
    for row in &w.links {
        let observation = by_id
            .get(row.observation_id.as_str())
            .ok_or_else(|| feature_conflict("comparison_link_observation"))?;
        row.validate_observation(observation)?;
        let link = &row.evidence;
        link.validate_context(w.run.report_id, w.run.dataset_id)?;
        if link.provenance != feature_context.provenance
            || link.observed_at > source.received_at
            || !link.visible_at(context.as_of, context.mode)?
        {
            return Err(feature_conflict("comparison_link_visibility"));
        }
        match &observation.content {
            ThemeObservation::News { observation, .. } => {
                if link.known_at != observation.known_at
                    || link.observed_at != observation.observed_at
                    || (matches!(
                        link.evidence,
                        ThemeEvidenceRef::News {
                            fact_index: None,
                            ..
                        }
                    ) && link.support != EvidenceSupport::Uncertain)
                    || (observation.event_kind.is_none()
                        && matches!(
                            link.evidence,
                            ThemeEvidenceRef::News {
                                fact_index: Some(_),
                                ..
                            }
                        ))
                {
                    return Err(feature_conflict("comparison_link_news_binding"));
                }
            }
            ThemeObservation::Group { observation, .. } => {
                let quality = if observation.statistical_status == "passed_registered_null" {
                    EvidenceQuality::PassedRegisteredNull
                } else {
                    EvidenceQuality::UnvalidatedGroup
                };
                if link.quality != quality
                    || link.support != EvidenceSupport::Uncertain
                    || link.known_at != observation.known_at
                    || link.observed_at != observation.observed_at
                {
                    return Err(feature_conflict("comparison_link_group_binding"));
                }
            }
            ThemeObservation::Business { link: original } => {
                if original != link {
                    return Err(feature_conflict("comparison_link_business_binding"));
                }
            }
        }
        *linked.entry(&row.observation_id).or_default() += 1;
        if original.is_some_and(|o| link.origin == o.origin) {
            if link.quality == EvidenceQuality::CurrentNameHint {
                own_hints += 1;
            } else {
                own_members.insert(link.security_id.clone());
            }
        }
        link_hashes.insert(row.id.clone(), content_hash(link)?);
    }
    for o in &w.observations {
        if matches!(o.content, ThemeObservation::Business { .. })
            && linked.get(o.id.as_str()) != Some(&1)
        {
            return Err(feature_conflict("comparison_link_business_inventory"));
        }
    }
    if let Some(observation) = original
        && (own_observations != observation.source_observation_ids
            || own_members.iter().ne(observation.members.iter())
            || own_hints != observation.omitted_name_hints)
    {
        return Err(feature_conflict("comparison_link_original_observation"));
    }
    let counts = ThemeCounts::from_rows(&w.observations, &w.links);
    if summary.counts != counts {
        return Err(feature_conflict("comparison_link_counts"));
    }
    ThemeOutputManifest {
        business_hash: w.business_hash.clone(),
        observation_hashes,
        link_hashes,
        summary: summary.clone(),
        content_hash: w.run.prepared_hash.clone(),
    }
    .validate()?;
    let counts = [
        counts.news_links,
        counts.trading_links,
        counts.business_links,
    ];
    if w.observed_counts()
        .iter()
        .zip(counts)
        .any(|(expected, actual)| expected.is_some_and(|n| n != actual))
    {
        return Err(feature_conflict("comparison_link_source_counts"));
    }
    let global = if !w.complete_inventory {
        Some("original_link_inventory_incomplete")
    } else if source.known_at.at().is_none() {
        Some("link_source_time_unknown")
    } else {
        None
    };
    let missing = [
        w.observed_news_links
            .is_none()
            .then_some("original_news_links_unavailable"),
        (!trading_available).then_some("original_trading_links_unavailable"),
        if !business_available {
            Some("original_business_links_unavailable")
        } else if business.status != BusinessProjectionStatus::Complete
            || business.source_selection_conflicts > 0
            || business.unavailable_evidence_relations > 0
        {
            Some("original_business_links_incomplete")
        } else {
            None
        },
    ];
    let complete = [
        w.complete_inventory && w.observed_news_links.is_some(),
        w.complete_inventory && trading_available,
        w.complete_inventory
            && business.status == BusinessProjectionStatus::Complete
            && business.source_selection_conflicts == 0
            && business.unavailable_evidence_relations == 0,
    ];
    Ok(ValidatedLinkWindow {
        global_missing: global,
        type_missing: missing,
        counts,
        complete,
    })
}
