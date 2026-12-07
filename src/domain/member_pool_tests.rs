use super::*;
use crate::domain::{
    daily_report::{ComponentStatus, ReportCounts, ReportReadContext, ReportSummary},
    member_rules::MemberRules,
    record::Provenance,
    theme_business::BusinessProjectionStatus,
    theme_evidence::{
        EvidenceQuality, EvidenceSupport, LinkKind, ThemeEvidenceRef, ThemeLinkEvidence,
    },
    theme_market::MarketProjectionStatus,
    theme_news::NewsThemeObservation,
    theme_result::{THEME_RULE_VERSION, ThemeCounts, ThemeSummary, theme_rule_hash},
    time::TimeEvidence,
};
use chrono::{Datelike, Duration, Weekday};
pub(crate) fn calendar() -> CalendarSnapshot {
    let from: NaiveDate = "2026-09-01".parse().unwrap();
    let to: NaiveDate = "2026-12-01".parse().unwrap();
    let days = (0..(to - from).num_days())
        .map(|i| {
            let d = from + Duration::days(i);
            (d, !matches!(d.weekday(), Weekday::Sat | Weekday::Sun))
        })
        .collect();
    CalendarSnapshot {
        version: "synthetic".into(),
        source: "synthetic".into(),
        observed_at: "2026-12-01T08:00:00Z".parse().unwrap(),
        from,
        to,
        source_content_hash: content_hash(&days).unwrap(),
        days,
    }
}
pub(crate) fn report(id: u128, date: &str) -> CandidateReport {
    let component = ComponentStatus {
        status: "synthetic".into(),
        reasons: vec![],
    };
    CandidateReport {
        id: Uuid::from_u128(id),
        input_manifest_id: Uuid::from_u128(id + 100),
        news_run_id: Uuid::from_u128(id + 200),
        market_run_id: Uuid::from_u128(id + 300),
        session_date: date.parse().unwrap(),
        as_of: format!("{date}T08:00:00Z").parse().unwrap(),
        mode: Mode::Exploratory,
        content_hash: content_hash(&(id, date)).unwrap(),
        summary: ReportSummary {
            execution_status: "succeeded".into(),
            overall_status: "synthetic".into(),
            news_status: component.clone(),
            activity_status: component.clone(),
            return_status: component.clone(),
            graph_status: component.clone(),
            data_quality: component.clone(),
            research_eligibility: component,
            counts: ReportCounts {
                source_news_articles: 0,
                news_candidates: 0,
                unclassified: 0,
                title_only: 0,
                unmapped: 0,
                news_response_counts: BTreeMap::new(),
                securities: 0,
                activity_statuses: BTreeMap::new(),
                return_statuses: BTreeMap::new(),
                residual_statuses: BTreeMap::new(),
                graph_candidates: 0,
                edges: 0,
                groups: 0,
            },
            news_content_hash: "a".repeat(64),
            market_content_hash: "b".repeat(64),
            input_content_hash: "c".repeat(64),
        },
    }
}
pub(crate) struct Fixture {
    pub request: MemberRunRequest,
    pub source: ThemeRun,
    pub evidence: CandidateReport,
    pub freeze: CandidateReport,
    pub evaluation: CandidateReport,
    pub observations: Vec<ThemeObservationRow>,
    pub links: Vec<ThemeLinkRow>,
    pub calendar: CalendarSnapshot,
    pub previous: Option<PreviousMembership>,
}
impl Fixture {
    pub fn inputs(&self) -> PoolInputs<'_> {
        PoolInputs {
            evidence_run: &self.source,
            evidence_report: &self.evidence,
            observations: &self.observations,
            links: &self.links,
            freeze_report: &self.freeze,
            evaluation_report: &self.evaluation,
            freeze_calendar: &self.calendar,
            previous: self.previous.as_ref(),
        }
    }
    pub fn pools(&self) -> Result<FrozenPools> {
        freeze_pools(&self.request, self.inputs())
    }
    pub fn prior(&mut self) {
        self.request.previous_member_run_id = Some(Uuid::from_u128(30));
        self.previous = Some(PreviousMembership {
            id: Uuid::from_u128(30),
            origin: self.observations[0].content.origin().clone(),
            as_of: "2026-10-30T08:00:00Z".parse().unwrap(),
            mode: Mode::Exploratory,
            sealed: true,
            content_hash: Some("d".repeat(64)),
            members: vec![PriorMember {
                security_id: "000002.SZ".into(),
                confirmations: vec![Confirmation {
                    confirmed_at: "2026-10-30T08:00:00Z".parse().unwrap(),
                    basis: ConfirmationBasis::Responsive {
                        validation_hash: "e".repeat(64),
                        session_date: "2026-10-30".parse().unwrap(),
                    },
                }],
            }],
        });
    }
}
pub(crate) fn fixture() -> Fixture {
    let evidence = report(1, "2026-10-30");
    let freeze = report(2, "2026-11-02");
    let evaluation = report(3, "2026-11-30");
    let origin = ThemeOrigin::NewsEvent {
        event_id: "a".repeat(64),
    };
    let known_at = TimeEvidence::Trusted {
        at: evidence.as_of,
        evidence: "synthetic".into(),
    };
    let observation = ThemeObservationRow::new(ThemeObservation::News {
        news_run_id: evidence.news_run_id,
        observation: NewsThemeObservation {
            origin: origin.clone(),
            candidate_ordinal: 0,
            anchor_evidence_id: Uuid::from_u128(10),
            description: "synthetic".into(),
            event_kind: None,
            known_at: known_at.clone(),
            observed_at: evaluation.as_of,
            ambiguous_entities: 0,
            limitations: vec![],
        },
    })
    .unwrap();
    let link = ThemeLinkRow::new(
        &observation,
        ThemeLinkEvidence {
            origin: origin.clone(),
            security_id: "000001.SZ".into(),
            provenance: Provenance::Source,
            link_kind: LinkKind::NewsLink,
            evidence: ThemeEvidenceRef::News {
                report_id: evidence.id,
                candidate_ordinal: 0,
                anchor_evidence_id: Uuid::from_u128(10),
                entity_index: 0,
                fact_index: None,
            },
            support: EvidenceSupport::Uncertain,
            quality: EvidenceQuality::ExplicitSecurityCode,
            validity: Validity {
                valid_from: evidence.as_of,
                valid_to: None,
            },
            known_at,
            observed_at: evaluation.as_of,
            source_delay_seconds: 0,
            limitations: vec![],
        },
    )
    .unwrap();
    let context = ReportReadContext {
        as_of: evidence.as_of,
        mode: evidence.mode,
        input_manifest_id: evidence.input_manifest_id,
    };
    let source = ThemeRun {
        id: Uuid::from_u128(20),
        report_id: evidence.id,
        dataset_id: None,
        context,
        rule_version: THEME_RULE_VERSION.into(),
        rule_hash: theme_rule_hash().unwrap(),
        expected_observations: 1,
        expected_links: 1,
        prepared_hash: "f".repeat(64),
        sealed: true,
        content_hash: Some("f".repeat(64)),
        summary: Some(ThemeSummary {
            counts: ThemeCounts::from_rows(
                std::slice::from_ref(&observation),
                std::slice::from_ref(&link),
            ),
            market: crate::domain::theme_result::ThemeMarketSummary {
                status: MarketProjectionStatus::Unavailable,
                graph_status: "synthetic".into(),
                null_status: "not_evaluated".into(),
                null_reason: None,
            },
            business: crate::domain::theme_result::ThemeBusinessSummary {
                status: BusinessProjectionStatus::Unavailable,
                dataset_hash: None,
                provenance: None,
                non_business_relations: 0,
                excluded_relations: 0,
                retracted_relations: 0,
                unavailable_evidence_relations: 0,
                source_selection_conflicts: 0,
                limitations: vec![],
            },
            limitations: vec![],
        }),
    };
    let request = MemberRunRequest {
        intent_key: "synthetic-member-pool".into(),
        evidence_run_id: source.id,
        theme_id: origin.theme_id().unwrap(),
        freeze_report_id: freeze.id,
        evaluation_report_id: evaluation.id,
        evaluation_context: ReportReadContext {
            as_of: evaluation.as_of,
            mode: evaluation.mode,
            input_manifest_id: evaluation.input_manifest_id,
        },
        previous_member_run_id: None,
        rules: MemberRules::baseline(),
        numeric_environment: env!("DX_NUMERIC_ENV").into(),
        retry: Default::default(),
    };
    Fixture {
        request,
        source,
        evidence,
        freeze,
        evaluation,
        observations: vec![observation],
        links: vec![link],
        calendar: calendar(),
        previous: None,
    }
}
#[test]
fn discovery_never_promotes_itself_and_unmapped_observations_survive() {
    let mut f = fixture();
    f.prior();
    let p = f.pools().unwrap();
    assert_eq!(p.discovery[0].security_id, "000001.SZ");
    assert_eq!(p.validation, vec!["000002.SZ"]);
    assert_eq!(p.discovery[0].link_ids, vec![f.links[0].id.clone()]);
    let hash = content_hash(&p).unwrap();
    assert_eq!(hash, content_hash(&f.pools().unwrap()).unwrap());
    f.links.clear();
    let empty = f.pools().unwrap();
    assert!(empty.discovery.is_empty());
    assert_eq!(empty.observation_ids.len(), 1);
    assert_eq!(empty.validation, vec!["000002.SZ"]);
}
#[test]
fn frozen_pool_rejects_foreign_unsealed_or_future_sources() {
    for change in 0..10 {
        let mut f = fixture();
        f.prior();
        match change {
            0 => f.source.sealed = false,
            1 => f.source.id = Uuid::from_u128(999),
            2 => f.evidence.news_run_id = Uuid::from_u128(999),
            3 => f.previous.as_mut().unwrap().as_of = f.freeze.as_of,
            4 => f.previous.as_mut().unwrap().as_of = f.evaluation.as_of,
            5 => f.previous.as_mut().unwrap().sealed = false,
            6 => {
                f.previous.as_mut().unwrap().origin = ThemeOrigin::NewsEvent {
                    event_id: "b".repeat(64),
                }
            }
            7 => f.freeze.as_of = f.source.context.as_of - Duration::seconds(1),
            8 => f.links.push(f.links[0].clone()),
            _ => {
                f.previous.as_mut().unwrap().members[0].confirmations[0].confirmed_at =
                    f.freeze.as_of
            }
        }
        assert!(f.pools().is_err(), "case {change}");
    }
}
#[test]
fn expired_and_calendar_unknown_confirmations_do_not_enter_validation() {
    let mut f = fixture();
    f.prior();
    let c = &mut f.previous.as_mut().unwrap().members[0].confirmations[0];
    c.confirmed_at = "2026-09-01T08:00:00Z".parse().unwrap();
    c.basis = ConfirmationBasis::Responsive {
        validation_hash: "e".repeat(64),
        session_date: "2026-09-01".parse().unwrap(),
    };
    let expired = f.pools().unwrap();
    assert!(expired.validation.is_empty());
    assert_eq!(
        expired.prior_assessments[0].excluded_reasons,
        vec!["confirmation_expired"]
    );
    f.previous.as_mut().unwrap().members[0].confirmations[0].basis = ConfirmationBasis::CoreNews {
        link_id: "e".repeat(64),
        published_at: "2026-08-01T08:00:00Z".parse().unwrap(),
    };
    let unknown = f.pools().unwrap();
    assert!(unknown.validation.is_empty());
    assert_eq!(
        unknown.prior_assessments[0].excluded_reasons,
        vec!["confirmation_calendar_incomplete"]
    );
    assert_eq!(
        session_age(
            &f.calendar,
            "2026-10-30".parse().unwrap(),
            "2026-11-02".parse().unwrap()
        ),
        Some(1)
    );
}
