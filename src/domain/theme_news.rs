//! Project frozen M1 mentions without inventing business ownership or causality.
use super::{
    error::{DomainError, Result},
    news_entities::EntityMatch,
    news_result::StoredCandidate,
    news_rules::EventKind,
    news_text::TextSpan,
    record::{Provenance, Validity},
    theme_evidence::{
        EvidenceQuality, EvidenceSupport, LinkKind, MAX_THEME_LINKS, ThemeEvidenceRef,
        ThemeLinkEvidence, ThemeOrigin,
    },
    time::{Mode, TimeEvidence, validate_timestamp},
};
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use std::collections::BTreeSet;
use uuid::Uuid;

const MAX_ENTITY_FACT_PAIRS: usize = 1_000_000;

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct NewsThemeObservation {
    pub origin: ThemeOrigin,
    pub candidate_ordinal: usize,
    pub anchor_evidence_id: Uuid,
    /// An article description, not an inferred industry/theme name.
    pub description: String,
    pub event_kind: Option<EventKind>,
    pub known_at: TimeEvidence,
    pub observed_at: DateTime<Utc>,
    pub ambiguous_entities: usize,
    pub limitations: Vec<String>,
}
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct NewsEvidenceProjection {
    pub observation: NewsThemeObservation,
    pub links: Vec<ThemeLinkEvidence>,
}

fn contains(outer: &TextSpan, inner: &TextSpan) -> bool {
    outer.field == inner.field && outer.start <= inner.start && inner.end <= outer.end
}
fn quality(entity: &EntityMatch) -> Result<Option<EvidenceQuality>> {
    if entity.span.start >= entity.span.end || entity.securities.is_empty() {
        return Err(DomainError::invalid(
            "entity",
            "nonempty mention and mapping required",
        ));
    }
    for security in &entity.securities {
        super::source_read::exchange_for_code(security)?;
    }
    if entity.status == "ambiguous" {
        return Ok(None);
    }
    if entity.securities.len() != 1 {
        return Err(DomainError::invalid(
            "entity",
            "non-ambiguous mapping must have one security",
        ));
    }
    match (entity.method.as_str(), entity.status.as_str()) {
        ("full_code", "explicit") | ("contextual_code", "verified") => {
            Ok(Some(EvidenceQuality::ExplicitSecurityCode))
        }
        ("name", "verified") => Ok(Some(EvidenceQuality::VerifiedHistoricalName)),
        ("name" | "contextual_code", "current_dictionary_hint") => {
            Ok(Some(EvidenceQuality::CurrentNameHint))
        }
        _ => Err(DomainError::invalid(
            "entity",
            "unknown entity evidence classification",
        )),
    }
}

/// The application must first load this candidate from the specified sealed report.
pub fn project_news_candidate(
    report_id: Uuid,
    as_of: DateTime<Utc>,
    mode: Mode,
    candidate: &StoredCandidate,
) -> Result<NewsEvidenceProjection> {
    validate_timestamp(as_of, "as_of")?;
    let anchor = &candidate.anchor;
    let content = &candidate.content;
    let origin = ThemeOrigin::NewsEvent {
        event_id: candidate.event_id.clone(),
    };
    origin.validate()?;
    validate_timestamp(anchor.published_at, "published_at")?;
    validate_timestamp(anchor.first_read_at, "first_read_at")?;
    if mode != Mode::Exploratory {
        return Err(DomainError::new(
            "capability_missing",
            "mode",
            "M1 report evidence is exploratory",
        ));
    }
    if report_id.is_nil()
        || anchor.id.is_nil()
        || candidate.ordinal >= 10000
        || candidate.member_count == 0
        || anchor.published_at > as_of
        || anchor.title_only != content.title_only
        || !matches!(
            (content.kind, content.status.as_str()),
            (None, "unclassified_article") | (Some(_), "candidate")
        )
    {
        return Err(DomainError::new(
            "context_conflict",
            "news_candidate",
            "invalid frozen candidate context",
        ));
    }
    if content.entities.len() >= 100000
        || content.facts.len() >= 100000
        || content.entities.len().saturating_mul(content.facts.len()) > MAX_ENTITY_FACT_PAIRS
    {
        return Err(DomainError::new(
            "capacity_exceeded",
            "news_projection",
            "entity/fact comparison budget exceeded",
        ));
    }
    if content.kind.is_none() != content.facts.is_empty() {
        return Err(DomainError::invalid(
            "facts",
            "candidate classification conflicts with facts",
        ));
    }
    let qualities = content
        .entities
        .iter()
        .map(quality)
        .collect::<Result<Vec<_>>>()?;
    for fact in &content.facts {
        if Some(fact.fact.kind) != content.kind
            || fact.fact.evidence.start >= fact.fact.evidence.end
            || fact.quote_span.start >= fact.quote_span.end
            || !contains(&fact.fact.evidence, &fact.quote_span)
            || fact.quote.len() != fact.quote_span.end - fact.quote_span.start
            || fact.quote.chars().count() > 256
            || ![
                "reported",
                "planned",
                "negated",
                "cancelled",
                "ambiguous_negation",
            ]
            .contains(&fact.fact.status.as_str())
        {
            return Err(DomainError::invalid(
                "fact_evidence",
                "invalid frozen fact excerpt or status",
            ));
        }
    }
    let fact_companies = content
        .facts
        .iter()
        .map(|fact| {
            content
                .entities
                .iter()
                .filter(|e| contains(&fact.fact.evidence, &e.span))
                .flat_map(|e| e.securities.iter())
                .collect::<BTreeSet<_>>()
        })
        .collect::<Vec<_>>();
    let known_at = TimeEvidence::Trusted {
        at: anchor.published_at,
        evidence: "stable_final_article_published_at".into(),
    };
    let mut limitations = vec!["exploratory_source".into(), "not_causal_evidence".into()];
    if content.kind.is_none() {
        limitations.push("unclassified_article".into());
    }
    if content.title_only {
        limitations.push("title_only".into());
    }
    let ambiguous_entities = qualities.iter().filter(|q| q.is_none()).count();
    if ambiguous_entities > 0 {
        limitations.push("ambiguous_entity_mapping".into());
    }
    let mut links = Vec::new();
    for (entity_index, (entity, quality)) in content.entities.iter().zip(qualities).enumerate() {
        let Some(quality) = quality else { continue };
        let facts = content
            .facts
            .iter()
            .enumerate()
            .filter(|(_, fact)| contains(&fact.fact.evidence, &entity.span))
            .map(|(index, _)| Some(index))
            .collect::<Vec<_>>();
        let facts = if facts.is_empty() { vec![None] } else { facts };
        for fact_index in facts {
            if links.len() == MAX_THEME_LINKS {
                return Err(DomainError::new(
                    "capacity_exceeded",
                    "theme_links",
                    "link budget exceeded",
                ));
            }
            let mut link_limits = limitations.clone();
            if quality == EvidenceQuality::CurrentNameHint {
                link_limits.push("current_names_are_hints".into());
            }
            let support = if let Some(index) = fact_index {
                let status = content.facts[index].fact.status.as_str();
                link_limits.push(format!("statement_{status}"));
                link_limits.push("reported_statement_not_verified_business_fact".into());
                if fact_companies[index].len() != 1 {
                    link_limits.push("multiple_companies_in_fact".into());
                    EvidenceSupport::Uncertain
                } else {
                    match status {
                        "reported" => EvidenceSupport::Supports,
                        "negated" | "cancelled" => EvidenceSupport::Refutes,
                        _ => EvidenceSupport::Uncertain,
                    }
                }
            } else {
                link_limits.push("article_mention_only".into());
                EvidenceSupport::Uncertain
            };
            let link = ThemeLinkEvidence {
                origin: origin.clone(),
                security_id: entity.securities[0].clone(),
                provenance: Provenance::Source,
                link_kind: LinkKind::NewsLink,
                evidence: ThemeEvidenceRef::News {
                    report_id,
                    candidate_ordinal: candidate.ordinal,
                    anchor_evidence_id: anchor.id,
                    entity_index,
                    fact_index,
                },
                support,
                quality,
                validity: Validity {
                    valid_from: anchor.published_at,
                    valid_to: None,
                },
                known_at: known_at.clone(),
                observed_at: anchor.first_read_at,
                source_delay_seconds: 0,
                limitations: link_limits,
            };
            link.validate_context(report_id, None)?;
            links.push(link);
        }
    }
    if links.is_empty() {
        limitations.push("no_unambiguous_security_mapping".into());
    }
    Ok(NewsEvidenceProjection {
        observation: NewsThemeObservation {
            origin,
            candidate_ordinal: candidate.ordinal,
            anchor_evidence_id: anchor.id,
            description: anchor.title_excerpt.clone(),
            event_kind: content.kind,
            known_at,
            observed_at: anchor.first_read_at,
            ambiguous_entities,
            limitations,
        },
        links,
    })
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use crate::domain::{
        news_entities::{EntityDictionary, EntityName},
        news_events::discover,
        news_input::{Article, NewsReference},
        news_result::{ArticleEvidence, CandidateContent},
        news_rules::NewsRules,
        news_similarity::map_candidates,
        news_text::ArticleObservation,
        policy::content_hash,
    };

    pub(crate) fn fixture(body: Option<&str>, title: &str) -> StoredCandidate {
        let at = "2026-11-17T06:00:00Z".parse::<DateTime<Utc>>().unwrap();
        let observed = at + chrono::Duration::days(1);
        let article = Article {
            public_id: "synthetic-1".into(),
            source: "synthetic".into(),
            source_item_id: "synthetic-1".into(),
            published_at: at,
            title: Some(title.into()),
            content: body.map(str::to_owned),
            source_url: None,
        };
        let dictionary = EntityDictionary {
            version: "synthetic-current".into(),
            observed_at: observed,
            entries: ["000001.SZ", "000002.SZ"]
                .into_iter()
                .map(|security| EntityName {
                    security_id: security.into(),
                    names: vec!["合成公司".into()],
                    known_at: observed,
                    valid_from: None,
                    valid_to: None,
                    historical_verified: false,
                    evidence: "synthetic".into(),
                })
                .collect(),
        };
        let input = vec![ArticleObservation {
            input_unit_id: Uuid::from_u128(1),
            member_ordinal: 0,
            first_read_at: observed,
            eligible_at: at,
            reference: NewsReference {
                key: article.key(),
                source_content_hash: article.fingerprint().unwrap(),
            },
            article: article.clone(),
        }];
        let mapped = map_candidates(
            &input,
            discover(&input, &NewsRules::baseline()).unwrap(),
            &dictionary,
            Mode::Exploratory,
            at,
        )
        .unwrap();
        let m = &mapped[0];
        StoredCandidate {
            ordinal: 0,
            event_id: m.candidate.proposed_event_id.clone(),
            member_count: 1,
            content: CandidateContent::from_candidate(m, &input).unwrap(),
            anchor: ArticleEvidence {
                id: Uuid::from_u128(2),
                input_unit_id: input[0].input_unit_id,
                member_ordinal: 0,
                source: article.source.clone(),
                public_id: article.public_id.clone(),
                source_content_hash: article.fingerprint().unwrap(),
                published_at: at,
                first_read_at: observed,
                title_only: article.title_only(),
                title_excerpt: title.into(),
                source_url: None,
            },
        }
    }
    fn project(c: &StoredCandidate) -> NewsEvidenceProjection {
        project_news_candidate(
            Uuid::from_u128(3),
            c.anchor.published_at,
            Mode::Exploratory,
            c,
        )
        .unwrap()
    }

    #[test]
    fn binds_direction_to_each_company_clause_and_preserves_real_observation() {
        let c = fixture(Some("000001.SZ签订订单；000002.SZ否认签订订单。"), "公告");
        let out = project(&c);
        assert_eq!(out.links.len(), 2);
        assert_eq!(out.links[0].security_id, "000001.SZ");
        assert_eq!(out.links[0].support, EvidenceSupport::Supports);
        assert_eq!(out.links[1].security_id, "000002.SZ");
        assert_eq!(out.links[1].support, EvidenceSupport::Refutes);
        for link in &out.links {
            assert_eq!(link.link_kind, LinkKind::NewsLink);
            assert_eq!(link.quality, EvidenceQuality::ExplicitSecurityCode);
            assert!(
                link.visible_at(c.anchor.published_at, Mode::Exploratory)
                    .unwrap()
            );
            assert!(
                !link
                    .visible_at(c.anchor.published_at, Mode::StrictLive)
                    .unwrap()
            );
            assert_eq!(link.observed_at, c.anchor.first_read_at);
        }
        assert_eq!(
            content_hash(&out).unwrap(),
            content_hash(&project(&c)).unwrap()
        );
    }

    #[test]
    fn multiple_company_clause_does_not_assign_the_statement_to_each_company() {
        let c = fixture(Some("000001.SZ与000002.SZ签订订单。"), "公告");
        let out = project(&c);
        assert_eq!(out.links.len(), 2);
        assert!(out.links.iter().all(|l| {
            l.support == EvidenceSupport::Uncertain
                && l.limitations
                    .iter()
                    .any(|v| v == "multiple_companies_in_fact")
        }));
        let cancelled = project(&fixture(Some("000001.SZ取消订单。"), "公告"));
        assert_eq!(cancelled.links[0].support, EvidenceSupport::Refutes);
        let planned = project(&fixture(Some("000001.SZ拟签订订单。"), "公告"));
        assert_eq!(planned.links[0].support, EvidenceSupport::Uncertain);
    }

    #[test]
    fn current_dictionary_ambiguity_and_unmapped_articles_remain_distinct() {
        let hint = project(&fixture(Some("股票代码000001签订订单。"), "公告"));
        assert_eq!(hint.links[0].quality, EvidenceQuality::CurrentNameHint);
        assert!(
            hint.links[0]
                .limitations
                .iter()
                .any(|v| v == "current_names_are_hints")
        );
        let ambiguous = project(&fixture(Some("合成公司签订订单。"), "公告"));
        assert!(ambiguous.links.is_empty());
        assert_eq!(ambiguous.observation.ambiguous_entities, 1);
        let unmapped = project(&fixture(Some("某公司签订订单。"), "公告"));
        assert!(unmapped.links.is_empty());
        assert_eq!(unmapped.observation.ambiguous_entities, 0);
        assert!(unmapped.observation.event_kind.is_some());
        let unclassified = project(&fixture(None, "000001.SZ召开会议"));
        assert!(unclassified.observation.event_kind.is_none());
        assert_eq!(unclassified.links[0].support, EvidenceSupport::Uncertain);
        assert!(
            unclassified.links[0]
                .limitations
                .iter()
                .any(|v| v == "title_only")
        );
        assert!(matches!(
            unclassified.links[0].evidence,
            ThemeEvidenceRef::News {
                fact_index: None,
                ..
            }
        ));
    }

    #[test]
    fn rejects_future_context_unknown_classification_and_excessive_work() {
        let mut c = fixture(Some("000001.SZ签订订单。"), "公告");
        assert!(
            project_news_candidate(
                Uuid::from_u128(3),
                c.anchor.published_at - chrono::Duration::seconds(1),
                Mode::Exploratory,
                &c
            )
            .is_err()
        );
        assert!(
            project_news_candidate(
                Uuid::from_u128(3),
                c.anchor.published_at,
                Mode::HistoricalPublic,
                &c
            )
            .is_err()
        );
        c.content.entities[0].status = "invented_verified".into();
        assert!(
            project_news_candidate(
                Uuid::from_u128(3),
                c.anchor.published_at,
                Mode::Exploratory,
                &c
            )
            .is_err()
        );
        c.content.entities[0].status = "explicit".into();
        c.content.entities = vec![c.content.entities[0].clone(); 1001];
        c.content.facts = vec![c.content.facts[0].clone(); 1000];
        let error = project_news_candidate(
            Uuid::from_u128(3),
            c.anchor.published_at,
            Mode::Exploratory,
            &c,
        )
        .unwrap_err();
        assert_eq!(error.code, "capacity_exceeded");
    }
}
