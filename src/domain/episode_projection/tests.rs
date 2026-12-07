use super::*;
use crate::domain::{
    daily_report::*,
    episode_contract::tests::context,
    record::Validity,
    theme_business::BusinessProjectionStatus,
    theme_evidence::{EvidenceSupport, LinkKind, ThemeEvidenceRef, ThemeLinkEvidence},
    theme_market::{MarketProjectionStatus, MarketThemeObservation},
    theme_news::NewsThemeObservation,
    theme_result::{ThemeBusinessSummary, ThemeMarketSummary, ThemeSummary},
    time::TimeEvidence,
};
use uuid::Uuid;

struct Fixture {
    context: EpisodeContext,
    report: CandidateReport,
    run: ThemeRun,
    observations: Vec<ThemeObservationRow>,
    links: Vec<ThemeLinkRow>,
    business_hash: String,
}
impl Fixture {
    fn source(&self) -> EpisodeSource<'_> {
        EpisodeSource {
            run: &self.run,
            report: &self.report,
            business_hash: &self.business_hash,
            observations: &self.observations,
            links: &self.links,
            provenance: Provenance::Synthetic,
        }
    }
    fn project(&self) -> Result<Vec<EpisodeObservation>> {
        project_episode_source(&self.context, self.source())
    }
    fn seal(&mut self) {
        let counts = ThemeCounts::from_rows(&self.observations, &self.links);
        self.report.summary.counts.news_candidates = counts.news_observations;
        self.report.summary.counts.groups = counts.group_observations;
        self.run.summary.as_mut().unwrap().counts = counts;
        let observations = self
            .observations
            .iter()
            .map(|o| (o.id.clone(), content_hash(&o.content).unwrap()))
            .collect::<BTreeMap<_, _>>();
        let links = self
            .links
            .iter()
            .map(|l| (l.id.clone(), content_hash(&l.evidence).unwrap()))
            .collect::<BTreeMap<_, _>>();
        let hash = content_hash(&(
            THEME_RULE_VERSION,
            &self.business_hash,
            observations,
            links,
            self.run.summary.as_ref().unwrap(),
        ))
        .unwrap();
        self.context.source_hash = hash.clone();
        self.run.prepared_hash = hash.clone();
        self.run.content_hash = Some(hash);
        self.run.expected_observations = self.observations.len();
        self.run.expected_links = self.links.len();
    }
}
fn fixture() -> Fixture {
    let context = context(10, 0);
    let report: CandidateReport = serde_json::from_value(serde_json::json!({
        "id": Uuid::from_u128(700), "input_manifest_id": context.input_manifest_id,
        "news_run_id": Uuid::from_u128(701), "market_run_id": Uuid::from_u128(702),
        "session_date": context.session_date, "as_of": context.as_of, "mode": context.mode,
        "content_hash": "d".repeat(64),
        "summary": {
            "execution_status": "succeeded", "overall_status": "partial",
            "news_status": {"status":"complete", "reasons":[]},
            "activity_status": {"status":"complete", "reasons":[]},
            "return_status": {"status":"complete", "reasons":[]},
            "graph_status": {"status":"complete", "reasons":[]},
            "data_quality": {"status":"complete", "reasons":[]},
            "research_eligibility": {"status":"blocked", "reasons":["synthetic_fixture"]},
            "counts": {
                "source_news_articles":3, "news_candidates":3, "unclassified":3,
                "title_only":0, "unmapped":1, "news_response_counts":{}, "securities":0,
                "activity_statuses":{}, "return_statuses":{}, "residual_statuses":{},
                "graph_candidates":0, "edges":0, "groups":0
            },
            "news_content_hash":"e".repeat(64), "market_content_hash":"f".repeat(64),
            "input_content_hash":"a".repeat(64)
        }
    }))
    .unwrap();
    let observations = (0..3)
        .map(|ordinal| {
            ThemeObservationRow::new(ThemeObservation::News {
                news_run_id: report.news_run_id,
                observation: NewsThemeObservation {
                    origin: ThemeOrigin::NewsEvent {
                        event_id: content_hash(&(ordinal == 2)).unwrap(),
                    },
                    candidate_ordinal: ordinal,
                    anchor_evidence_id: Uuid::from_u128(800 + ordinal as u128),
                    description: "synthetic fixture".into(),
                    event_kind: None,
                    known_at: TimeEvidence::Trusted {
                        at: context.as_of,
                        evidence: "synthetic".into(),
                    },
                    observed_at: context.as_of + chrono::Duration::days(2),
                    ambiguous_entities: 0,
                    limitations: vec!["synthetic_fixture".into()],
                },
            })
            .unwrap()
        })
        .collect::<Vec<_>>();
    let mut links = Vec::new();
    for (ordinal, quality, code) in [
        (0, EvidenceQuality::ExplicitSecurityCode, "TEST.000001.SZ"),
        (1, EvidenceQuality::VerifiedHistoricalName, "TEST.000001.SZ"),
        (1, EvidenceQuality::CurrentNameHint, "TEST.000002.SZ"),
    ] {
        links.push(
            ThemeLinkRow::new(
                &observations[ordinal],
                ThemeLinkEvidence {
                    origin: observations[ordinal].content.origin().clone(),
                    security_id: code.into(),
                    provenance: Provenance::Synthetic,
                    link_kind: LinkKind::NewsLink,
                    evidence: ThemeEvidenceRef::News {
                        report_id: report.id,
                        candidate_ordinal: ordinal,
                        anchor_evidence_id: Uuid::from_u128(800 + ordinal as u128),
                        entity_index: links.len(),
                        fact_index: None,
                    },
                    support: EvidenceSupport::Uncertain,
                    quality,
                    validity: Validity {
                        valid_from: context.as_of,
                        valid_to: None,
                    },
                    known_at: TimeEvidence::Trusted {
                        at: context.as_of,
                        evidence: "synthetic".into(),
                    },
                    observed_at: context.as_of + chrono::Duration::days(2),
                    source_delay_seconds: 0,
                    limitations: if quality == EvidenceQuality::CurrentNameHint {
                        vec!["current_names_are_hints".into()]
                    } else {
                        vec![]
                    },
                },
            )
            .unwrap(),
        );
    }
    let run = ThemeRun {
        id: context.source_run_id,
        report_id: report.id,
        dataset_id: None,
        context: ReportReadContext {
            as_of: context.as_of,
            mode: context.mode,
            input_manifest_id: context.input_manifest_id,
        },
        rule_version: THEME_RULE_VERSION.into(),
        rule_hash: theme_rule_hash().unwrap(),
        expected_observations: 0,
        expected_links: 0,
        prepared_hash: String::new(),
        sealed: true,
        content_hash: None,
        summary: Some(ThemeSummary {
            counts: ThemeCounts::default(),
            market: ThemeMarketSummary {
                status: MarketProjectionStatus::Complete,
                graph_status: "complete".into(),
                null_status: "complete".into(),
                null_reason: None,
            },
            business: ThemeBusinessSummary {
                status: BusinessProjectionStatus::Unavailable,
                dataset_hash: None,
                provenance: None,
                non_business_relations: 0,
                excluded_relations: 0,
                retracted_relations: 0,
                unavailable_evidence_relations: 0,
                source_selection_conflicts: 0,
                limitations: vec!["synthetic_fixture".into()],
            },
            limitations: vec!["synthetic_fixture".into()],
        }),
    };
    let mut result = Fixture {
        context,
        report,
        run,
        observations,
        links,
        business_hash: content_hash(&"a frozen earlier build").unwrap(),
    };
    result.seal();
    result
}

#[test]
fn full_projection_preserves_unmapped_and_all_references_but_excludes_name_hints() {
    let mut f = fixture();
    let projected = f.project().unwrap();
    assert_eq!(projected.len(), 2);
    let mapped = projected.iter().find(|o| !o.members.is_empty()).unwrap();
    assert_eq!(mapped.members, ["TEST.000001.SZ"]);
    assert_eq!(mapped.source_observation_ids.len(), 2);
    assert_eq!(mapped.omitted_name_hints, 1);
    assert_eq!(projected.iter().filter(|o| o.members.is_empty()).count(), 1);
    assert!(
        projected
            .iter()
            .all(|o| o.provenance == Provenance::Synthetic)
    );
    f.observations.reverse();
    f.links.reverse();
    assert_eq!(
        content_hash(&projected).unwrap(),
        content_hash(&f.project().unwrap()).unwrap()
    );
    // The original business hash, including its old build, is retained verbatim.
    f.business_hash = content_hash(&"a different build").unwrap();
    assert_eq!(f.project().unwrap_err().field, "theme_output");
}

#[test]
fn missing_duplicate_corrupt_or_foreign_source_is_rejected() {
    let mut f = fixture();
    f.links.pop();
    assert_eq!(f.project().unwrap_err().field, "episode_source");
    let mut f = fixture();
    f.links[1] = f.links[0].clone();
    assert_eq!(f.project().unwrap_err().field, "episode_source_link");
    let mut f = fixture();
    f.observations[2] = f.observations[0].clone();
    f.seal();
    assert_eq!(f.project().unwrap_err().field, "episode_source_observation");
    let mut f = fixture();
    if let ThemeObservation::News { observation, .. } = &mut f.observations[2].content {
        observation.description = "corrupt".into();
    }
    assert_eq!(f.project().unwrap_err().field, "theme_output");
    let mut f = fixture();
    f.report.news_run_id = Uuid::from_u128(900);
    assert_eq!(f.project().unwrap_err().field, "episode_news_source");
    let mut f = fixture();
    f.run.sealed = false;
    assert_eq!(f.project().unwrap_err().code, "not_ready");
    let mut f = fixture();
    f.run.summary.as_mut().unwrap().counts.news_links += 1;
    assert_eq!(f.project().unwrap_err().field, "episode_source_counts");
    let mut f = fixture();
    f.report.session_date += chrono::Duration::days(1);
    assert_eq!(f.project().unwrap_err().field, "episode_source");
}

#[test]
fn even_consistent_manifests_cannot_supply_future_or_mixed_provenance() {
    let mut f = fixture();
    if let ThemeObservation::News { observation, .. } = &mut f.observations[2].content {
        observation.known_at = TimeEvidence::Trusted {
            at: f.context.as_of + chrono::Duration::seconds(1),
            evidence: "synthetic".into(),
        };
    }
    f.seal();
    assert_eq!(f.project().unwrap_err().field, "episode_news_source");
    let mut f = fixture();
    f.links[0].evidence.validity.valid_from += chrono::Duration::seconds(1);
    f.links[0] = ThemeLinkRow::new(&f.observations[0], f.links[0].evidence.clone()).unwrap();
    f.seal();
    assert_eq!(f.project().unwrap_err().field, "episode_source_link");
    let mut f = fixture();
    f.links[0].evidence.provenance = Provenance::Source;
    f.links[0].evidence.security_id = "000001.SZ".into();
    f.links[0] = ThemeLinkRow::new(&f.observations[0], f.links[0].evidence.clone()).unwrap();
    f.seal();
    assert_eq!(f.project().unwrap_err().field, "episode_source_link");
}

#[test]
fn trading_and_business_sources_keep_their_own_origins_and_context() {
    let mut f = fixture();
    let group = ThemeObservationRow::new(ThemeObservation::Group {
        market_run_id: f.report.market_run_id,
        observation: MarketThemeObservation {
            origin: ThemeOrigin::MarketGroup {
                group_id: "b".repeat(64),
            },
            name: None,
            session_date: f.context.session_date,
            statistical_status: "unvalidated_group".into(),
            known_at: TimeEvidence::Unverified {
                at: f.context.as_of,
                reason: "synthetic".into(),
            },
            observed_at: f.context.as_of,
            limitations: vec![],
        },
    })
    .unwrap();
    let mut trading = f.links[0].evidence.clone();
    trading.origin = group.content.origin().clone();
    trading.link_kind = LinkKind::TradingLink;
    trading.quality = EvidenceQuality::UnvalidatedGroup;
    trading.evidence = ThemeEvidenceRef::Group {
        report_id: f.report.id,
        group_id: "b".repeat(64),
    };
    f.links.push(ThemeLinkRow::new(&group, trading).unwrap());
    f.observations.push(group);
    let mut business = f.links[0].evidence.clone();
    business.origin = ThemeOrigin::BusinessTarget {
        namespace: "synthetic".into(),
        target: "synthetic business".into(),
    };
    business.link_kind = LinkKind::FundamentalLink;
    business.quality = EvidenceQuality::BusinessSourceFact;
    let dataset_id = Uuid::from_u128(950);
    f.run.dataset_id = Some(dataset_id);
    business.evidence = ThemeEvidenceRef::BusinessFact {
        dataset_id,
        revision_id: Uuid::from_u128(951),
    };
    let row = ThemeObservationRow::new(ThemeObservation::Business {
        link: business.clone(),
    })
    .unwrap();
    f.links.push(ThemeLinkRow::new(&row, business).unwrap());
    f.observations.push(row);
    f.seal();
    let projected = f.project().unwrap();
    assert_eq!(projected.len(), 4);
    assert_eq!(
        projected
            .iter()
            .filter(|o| !matches!(o.origin, ThemeOrigin::NewsEvent { .. }))
            .count(),
        2
    );
    f.run.dataset_id = None;
    assert!(f.project().is_err());
}

#[test]
fn full_source_count_and_byte_budgets_fail_without_truncation() {
    let mut f = fixture();
    f.observations = vec![f.observations[0].clone(); EpisodeRules::baseline().max_observations + 1];
    assert_eq!(f.project().unwrap_err().code, "capacity_exceeded");
    let mut bytes = 0;
    consume_bytes(&mut bytes, &"123", 5).unwrap();
    assert_eq!(
        consume_bytes(&mut bytes, &"", 5).unwrap_err().code,
        "capacity_exceeded"
    );
}
