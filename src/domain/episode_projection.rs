//! Complete frozen M2 output to discovery observations, without future member validation.
use super::{
    daily_report::{CandidateReport, ReportReadContext},
    episode_contract::{
        EpisodeContext, EpisodeObservation, EpisodeRules, capacity, conflict, digest,
    },
    error::{DomainError, Result},
    policy::content_hash,
    record::Provenance,
    theme_evidence::{EvidenceQuality, MAX_THEME_LINKS, ThemeOrigin},
    theme_result::{
        THEME_RULE_VERSION, ThemeCounts, ThemeLinkRow, ThemeObservation, ThemeObservationRow,
        ThemeOutputManifest, ThemeRun, theme_rule_hash,
    },
};
use serde::Serialize;
use std::collections::{BTreeMap, BTreeSet};

/// The repository supplies all rows and the original intent's frozen business hash.
/// Recomputing that hash with the current build would reject valid older sealed runs.
pub struct EpisodeSource<'a> {
    pub run: &'a ThemeRun,
    pub report: &'a CandidateReport,
    pub business_hash: &'a str,
    pub observations: &'a [ThemeObservationRow],
    pub links: &'a [ThemeLinkRow],
    pub provenance: Provenance,
}

struct Discovery {
    origin: ThemeOrigin,
    references: Vec<String>,
    members: BTreeSet<String>,
    omitted_name_hints: usize,
}

fn consume_bytes<T: Serialize>(bytes: &mut usize, value: &T, maximum: usize) -> Result<()> {
    let size = serde_json::to_vec(value)
        .map_err(|_| DomainError::invalid("episode_source", "cannot encode frozen source"))?
        .len();
    *bytes = bytes
        .checked_add(size)
        .ok_or_else(|| capacity("episode_source_bytes"))?;
    if *bytes > maximum {
        return Err(capacity("episode_source_bytes"));
    }
    Ok(())
}

pub fn project_episode_source(
    context: &EpisodeContext,
    source: EpisodeSource<'_>,
) -> Result<Vec<EpisodeObservation>> {
    context.validate()?;
    let rules = EpisodeRules::baseline();
    if source.observations.len() > rules.max_observations || source.links.len() > MAX_THEME_LINKS {
        return Err(capacity("episode_source_rows"));
    }
    let read = ReportReadContext {
        as_of: context.as_of,
        mode: context.mode,
        input_manifest_id: context.input_manifest_id,
    };
    let run = source.run;
    run.validate_read(&read)?;
    read.validate_report(source.report)?;
    if run.id != context.source_run_id
        || run.report_id != source.report.id
        || source.report.id.is_nil()
        || source.report.session_date != context.session_date
        || run.rule_version != THEME_RULE_VERSION
        || run.rule_hash != theme_rule_hash()?
        || run.content_hash.as_deref() != Some(context.source_hash.as_str())
        || run.prepared_hash != context.source_hash
        || run.expected_observations != source.observations.len()
        || run.expected_links != source.links.len()
        || !digest(source.business_hash)
    {
        return Err(conflict("episode_source"));
    }
    let summary = run
        .summary
        .as_ref()
        .ok_or_else(|| conflict("episode_source_summary"))?;
    if summary.counts != ThemeCounts::from_rows(source.observations, source.links)
        || summary.counts.news_observations != source.report.summary.counts.news_candidates
        || summary.counts.group_observations != source.report.summary.counts.groups
        || summary
            .business
            .provenance
            .is_some_and(|p| p != source.provenance)
    {
        return Err(conflict("episode_source_counts"));
    }
    let mut bytes = 0;
    consume_bytes(&mut bytes, run, rules.max_input_bytes)?;
    consume_bytes(&mut bytes, source.report, rules.max_input_bytes)?;
    let mut by_id = BTreeMap::new();
    let mut observation_hashes = BTreeMap::new();
    let mut discoveries = BTreeMap::<String, Discovery>::new();
    for observation in source.observations {
        consume_bytes(&mut bytes, observation, rules.max_input_bytes)?;
        observation.validate()?;
        match &observation.content {
            ThemeObservation::News {
                news_run_id,
                observation,
            } => {
                if *news_run_id != source.report.news_run_id
                    || observation
                        .known_at
                        .at()
                        .is_none_or(|at| at > context.as_of)
                {
                    return Err(conflict("episode_news_source"));
                }
            }
            ThemeObservation::Group {
                market_run_id,
                observation,
            } => {
                if *market_run_id != source.report.market_run_id
                    || observation.session_date != context.session_date
                    || observation
                        .known_at
                        .at()
                        .is_none_or(|at| at > context.as_of)
                {
                    return Err(conflict("episode_market_source"));
                }
            }
            ThemeObservation::Business { link } => {
                link.validate_context(run.report_id, run.dataset_id)?;
                if link.provenance != source.provenance
                    || !link.visible_at(context.as_of, context.mode)?
                {
                    return Err(conflict("episode_business_source"));
                }
            }
        }
        if by_id.insert(&observation.id, observation).is_some() {
            return Err(conflict("episode_source_observation"));
        }
        observation_hashes.insert(observation.id.clone(), content_hash(&observation.content)?);
        discoveries
            .entry(observation.theme_id.clone())
            .or_insert_with(|| Discovery {
                origin: observation.content.origin().clone(),
                references: Vec::new(),
                members: BTreeSet::new(),
                omitted_name_hints: 0,
            })
            .references
            .push(observation.id.clone());
    }
    let mut link_hashes = BTreeMap::new();
    for link in source.links {
        consume_bytes(&mut bytes, link, rules.max_input_bytes)?;
        let observation = by_id
            .get(&link.observation_id)
            .ok_or_else(|| conflict("episode_link_observation"))?;
        link.validate_observation(observation)?;
        link.evidence
            .validate_context(run.report_id, run.dataset_id)?;
        if link.evidence.provenance != source.provenance
            || !link.evidence.visible_at(context.as_of, context.mode)?
            || link_hashes
                .insert(link.id.clone(), content_hash(&link.evidence)?)
                .is_some()
        {
            return Err(conflict("episode_source_link"));
        }
        let discovery = discoveries
            .get_mut(&link.theme_id)
            .ok_or_else(|| conflict("episode_link_origin"))?;
        if link.evidence.quality == EvidenceQuality::CurrentNameHint {
            discovery.omitted_name_hints += 1;
        } else {
            // A mention (including negative or uncertain evidence) is discovery membership,
            // not proof that the security supports the theme or belongs to the core pool.
            discovery.members.insert(link.evidence.security_id.clone());
        }
    }
    ThemeOutputManifest {
        business_hash: source.business_hash.to_string(),
        observation_hashes,
        link_hashes,
        summary: summary.clone(),
        content_hash: context.source_hash.clone(),
    }
    .validate()?;
    discoveries
        .into_values()
        .map(|d| {
            EpisodeObservation::new(
                d.origin,
                d.references,
                d.members.into_iter().collect(),
                d.omitted_name_hints,
                source.provenance,
            )
        })
        .collect()
}

#[cfg(test)]
mod tests;
