//! B4 aggregation over one complete original report window and its frozen duplicate groups.
pub use super::comparison_news_window::{
    ComparisonNewsInput, ComparisonNewsScan, ComparisonNewsWindow, ComparisonNewsWindowCandidate,
};
use super::{
    comparison_features::{
        ComparisonFeatureCell, ComparisonFeatureCoverage, ComparisonFeatureDefinition,
        ComparisonFeatureUnit, ComparisonFeatureValue, ComparisonSourceReference, feature_conflict,
    },
    comparison_news_direction::combine,
    comparison_news_facts::{
        ComparisonNewsDirection as Direction, ComparisonNewsFactInput, interpret_news_facts,
    },
    comparison_news_window::{NewsInputView, validate_window},
    comparison_rules::ComparisonRules,
    error::Result,
    policy::content_hash,
    record::Provenance,
    research_capabilities::ResearchFeatureFamily,
    state_inputs::bounded_encoding,
    state_numeric as n,
    theme_evidence::{EvidenceQuality, MAX_THEME_LINKS, ThemeOrigin},
    theme_result::{ThemeObservation, ThemeObservationRow},
};
use chrono::{DateTime, Utc};
use rust_decimal::Decimal;
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};
use uuid::Uuid;

#[path = "comparison_news_prepared.rs"]
mod prepared;
pub use prepared::PreparedNewsWindow;

pub fn news_feature_definitions() -> Vec<ComparisonFeatureDefinition> {
    [
        (
            "news_event_count",
            ComparisonFeatureUnit::Count,
            "original_related_event_count_v1",
            true,
        ),
        (
            "news_article_group_count",
            ComparisonFeatureUnit::Count,
            "original_related_article_group_count_v1",
            true,
        ),
        (
            "news_concrete_fact_fraction",
            ComparisonFeatureUnit::Fraction,
            "original_concrete_event_fraction_v1",
            false,
        ),
        (
            "news_positive_fraction",
            ComparisonFeatureUnit::Fraction,
            "original_positive_event_fraction_v1",
            false,
        ),
        (
            "news_negative_fraction",
            ComparisonFeatureUnit::Fraction,
            "original_negative_event_fraction_v1",
            false,
        ),
        (
            "news_mixed_fraction",
            ComparisonFeatureUnit::Fraction,
            "original_mixed_event_fraction_v1",
            false,
        ),
        (
            "news_unknown_direction_fraction",
            ComparisonFeatureUnit::Fraction,
            "original_unknown_direction_event_fraction_v1",
            false,
        ),
        (
            "news_has_event",
            ComparisonFeatureUnit::Flag,
            "original_related_event_presence_v1",
            true,
        ),
        (
            "news_latest_event_age_seconds",
            ComparisonFeatureUnit::Seconds,
            "latest_original_event_first_publication_age_v1",
            false,
        ),
    ]
    .into_iter()
    .map(|(key, unit, formula, count)| ComparisonFeatureDefinition {
        key: key.into(),
        family: ResearchFeatureFamily::News,
        unit,
        formula: formula.into(),
        known_absence_encoding: count.then(|| "0".into()),
        not_applicable_encoding: (!count).then(|| "0".into()),
    })
    .collect()
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ComparisonNewsEventAudit {
    pub event_id: String,
    pub candidate_ordinals: Vec<usize>,
    pub interpretation_hashes: Vec<String>,
    pub article_groups: Vec<String>,
    pub original_articles: usize,
    pub articles_hash: String,
    pub matched_securities: Vec<String>,
    pub origin_match: bool,
    pub first_publication_in_window: DateTime<Utc>,
    pub concrete_reported_fact: bool,
    pub direction: Direction,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ComparisonNewsCounts {
    pub related_candidates: usize,
    pub related_events: usize,
    pub related_article_groups: usize,
    pub related_source_articles: usize,
    pub concrete_events: usize,
    pub positive_events: usize,
    pub negative_events: usize,
    pub mixed_events: usize,
    pub unknown_events: usize,
    pub unclassified_candidates: usize,
    pub unmapped_candidates: usize,
    pub hint_or_ambiguous_candidates: usize,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ComparisonNewsWindowAudit {
    pub report_id: Uuid,
    pub news_run_id: Uuid,
    pub from: DateTime<Utc>,
    pub to: DateTime<Utc>,
    pub window_hash: String,
    pub scanned_articles: usize,
    pub accepted_articles: usize,
    pub rejected_articles: usize,
    pub original_candidates: usize,
    pub similarity_status: String,
    pub missing_reason: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ComparisonNewsFeatures {
    pub observation_hash: String,
    pub window: Option<ComparisonNewsWindowAudit>,
    pub counts: ComparisonNewsCounts,
    pub events: Vec<ComparisonNewsEventAudit>,
    pub cells: Vec<ComparisonFeatureCell>,
    pub limitations: Vec<String>,
    pub content_hash: String,
}

struct Event {
    ordinals: Vec<usize>,
    interpretations: Vec<String>,
    groups: BTreeSet<String>,
    articles: BTreeSet<Uuid>,
    securities: BTreeSet<String>,
    origin: bool,
    first: DateTime<Utc>,
    concrete: bool,
    directions: Vec<Direction>,
}

/// Missing data and an observed empty related set stay distinct even when their encoded counts differ.
pub fn news_features(
    input: &ComparisonNewsInput,
    inventory: &BTreeMap<String, ComparisonSourceReference>,
    rules: &ComparisonRules,
) -> Result<ComparisonNewsFeatures> {
    input.validate_context(rules)?;
    features_from_view(NewsInputView::from(input), inventory, rules, None)
}

fn features_from_view(
    input: NewsInputView<'_>,
    inventory: &BTreeMap<String, ComparisonSourceReference>,
    rules: &ComparisonRules,
    prepared: Option<&PreparedNewsWindow<'_>>,
) -> Result<ComparisonNewsFeatures> {
    let mut coverage = ComparisonFeatureCoverage {
        covered: 0,
        expected: None,
    };
    let mut references = Vec::new();
    let mut missing = Some("original_news_window_unavailable");
    let mut window_audit = None;
    let mut counts = ComparisonNewsCounts::default();
    let mut events = Vec::new();
    if let Some(window) = input.window {
        let local;
        let validated = if let Some(p) = prepared {
            &p.memo.validated
        } else {
            local = validate_window(input.context, input.report_id, window, inventory, rules)?;
            &local
        };
        coverage = validated.coverage.clone();
        references.push(window.source.clone());
        missing = validated.missing;
        let news_origin = match &input.observation.origin {
            ThemeOrigin::NewsEvent { event_id } => Some(event_id.as_str()),
            _ => None,
        };
        if news_origin.is_none() && input.observation.members.is_empty() {
            missing.get_or_insert("news_target_members_missing");
        }
        let security_id = |code: &str| {
            if input.context.provenance == Provenance::Synthetic {
                format!("TEST.{code}")
            } else {
                code.into()
            }
        };
        let members: BTreeSet<_> = input.observation.members.iter().cloned().collect();
        let mut original_observations = BTreeSet::new();
        let mut original_members = BTreeSet::new();
        let mut original_hints = 0;
        let mut by_event = BTreeMap::<String, Event>::new();
        let mut related_groups = BTreeSet::new();
        let mut related_articles = BTreeSet::new();
        let mut event_kinds = BTreeMap::new();
        let mut links = 0;
        for (ordinal, row) in window.candidates.iter().enumerate() {
            links += row.projection.links.len();
            if links > MAX_THEME_LINKS {
                return Err(super::episode_contract::capacity("comparison_news_links"));
            }
            let computed;
            let result = if let Some(p) = prepared {
                &p.memo.interpretations[ordinal]
            } else {
                computed = interpret_news_facts(
                    &ComparisonNewsFactInput {
                        context: input.context.clone(),
                        report_id: window.report_id,
                        report_as_of: window.as_of,
                        candidate: row.candidate.clone(),
                        projection: row.projection.clone(),
                        source: validated.source.clone(),
                    },
                    rules,
                )?;
                &computed
            };
            if event_kinds
                .insert(&row.candidate.event_id, row.candidate.content.kind)
                .is_some_and(|prior| prior != row.candidate.content.kind)
            {
                return Err(feature_conflict("comparison_news_event_kind"));
            }
            let mapped: BTreeSet<_> = row
                .projection
                .links
                .iter()
                .filter(|l| {
                    matches!(
                        l.quality,
                        EvidenceQuality::ExplicitSecurityCode
                            | EvidenceQuality::VerifiedHistoricalName
                    )
                })
                .map(|l| security_id(&l.security_id))
                .collect();
            counts.unclassified_candidates += usize::from(row.candidate.content.kind.is_none());
            counts.unmapped_candidates += usize::from(mapped.is_empty());
            counts.hint_or_ambiguous_candidates += usize::from(
                row.projection.observation.ambiguous_entities > 0
                    || row
                        .projection
                        .links
                        .iter()
                        .any(|l| l.quality == EvidenceQuality::CurrentNameHint),
            );
            let origin_match = news_origin == Some(row.candidate.event_id.as_str());
            if origin_match {
                let observation = ThemeObservationRow::new(ThemeObservation::News {
                    news_run_id: window.news_run_id,
                    observation: row.projection.observation.clone(),
                })?;
                original_observations.insert(observation.id);
                original_members.extend(mapped.iter().cloned());
                original_hints += row
                    .projection
                    .links
                    .iter()
                    .filter(|l| l.quality == EvidenceQuality::CurrentNameHint)
                    .count();
            }
            let matched: Vec<_> = mapped.intersection(&members).cloned().collect();
            if !origin_match && matched.is_empty() {
                continue;
            }
            counts.related_candidates += 1;
            let mut directions = Vec::new();
            let mut concrete = false;
            for security in &matched {
                let index = result
                    .securities
                    .binary_search_by(|r| r.security_id.cmp(security))
                    .map_err(|_| feature_conflict("comparison_news_interpreted_mapping"))?;
                let row = &result.securities[index];
                directions.push(row.direction);
                concrete |= row.concrete_reported_fact;
            }
            let event = by_event
                .entry(row.candidate.event_id.clone())
                .or_insert_with(|| Event {
                    ordinals: vec![],
                    interpretations: vec![],
                    groups: BTreeSet::new(),
                    articles: BTreeSet::new(),
                    securities: BTreeSet::new(),
                    origin: false,
                    first: validated.first_publications[ordinal],
                    concrete: false,
                    directions: vec![],
                });
            event.ordinals.push(ordinal);
            event.interpretations.push(result.content_hash.clone());
            event.groups.insert(validated.groups[ordinal].clone());
            event.articles.extend(row.article_ids.iter().copied());
            event.securities.extend(matched);
            event.origin |= origin_match;
            event.first = event.first.min(validated.first_publications[ordinal]);
            event.concrete |= concrete;
            event.directions.push(combine(directions));
            related_groups.insert(validated.groups[ordinal].clone());
            related_articles.extend(row.article_ids.iter().copied());
        }
        if news_origin.is_some()
            && (original_observations
                .iter()
                .ne(input.observation.source_observation_ids.iter())
                || original_members.iter().ne(input.observation.members.iter())
                || original_hints != input.observation.omitted_name_hints)
        {
            return Err(feature_conflict("comparison_news_original_observation"));
        }
        for (event_id, event) in by_event {
            let direction = combine(event.directions);
            counts.concrete_events += usize::from(event.concrete);
            match direction {
                Direction::Positive => counts.positive_events += 1,
                Direction::Negative => counts.negative_events += 1,
                Direction::Mixed => counts.mixed_events += 1,
                Direction::Unknown => counts.unknown_events += 1,
            }
            events.push(ComparisonNewsEventAudit {
                event_id,
                candidate_ordinals: event.ordinals,
                interpretation_hashes: event.interpretations,
                article_groups: event.groups.into_iter().collect(),
                original_articles: event.articles.len(),
                articles_hash: content_hash(&event.articles)?,
                matched_securities: event.securities.into_iter().collect(),
                origin_match: event.origin,
                first_publication_in_window: event.first,
                concrete_reported_fact: event.concrete,
                direction,
            });
        }
        counts.related_events = events.len();
        counts.related_article_groups = related_groups.len();
        counts.related_source_articles = related_articles.len();
        window_audit = Some(ComparisonNewsWindowAudit {
            report_id: window.report_id,
            news_run_id: window.news_run_id,
            from: window.from,
            to: window.to,
            window_hash: match prepared {
                Some(p) => p.memo.window_hash.clone(),
                None => content_hash(window)?,
            },
            scanned_articles: validated.scanned,
            accepted_articles: window.articles.len(),
            rejected_articles: validated.rejected,
            original_candidates: window.candidates.len(),
            similarity_status: window.similarity_status.clone(),
            missing_reason: missing.map(str::to_owned),
        });
    }
    let total = counts.related_events;
    let mut numbers = [Decimal::ZERO; 9];
    if total > 0 {
        numbers[0] = Decimal::from(total);
        numbers[1] = Decimal::from(counts.related_article_groups);
        for (i, count) in [
            counts.concrete_events,
            counts.positive_events,
            counts.negative_events,
            counts.mixed_events,
            counts.unknown_events,
        ]
        .into_iter()
        .enumerate()
        {
            numbers[i + 2] = n::divide(Decimal::from(count), Decimal::from(total))?;
        }
        numbers[7] = Decimal::ONE;
        let latest = events
            .iter()
            .map(|e| e.first_publication_in_window)
            .max()
            .ok_or_else(|| feature_conflict("comparison_news_latest"))?;
        let micros = (input.context.trigger_at - latest)
            .num_microseconds()
            .ok_or_else(n::arithmetic)?;
        numbers[8] = n::divide(Decimal::from(micros), Decimal::from(1_000_000))?;
    }
    let mut cells = Vec::new();
    for (i, definition) in news_feature_definitions().iter().enumerate() {
        let value = if let Some(reason) = missing {
            ComparisonFeatureValue::Missing {
                reason: reason.into(),
            }
        } else if total > 0 {
            ComparisonFeatureValue::Observed {
                value: n::store(numbers[i]),
            }
        } else if definition.known_absence_encoding.is_some() {
            ComparisonFeatureValue::KnownAbsence {
                reason: "no_related_event_under_original_mapping".into(),
            }
        } else {
            ComparisonFeatureValue::NotApplicable {
                reason: "no_related_event_denominator_or_publication".into(),
            }
        };
        let cell = ComparisonFeatureCell {
            key: definition.key.clone(),
            value,
            coverage: coverage.clone(),
            sources: references.clone(),
        };
        cell.validate(definition, inventory, input.context, rules)?;
        cells.push(cell);
    }
    let mut output = ComparisonNewsFeatures {
        observation_hash: content_hash(input.observation)?,
        window: window_audit,
        counts,
        events,
        cells,
        limitations: vec![
            "declared_original_window_not_all_market_news".into(),
            "original_mapping_only_unmapped_and_hints_retained".into(),
            "exact_original_article_groups_not_statistical_independence".into(),
            "window_first_publication_not_global_novelty".into(),
            "reported_statements_not_verified_business_facts_or_price_effects".into(),
        ],
        content_hash: String::new(),
    };
    bounded_encoding(&output, rules.maximum_sample_bytes)?;
    output.content_hash = content_hash(&("m4-news-window-features-v1", &output))?;
    bounded_encoding(&output, rules.maximum_sample_bytes)?;
    Ok(output)
}

#[cfg(test)]
#[path = "comparison_news_features_tests.rs"]
pub(crate) mod tests;
