use super::*;
use crate::domain::{
    explanation_inputs::tests::{fixture, member},
    member_pools::Confirmation,
    member_reference::{ChangeEvidence, RelativeStrength},
    member_state::MemberRole,
    theme_evidence::ThemeLinkEvidence,
    theme_result::ThemeLinkRow,
};
pub(crate) fn state(r: &ExplanationRequest) -> MemberState {
    MemberState {
        security_id: r.security_id.clone(),
        membership: MemberRole::Candidate,
        discovered: true,
        valid_from: None,
        confirmations: vec![],
        core: None,
        response: None,
        strength: RelativeStrength {
            security_id: r.security_id.clone(),
            status: "unknown".into(),
            reasons: vec!["formal_reference_pool_insufficient".into()],
            own: ChangeEvidence {
                security_id: r.security_id.clone(),
                adjusted_change: None,
                previous_reference: None,
                current_reference: None,
            },
            peers: vec![],
            missing_peers: vec![],
            denominator: 0,
            peer_mean_change: None,
            relative_change: None,
        },
        reasons: vec![],
    }
}
fn replace(input: &mut ExplanationInputs, e: ThemeLinkEvidence) {
    input.sources[0].links = vec![ThemeLinkRow::new(&input.sources[0].observations[0], e).unwrap()];
}
#[test]
fn repeated_mentions_hints_denials_and_expired_evidence_never_inflate_scores() {
    let (r, mut input) = fixture();
    let mut e = input.sources[0].links[0].evidence.clone();
    e.support = EvidenceSupport::Supports;
    replace(&mut input, e.clone());
    let scored = score_themes(&r, &input).unwrap();
    assert_eq!(scored[0].news.score, 1);
    assert!(!scored[0].supported_candidate);
    if let ThemeEvidenceRef::News { entity_index, .. } = &mut e.evidence {
        *entity_index = 1;
    }
    let extra = ThemeLinkRow::new(&input.sources[0].observations[0], e.clone()).unwrap();
    input.sources[0].links.push(extra);
    assert_eq!(score_themes(&r, &input).unwrap()[0].news.score, 1);
    e.support = EvidenceSupport::Refutes;
    let extra = ThemeLinkRow::new(&input.sources[0].observations[0], e.clone()).unwrap();
    input.sources[0].links.push(extra);
    let scored = score_themes(&r, &input).unwrap();
    assert_eq!(scored[0].score, 0);
    assert!(scored[0].news.conflicted);
    e.support = EvidenceSupport::Supports;
    e.quality = EvidenceQuality::CurrentNameHint;
    e.limitations.push("current_names_are_hints".into());
    replace(&mut input, e.clone());
    assert_eq!(score_themes(&r, &input).unwrap()[0].score, 0);
    e.quality = EvidenceQuality::ExplicitSecurityCode;
    e.validity.valid_to = Some(r.context.as_of);
    replace(&mut input, e);
    assert_eq!(
        score_themes(&r, &input).unwrap()[0].evidence[0].timing,
        "expired_or_unavailable"
    );
    assert_eq!(score_themes(&r, &input).unwrap()[0].score, 0);
}
#[test]
fn independent_facts_and_response_are_separate_and_postclose_news_cannot_explain_the_bar() {
    let (mut r, mut input) = fixture();
    let mut e = input.sources[0].links[0].evidence.clone();
    e.support = EvidenceSupport::Supports;
    replace(&mut input, e.clone());
    let mut m = member(&r, &input);
    let mut s = state(&r);
    s.membership = MemberRole::Core;
    s.valid_from = Some(r.context.as_of);
    s.confirmations = vec![Confirmation {
        confirmed_at: r.context.as_of,
        basis: ConfirmationBasis::CoreNews {
            link_id: input.sources[0].links[0].id.clone(),
            published_at: e.validity.valid_from,
        },
    }];
    m.member = Some(s);
    r.member_run_ids.push(m.run_id);
    input.members.push(m);
    let out = score_themes(&r, &input).unwrap();
    assert_eq!(out[0].news.score, 2);
    assert_eq!(out[0].trading.score, 0);
    assert!(out[0].supported_candidate);
    input.members[0]
        .member
        .as_mut()
        .unwrap()
        .confirmations
        .push(Confirmation {
            confirmed_at: r.context.as_of,
            basis: ConfirmationBasis::Responsive {
                validation_hash: "a".repeat(64),
                session_date: input.report.session_date,
            },
        });
    assert_eq!(score_themes(&r, &input).unwrap()[0].trading.score, 2);
    input.members[0]
        .member
        .as_mut()
        .unwrap()
        .strength
        .relative_change = Some("0.010000000001".into());
    assert_eq!(
        score_themes(&r, &input).unwrap()[0]
            .member
            .as_ref()
            .unwrap()
            .strength
            .relative_change
            .as_deref(),
        Some("0.010000000001")
    );
    e.known_at = TimeEvidence::Trusted {
        at: r.context.as_of - chrono::Duration::minutes(30),
        evidence: "synthetic_postclose".into(),
    };
    e.validity.valid_from = r.context.as_of - chrono::Duration::minutes(30);
    input.sources[0].run.context.as_of = r.context.as_of;
    replace(&mut input, e);
    let link_id = input.sources[0].links[0].id.clone();
    if let ConfirmationBasis::CoreNews { link_id: id, .. } =
        &mut input.members[0].member.as_mut().unwrap().confirmations[0].basis
    {
        *id = link_id;
    }
    let out = score_themes(&r, &input).unwrap();
    assert_eq!(out[0].news.score, 0);
    assert_eq!(out[0].evidence[0].timing, "after_session_close");
    assert_eq!(out[0].trading.score, 2);
}
#[test]
fn original_business_facts_and_registered_group_controls_have_distinct_tiers() {
    use crate::domain::theme_result::ThemeObservationRow;
    let (r, mut input) = fixture();
    let mut e = input.sources[0].links[0].evidence.clone();
    let dataset = Uuid::from_u128(80);
    input.sources[0].run.dataset_id = Some(dataset);
    e.origin = ThemeOrigin::BusinessTarget {
        namespace: "synthetic".into(),
        target: "synthetic-business".into(),
    };
    e.evidence = ThemeEvidenceRef::BusinessFact {
        dataset_id: dataset,
        revision_id: Uuid::from_u128(81),
    };
    e.link_kind = LinkKind::FundamentalLink;
    e.quality = EvidenceQuality::BusinessSourceFact;
    e.support = EvidenceSupport::Supports;
    let observation =
        ThemeObservationRow::new(ThemeObservation::Business { link: e.clone() }).unwrap();
    input.sources[0].observations = vec![observation.clone()];
    input.sources[0].links = vec![ThemeLinkRow::new(&observation, e.clone()).unwrap()];
    input.sources[0].discovery = BTreeMap::from([(
        observation.theme_id,
        BTreeSet::from([r.security_id.clone()]),
    )]);
    let scored = score_themes(&r, &input).unwrap();
    assert_eq!(scored[0].business.score, 2);
    assert_eq!(scored[0].news.score, 0);
    // Counterevidence remains visible and prevents a positive score.
    e.support = EvidenceSupport::Refutes;
    input.sources[0].observations =
        vec![ThemeObservationRow::new(ThemeObservation::Business { link: e.clone() }).unwrap()];
    replace(&mut input, e);
    assert_eq!(score_themes(&r, &input).unwrap()[0].business.score, 0);
    // The trading channel also accepts discovery controls as one point, never confirmation.
    let mut evidence = scored[0].evidence[0].clone();
    evidence.link_kind = LinkKind::TradingLink;
    evidence.quality = EvidenceQuality::UnvalidatedGroup;
    assert_eq!(
        channel(
            LinkKind::TradingLink,
            &[evidence.clone()],
            None,
            true,
            false
        )
        .score,
        0
    );
    evidence.quality = EvidenceQuality::PassedRegisteredNull;
    assert_eq!(
        channel(
            LinkKind::TradingLink,
            &[evidence.clone()],
            None,
            true,
            false
        )
        .score,
        1
    );
    // Real post-close statistical groups carry Uncertain support and after-close timestamps.
    evidence.support = EvidenceSupport::Uncertain;
    evidence.before_session_close = false;
    let postclose = channel(
        LinkKind::TradingLink,
        &[evidence.clone()],
        None,
        true,
        false,
    );
    assert_eq!(postclose.score, 1);
    assert_eq!(postclose.status, "discovery_statistic");
    evidence.quality = EvidenceQuality::UnvalidatedGroup;
    assert_eq!(
        channel(LinkKind::TradingLink, &[evidence], None, true, false).score,
        0
    );
}
