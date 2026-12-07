//! Freeze discovery independently of prior confirmations. No current promotion enters the baseline.
use super::{
    daily_report::CandidateReport,
    error::{DomainError, Result},
    market_rules::CalendarSnapshot,
    member_request::MemberRunRequest,
    policy::content_hash,
    record::Validity,
    theme_evidence::{MAX_THEME_LINKS, ThemeOrigin},
    theme_result::{ThemeLinkRow, ThemeObservation, ThemeObservationRow, ThemeRun},
    time::{Mode, validate_timestamp},
};
use chrono::{DateTime, NaiveDate, Utc};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};
use uuid::Uuid;

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub enum ConfirmationBasis {
    CoreBusiness {
        link_id: String,
        validity: Validity,
    },
    CoreNews {
        link_id: String,
        published_at: DateTime<Utc>,
    },
    Responsive {
        validation_hash: String,
        session_date: NaiveDate,
    },
}
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Confirmation {
    pub confirmed_at: DateTime<Utc>,
    pub basis: ConfirmationBasis,
}
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct PriorMember {
    pub security_id: String,
    pub confirmations: Vec<Confirmation>,
}
/// Loaded exclusively from a sealed member run, not accepted as a client supplied pool.
#[derive(Clone, Debug)]
pub struct PreviousMembership {
    pub id: Uuid,
    pub origin: ThemeOrigin,
    pub as_of: DateTime<Utc>,
    pub mode: Mode,
    pub sealed: bool,
    pub content_hash: Option<String>,
    pub members: Vec<PriorMember>,
}
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct DiscoveryMember {
    pub security_id: String,
    pub link_ids: Vec<String>,
}
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct PriorMemberAssessment {
    pub security_id: String,
    pub active: Vec<Confirmation>,
    pub excluded_reasons: Vec<String>,
}
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct FrozenPools {
    pub origin: ThemeOrigin,
    pub evidence_content_hash: String,
    pub freeze_report_hash: String,
    pub evaluation_report_hash: String,
    pub previous_content_hash: Option<String>,
    pub observation_ids: Vec<String>,
    pub discovery: Vec<DiscoveryMember>,
    pub prior_assessments: Vec<PriorMemberAssessment>,
    pub validation: Vec<String>,
}
pub struct PoolInputs<'a> {
    pub evidence_run: &'a ThemeRun,
    pub evidence_report: &'a CandidateReport,
    pub observations: &'a [ThemeObservationRow],
    pub links: &'a [ThemeLinkRow],
    pub freeze_report: &'a CandidateReport,
    pub evaluation_report: &'a CandidateReport,
    pub freeze_calendar: &'a CalendarSnapshot,
    pub previous: Option<&'a PreviousMembership>,
}
fn conflict(field: &str) -> DomainError {
    DomainError::new(
        "context_conflict",
        field,
        "frozen membership source differs",
    )
}
pub(super) fn valid_digest(s: &str) -> bool {
    s.len() == 64
        && s.bytes()
            .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
}
/// Missing natural-date coverage is unknown, not zero sessions of age.
pub fn session_age(calendar: &CalendarSnapshot, start: NaiveDate, end: NaiveDate) -> Option<usize> {
    if start > end || start < calendar.from || end >= calendar.to {
        return None;
    }
    Some(
        calendar
            .days
            .range((
                std::ops::Bound::Excluded(start),
                std::ops::Bound::Included(end),
            ))
            .filter(|(_, open)| **open)
            .count(),
    )
}
pub fn confirmation_active(
    c: &Confirmation,
    as_of: DateTime<Utc>,
    date: NaiveDate,
    calendar: &CalendarSnapshot,
    max_age: u16,
) -> Result<std::result::Result<(), String>> {
    validate_timestamp(c.confirmed_at, "confirmed_at")?;
    if c.confirmed_at > as_of {
        return Ok(Err("confirmation_not_yet_known".into()));
    }
    let start = match &c.basis {
        ConfirmationBasis::CoreBusiness { link_id, validity } => {
            if !valid_digest(link_id) {
                return Err(conflict("confirmation_link"));
            }
            validity.validate()?;
            return Ok(if validity.contains(as_of) {
                Ok(())
            } else {
                Err("business_fact_expired".into())
            });
        }
        ConfirmationBasis::CoreNews {
            link_id,
            published_at,
        } => {
            validate_timestamp(*published_at, "published_at")?;
            if !valid_digest(link_id) || *published_at > c.confirmed_at {
                return Err(conflict("confirmation_news"));
            }
            published_at
                .with_timezone(&chrono_tz::Asia::Shanghai)
                .date_naive()
        }
        ConfirmationBasis::Responsive {
            validation_hash,
            session_date,
        } => {
            if !valid_digest(validation_hash)
                || *session_date
                    > c.confirmed_at
                        .with_timezone(&chrono_tz::Asia::Shanghai)
                        .date_naive()
            {
                return Err(conflict("confirmation_response"));
            }
            *session_date
        }
    };
    Ok(match session_age(calendar, start, date) {
        Some(age) if age <= usize::from(max_age) => Ok(()),
        Some(_) => Err("confirmation_expired".into()),
        None => Err("confirmation_calendar_incomplete".into()),
    })
}
pub fn freeze_pools(request: &MemberRunRequest, input: PoolInputs<'_>) -> Result<FrozenPools> {
    request.validate()?;
    freeze_pools_recorded(request, input)
}

pub(crate) fn freeze_pools_recorded(
    request: &MemberRunRequest,
    input: PoolInputs<'_>,
) -> Result<FrozenPools> {
    request.validate_recorded()?;
    let PoolInputs {
        evidence_run: source,
        evidence_report,
        observations,
        links,
        freeze_report: freeze,
        evaluation_report: evaluation,
        freeze_calendar: calendar,
        previous,
    } = input;
    source.validate_read(&source.context)?;
    source.context.validate_report(evidence_report)?;
    request.evaluation_context.validate_report(evaluation)?;
    calendar.validate()?;
    if source.id != request.evidence_run_id
        || source.report_id != evidence_report.id
        || freeze.id != request.freeze_report_id
        || evaluation.id != request.evaluation_report_id
        || source.context.as_of > freeze.as_of
        || freeze.as_of > evaluation.as_of
        || freeze.session_date > evaluation.session_date
        || [source.context.mode, freeze.mode, evaluation.mode]
            .iter()
            .any(|m| *m != Mode::Exploratory)
        || !valid_digest(&freeze.content_hash)
        || !valid_digest(&evaluation.content_hash)
        || !source.content_hash.as_deref().is_some_and(valid_digest)
        || calendar.days.get(&freeze.session_date) != Some(&true)
        || observations.is_empty()
        || observations.len() > source.expected_observations
        || links.len() > source.expected_links
        || links.len() > MAX_THEME_LINKS
    {
        return Err(conflict("member_sources"));
    }
    let mut by_id = BTreeMap::new();
    for observation in observations {
        observation.validate()?;
        let context_matches = match &observation.content {
            ThemeObservation::News { news_run_id, .. } => {
                *news_run_id == evidence_report.news_run_id
            }
            ThemeObservation::Group { market_run_id, .. } => {
                *market_run_id == evidence_report.market_run_id
            }
            ThemeObservation::Business { link } => {
                link.validate_context(source.report_id, source.dataset_id)?;
                true
            }
        };
        if !context_matches
            || observation.theme_id != request.theme_id
            || by_id.insert(observation.id.clone(), observation).is_some()
        {
            return Err(conflict("member_observations"));
        }
    }
    let origin = observations[0].content.origin().clone();
    let mut discovery: BTreeMap<String, BTreeSet<String>> = BTreeMap::new();
    for link in links {
        let observation = by_id
            .get(&link.observation_id)
            .ok_or_else(|| conflict("member_link"))?;
        link.validate_observation(observation)?;
        link.evidence
            .validate_context(source.report_id, source.dataset_id)?;
        if link.theme_id != request.theme_id
            || !link
                .evidence
                .visible_at(source.context.as_of, source.context.mode)?
            || !discovery
                .entry(link.evidence.security_id.clone())
                .or_default()
                .insert(link.id.clone())
        {
            return Err(conflict("member_link"));
        }
    }
    if discovery.len() > request.rules.max_candidates {
        return Err(DomainError::new(
            "capacity_exceeded",
            "members",
            "discovery pool exceeds registered limit",
        ));
    }
    let mut prior_assessments = Vec::new();
    let mut validation = Vec::new();
    let previous_content_hash = match (request.previous_member_run_id, previous) {
        (None, None) => None,
        (Some(id), Some(prior))
            if prior.id == id
                && prior.sealed
                && prior.origin == origin
                && prior.mode == freeze.mode
                && prior.as_of < freeze.as_of
                && prior.content_hash.as_deref().is_some_and(valid_digest)
                && prior.members.len() <= request.rules.max_candidates =>
        {
            validate_timestamp(prior.as_of, "previous.as_of")?;
            let mut seen = BTreeSet::new();
            for member in &prior.members {
                super::source_read::exchange_for_code(
                    member
                        .security_id
                        .strip_prefix("TEST.")
                        .unwrap_or(&member.security_id),
                )?;
                if !seen.insert(&member.security_id) || member.confirmations.len() > MAX_THEME_LINKS
                {
                    return Err(conflict("prior_members"));
                }
                let mut assessment = PriorMemberAssessment {
                    security_id: member.security_id.clone(),
                    active: vec![],
                    excluded_reasons: vec![],
                };
                for c in &member.confirmations {
                    if c.confirmed_at > prior.as_of {
                        return Err(conflict("prior_confirmation"));
                    }
                    match confirmation_active(
                        c,
                        freeze.as_of,
                        freeze.session_date,
                        calendar,
                        request.rules.member_max_age_sessions,
                    )? {
                        Ok(()) => assessment.active.push(c.clone()),
                        Err(reason) => assessment.excluded_reasons.push(reason),
                    }
                }
                let ordered = assessment
                    .active
                    .into_iter()
                    .map(|c| Ok((content_hash(&c)?, c)))
                    .collect::<Result<BTreeMap<_, _>>>()?;
                assessment.active = ordered.into_values().collect();
                assessment.excluded_reasons.sort();
                assessment.excluded_reasons.dedup();
                if !assessment.active.is_empty() {
                    validation.push(member.security_id.clone());
                }
                prior_assessments.push(assessment);
            }
            prior.content_hash.clone()
        }
        _ => return Err(conflict("previous_member_run")),
    };
    validation.sort();
    prior_assessments.sort_by(|a, b| a.security_id.cmp(&b.security_id));
    Ok(FrozenPools {
        origin,
        evidence_content_hash: source.content_hash.clone().expect("validated sealed hash"),
        freeze_report_hash: freeze.content_hash.clone(),
        evaluation_report_hash: evaluation.content_hash.clone(),
        previous_content_hash,
        observation_ids: by_id.into_keys().collect(),
        discovery: discovery
            .into_iter()
            .map(|(security_id, link_ids)| DiscoveryMember {
                security_id,
                link_ids: link_ids.into_iter().collect(),
            })
            .collect(),
        prior_assessments,
        validation,
    })
}

#[cfg(test)]
#[path = "member_pool_tests.rs"]
pub(crate) mod tests;
