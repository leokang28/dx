use super::*;
use crate::domain::{
    member_pools::tests::{Fixture, fixture, report},
    theme_news::tests::fixture as news_fixture,
    theme_result::{ThemeObservation, ThemeObservationRow},
};

pub(crate) fn with_news(
    body: Option<&str>,
    title: &str,
) -> (Fixture, BTreeMap<usize, StoredCandidate>) {
    let mut f = fixture();
    f.evidence = report(1, "2026-11-17");
    f.freeze = report(2, "2026-11-17");
    f.source.context.as_of = f.evidence.as_of;
    let c = news_fixture(body, title);
    attach_news(&mut f, c)
}
fn attach_news(f: &mut Fixture, c: StoredCandidate) -> (Fixture, BTreeMap<usize, StoredCandidate>) {
    let p = project_news_candidate(f.evidence.id, f.evidence.as_of, f.evidence.mode, &c).unwrap();
    let observation = ThemeObservationRow::new(ThemeObservation::News {
        news_run_id: f.evidence.news_run_id,
        observation: p.observation,
    })
    .unwrap();
    f.request.theme_id = observation.theme_id.clone();
    f.links = p
        .links
        .into_iter()
        .map(|e| ThemeLinkRow::new(&observation, e).unwrap())
        .collect();
    f.observations = vec![observation];
    f.source.expected_links = f.links.len();
    // Fixture is deliberately owned; reconstruct by moving its fields in the caller helper.
    let out = Fixture {
        request: f.request.clone(),
        source: f.source.clone(),
        evidence: f.evidence.clone(),
        freeze: f.freeze.clone(),
        evaluation: f.evaluation.clone(),
        observations: f.observations.clone(),
        links: f.links.clone(),
        calendar: f.calendar.clone(),
        previous: None,
    };
    (out, BTreeMap::from([(c.ordinal, c)]))
}
fn run(
    f: &Fixture,
    news: &BTreeMap<usize, StoredCandidate>,
    business: &BTreeMap<Uuid, Revision>,
) -> Result<Vec<CoreAssessment>> {
    qualify_core(
        &f.request,
        &f.pools()?,
        CoreInputs {
            source: &f.source,
            freeze: &f.freeze,
            evaluation: &f.evaluation,
            calendar: &f.calendar,
            links: &f.links,
            news,
            business,
        },
    )
}
#[test]
fn explicit_reported_fact_can_qualify_but_confirmation_starts_at_evaluation() {
    let (f, news) = with_news(Some("000001.SZ签订订单。"), "公告");
    let out = run(&f, &news, &BTreeMap::new()).unwrap();
    assert_eq!(out.len(), 1);
    assert!(out[0].eligible);
    assert_eq!(out[0].confirmations[0].confirmed_at, f.evaluation.as_of);
    assert!(f.pools().unwrap().validation.is_empty());
    let mut invalid = news.clone();
    invalid.get_mut(&0).unwrap().content.facts[0].fact.status = "planned".into();
    assert_eq!(
        run(&f, &invalid, &BTreeMap::new()).unwrap_err().code,
        "context_conflict"
    );
    let mut future = news.clone();
    future.get_mut(&0).unwrap().anchor.published_at = f.evaluation.as_of;
    assert!(run(&f, &future, &BTreeMap::new()).is_err());
    assert!(run(&f, &BTreeMap::new(), &BTreeMap::new()).is_err());
}
#[test]
fn hints_mentions_plans_denials_conflicts_and_ambiguous_subjects_are_not_core() {
    for (body, title) in [
        (Some("000001.SZ今日股价上涨。"), "行情"),
        (Some("000001.SZ计划签订订单。"), "公告"),
        (Some("000001.SZ否认签订订单。"), "公告"),
        (Some("000001.SZ取消订单。"), "公告"),
        (Some("000001.SZ与000002.SZ签订订单。"), "公告"),
        (Some("000001.SZ签订订单；000001.SZ否认签订订单。"), "公告"),
        (None, "000001.SZ签订订单"),
        (Some("公司召开业务交流会议。"), "000001.SZ签订订单"),
        (Some("合成公司签订订单。"), "公告"),
    ] {
        let (f, news) = with_news(body, title);
        let out = run(&f, &news, &BTreeMap::new()).unwrap();
        assert!(out.iter().all(|a| !a.eligible), "{body:?} {title}");
    }
    let (mut f, mut news) = with_news(Some("000001.SZ签订订单。"), "公告");
    let c = news.get_mut(&0).unwrap();
    c.content.entities[0].method = "name".into();
    c.content.entities[0].status = "current_dictionary_hint".into();
    let (f, news) = attach_news(&mut f, c.clone());
    let out = run(&f, &news, &BTreeMap::new()).unwrap();
    assert!(!out[0].eligible);
    assert!(out[0].links[0].reasons.contains(&"entity_is_hint".into()));
}
#[test]
fn news_age_and_business_expiry_preserve_unqualified_evidence() {
    let (mut f, mut news) = with_news(Some("000001.SZ签订订单。"), "公告");
    news.get_mut(&0).unwrap().anchor.published_at = "2026-09-01T08:00:00Z".parse().unwrap();
    let (f, news) = attach_news(&mut f, news.remove(&0).unwrap());
    let out = run(&f, &news, &BTreeMap::new()).unwrap();
    assert!(!out[0].eligible);
    assert!(
        out[0].links[0]
            .reasons
            .contains(&"confirmation_expired".into())
    );
    let mut f = fixture();
    use crate::domain::{record::*, time::*};
    let known = TimeEvidence::Trusted {
        at: f.evidence.as_of,
        evidence: "synthetic".into(),
    };
    let mut revision = Revision {
        id: Uuid::from_u128(80),
        record: NormalizedRecord {
            validity_from_capture: false,
            schema_version: "normalized-0.1".into(),
            source: "TEST.reference".into(),
            logical_fact_id: "TEST.business".into(),
            source_revision_key: "1".into(),
            source_order: Some(1),
            source_order_evidence: Some("synthetic".into()),
            parser_version: "1".into(),
            operation: Operation::Upsert,
            retraction_reason: None,
            times: VersionTimes {
                version_published_at: known.clone(),
                version_first_seen_at: known,
                ingested_at: f.evaluation.as_of,
            },
            raw_payload: RawPayload {
                media_type: "application/json".into(),
                text: "{}".into(),
            },
            provenance_kind: Provenance::Synthetic,
            fact: Payload::SecurityRelation(Relation {
                security_id: "TEST.000001.SZ".into(),
                target: "synthetic-target".into(),
                relation_type: RelationKind::Business,
                validity: Validity {
                    valid_from: f.evidence.as_of,
                    valid_to: None,
                },
                evidence_revision_id: None,
                source_evidence: "synthetic".into(),
            }),
        },
    };
    for expired in [false, true] {
        if let Payload::SecurityRelation(r) = &mut revision.record.fact {
            r.validity.valid_to = expired.then_some(f.evaluation.as_of);
        }
        let link = project_business_relation(
            Uuid::from_u128(90),
            &revision,
            f.evidence.as_of,
            f.evidence.mode,
            0,
        )
        .unwrap()
        .unwrap();
        let observation =
            ThemeObservationRow::new(ThemeObservation::Business { link: link.clone() }).unwrap();
        f.source.dataset_id = Some(Uuid::from_u128(90));
        f.request.theme_id = observation.theme_id.clone();
        f.links = vec![ThemeLinkRow::new(&observation, link).unwrap()];
        f.observations = vec![observation];
        let out = run(
            &f,
            &BTreeMap::new(),
            &BTreeMap::from([(revision.id, revision.clone())]),
        )
        .unwrap();
        assert_eq!(out[0].eligible, !expired);
        assert!(run(&f, &BTreeMap::new(), &BTreeMap::new()).is_err());
    }
}
