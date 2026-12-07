//! Synthetic original M2 computations; these are not real-source qualification claims.
use super::*;
use crate::{
    application::{
        member_inputs::MemberInputs,
        member_runs::{PreparedMembers, project_members},
    },
    domain::{
        member_core::tests::with_news,
        member_null::MemberStop,
        member_pools::{
            PoolInputs, PreviousMembership,
            tests::{Fixture, report},
        },
        member_reference::tests::feature,
        member_state::prior_members,
        member_window::tests::{market, residual},
        research_member_verification::{RecordedMemberSources, verify_recorded_members},
    },
};
use chrono::{Datelike, Duration, Weekday};

const FACTS: &str = "000001.SZ签订订单。000002.SZ签订订单。000003.SZ签订订单。000004.SZ签订订单。";
const MENTIONS: &str = "000001.SZ、000002.SZ、000003.SZ、000004.SZ今日股价波动。";

pub(crate) fn inputs(
    id: u128,
    body: &str,
    freeze: &str,
    evaluation: &str,
    prior: Option<PreviousMembership>,
) -> (Fixture, MemberInputs) {
    let result = inputs_with_discovery(id, body, freeze, evaluation, prior);
    assert_eq!(result.1.pools.discovery.len(), 4);
    result
}

pub(crate) fn inputs_with_discovery(
    id: u128,
    body: &str,
    freeze: &str,
    evaluation: &str,
    prior: Option<PreviousMembership>,
) -> (Fixture, MemberInputs) {
    let (mut f, news) = with_news(Some(body), "公告");
    f.freeze = report(id + 2, freeze);
    f.evaluation = report(id + 3, evaluation);
    f.request.freeze_report_id = f.freeze.id;
    f.request.evaluation_report_id = f.evaluation.id;
    f.request.evaluation_context = super::super::daily_report::ReportReadContext {
        as_of: f.evaluation.as_of,
        mode: f.evaluation.mode,
        input_manifest_id: f.evaluation.input_manifest_id,
    };
    f.request.previous_member_run_id = prior.as_ref().map(|p| p.id);
    f.previous = prior;
    f.calendar.to = f.evaluation.session_date.succ_opt().unwrap();
    f.calendar.days = (0..(f.calendar.to - f.calendar.from).num_days())
        .map(|i| {
            let d = f.calendar.from + Duration::days(i);
            (d, !matches!(d.weekday(), Weekday::Sat | Weekday::Sun))
        })
        .collect();
    f.calendar.source_content_hash = content_hash(&f.calendar.days).unwrap();
    let mut freeze_market = market(&f.freeze);
    freeze_market.calendar = f.calendar.clone();
    freeze_market.calendar.to = f.freeze.session_date.succ_opt().unwrap();
    freeze_market
        .calendar
        .days
        .retain(|d, _| *d < freeze_market.calendar.to);
    freeze_market.calendar.source_content_hash =
        content_hash(&freeze_market.calendar.days).unwrap();
    let mut evaluation_market = market(&f.evaluation);
    evaluation_market.calendar = f.calendar.clone();
    let pools = f.pools().unwrap();
    let dates: Vec<_> = f
        .calendar
        .trading_days()
        .unwrap()
        .into_iter()
        .filter(|d| *d > f.freeze.session_date)
        .take(20)
        .collect();
    let input = MemberInputs {
        source: f.source.clone(),
        evidence_report: f.evidence.clone(),
        freeze: f.freeze.clone(),
        evaluation: f.evaluation.clone(),
        freeze_market,
        evaluation_market,
        observations: f.observations.clone(),
        links: f.links.clone(),
        news,
        business: BTreeMap::new(),
        freeze_features: pools
            .discovery
            .iter()
            .map(|p| feature(&p.security_id, f.freeze.session_date, "1000000", "0.01"))
            .collect(),
        evaluation_features: pools
            .discovery
            .iter()
            .map(|p| {
                let mut row = feature(&p.security_id, f.evaluation.session_date, "1000000", "0.01");
                row.residuals = dates
                    .iter()
                    .enumerate()
                    .map(|(i, d)| residual(*d, ((i * 17) % 23) as f64 / 1000. - 0.011))
                    .collect();
                row
            })
            .collect(),
        pools,
    };
    (f, input)
}

pub(crate) fn derive(
    f: &Fixture,
    input: &MemberInputs,
    stop: Option<MemberStop>,
) -> (PreparedMembers, VerifiedMemberDerivation) {
    let mut prepared = project_members(&f.request, input, || stop).unwrap();
    prepared
        .rows
        .observations
        .sort_by(|a, b| a.observation_id.cmp(&b.observation_id));
    prepared
        .rows
        .links
        .sort_by(|a, b| a.link_id.cmp(&b.link_id));
    let verified = verify_recorded_members(
        &f.request,
        env!("DX_BUILD_FINGERPRINT"),
        RecordedMemberSources {
            pool: PoolInputs {
                evidence_run: &input.source,
                evidence_report: &input.evidence_report,
                observations: &input.observations,
                links: &input.links,
                freeze_report: &input.freeze,
                evaluation_report: &input.evaluation,
                freeze_calendar: &input.freeze_market.calendar,
                previous: f.previous.as_ref(),
            },
            freeze_market: &input.freeze_market,
            evaluation_market: &input.evaluation_market,
            freeze_features: &input.freeze_features,
            evaluation_features: &input.evaluation_features,
            news: &input.news,
            business: &input.business,
        },
        &prepared.rows,
        &prepared.output,
    )
    .unwrap();
    (prepared, verified)
}

pub(crate) fn predecessor(id: Uuid, f: &Fixture, prepared: &PreparedMembers) -> PreviousMembership {
    PreviousMembership {
        id,
        origin: prepared.output.frozen_context.origin.clone(),
        as_of: f.evaluation.as_of,
        mode: f.evaluation.mode,
        sealed: true,
        content_hash: Some(prepared.output.content_hash.clone()),
        members: prior_members(&prepared.rows.members),
    }
}

#[test]
fn actual_core_confirmations_are_independent_even_while_response_is_waiting() {
    let (f, input) = inputs(100, FACTS, "2026-11-17", "2026-11-30", None);
    let (p, v) = derive(&f, &input, None);
    let original = content_hash(&(&p.rows, &p.output)).unwrap();
    assert_eq!(v.window.status, WindowStatus::WaitingWindow);
    let proof = assess_independent_members(
        Uuid::from_u128(110),
        &f.request,
        &p.output,
        &p.rows,
        &v,
        None,
    )
    .unwrap();
    assert!(
        proof
            .members
            .iter()
            .all(|m| m.independently_confirmed == Some(true))
    );
    assert!(
        proof
            .members
            .iter()
            .all(|m| m.independent_response_passed.is_none())
    );
    assert!(
        proof.references.iter().all(|r| !r.independent),
        "current facts cannot enter the earlier frozen reference pool"
    );
    assert!(
        proof
            .members
            .iter()
            .flat_map(|m| &m.confirmations)
            .all(|c| c.independent && c.origin_run_id == proof.run_id)
    );
    assert_eq!(content_hash(&(&p.rows, &p.output)).unwrap(), original);
}

#[test]
fn bootstrap_confirmations_cannot_be_laundered_through_prior_validated_references() {
    let (first, input) = inputs(200, MENTIONS, "2026-11-17", "2026-12-15", None);
    let (p, v) = derive(&first, &input, None);
    assert!(
        p.rows
            .members
            .iter()
            .all(|m| m.membership == MemberRole::Responsive)
    );
    let parent = assess_independent_members(
        Uuid::from_u128(210),
        &first.request,
        &p.output,
        &p.rows,
        &v,
        None,
    )
    .unwrap();
    assert_eq!(parent.reference_kind, ReferenceKind::Bootstrap);
    assert!(
        parent
            .members
            .iter()
            .all(|m| m.independently_confirmed.is_none())
    );
    let (next, input) = inputs(
        300,
        MENTIONS,
        "2026-12-16",
        "2027-01-13",
        Some(predecessor(parent.run_id, &first, &p)),
    );
    let (p, v) = derive(&next, &input, None);
    assert_eq!(v.references.response_kind, ReferenceKind::PriorValidated);
    assert!(v.response.results.iter().all(|r| r.passed));
    let original = content_hash(&(&p.rows, &p.output)).unwrap();
    let proof = assess_independent_members(
        Uuid::from_u128(310),
        &next.request,
        &p.output,
        &p.rows,
        &v,
        Some(&parent),
    )
    .unwrap();
    assert_eq!(proof.references.len(), 4);
    assert!(proof.references.iter().all(|r| !r.independent));
    assert!(proof.members.iter().all(|m| m.independently_confirmed.is_none() && m.independent_response_passed.is_none()));
    assert!(
        proof
            .members
            .iter()
            .flat_map(|m| &m.confirmations)
            .all(|c| !c.independent)
    );
    assert_eq!(content_hash(&(&p.rows, &p.output)).unwrap(), original);
}

fn independent_parent() -> (Fixture, PreparedMembers, ResearchMemberIndependence) {
    let (f, input) = inputs(400, FACTS, "2026-11-17", "2026-11-30", None);
    let (p, v) = derive(&f, &input, None);
    let proof = assess_independent_members(
        Uuid::from_u128(410),
        &f.request,
        &p.output,
        &p.rows,
        &v,
        None,
    )
    .unwrap();
    assert!(
        proof
            .members
            .iter()
            .all(|m| m.independently_confirmed == Some(true))
    );
    (f, p, proof)
}

#[test]
fn response_uses_actual_independent_freeze_confirmations_even_after_the_facts_expire() {
    let (first, p, parent) = independent_parent();
    let (f, input) = inputs(
        500,
        FACTS,
        "2026-12-01",
        "2026-12-29",
        Some(predecessor(parent.run_id, &first, &p)),
    );
    let (p, v) = derive(&f, &input, None);
    assert_eq!(v.references.response_kind, ReferenceKind::PriorValidated);
    assert!(v.core.iter().all(|c| !c.eligible));
    assert!(
        p.rows
            .members
            .iter()
            .all(|m| m.membership == MemberRole::Responsive)
    );
    let proof = assess_independent_members(
        Uuid::from_u128(510),
        &f.request,
        &p.output,
        &p.rows,
        &v,
        Some(&parent),
    )
    .unwrap();
    assert!(proof.references.iter().all(|r| r.independent));
    assert!(
        proof
            .references
            .iter()
            .flat_map(|r| &r.confirmations)
            .all(|c| c.origin_run_id == parent.run_id)
    );
    assert!(
        proof
            .members
            .iter()
            .all(|m| m.independent_response_passed == Some(true)
                && m.independently_confirmed == Some(true))
    );
    assert!(
        proof
            .members
            .iter()
            .flat_map(|m| &m.confirmations)
            .all(|c| c.origin_run_id == proof.run_id)
    );
    assert_eq!(proof.previous_proof_hash, Some(parent.content_hash));
}

#[test]
fn complete_independent_zero_passes_differ_from_partial_or_immature_control() {
    let (first, p, parent) = independent_parent();
    let prior = predecessor(parent.run_id, &first, &p);
    let (f, mut input) = inputs(600, FACTS, "2026-12-01", "2026-12-29", Some(prior.clone()));
    for (i, row) in input.evaluation_features.iter_mut().enumerate() {
        if i % 2 == 1 {
            for point in &mut row.residuals {
                let value = point.residual.as_ref().unwrap().parse::<f64>().unwrap();
                *point = residual(point.date, -value);
            }
        }
    }
    let (p, v) = derive(&f, &input, None);
    assert_eq!(v.response.null.status, "complete");
    assert!(v.response.results.iter().all(|r| !r.passed));
    let proof = assess_independent_members(
        Uuid::from_u128(610),
        &f.request,
        &p.output,
        &p.rows,
        &v,
        Some(&parent),
    )
    .unwrap();
    assert!(
        proof
            .members
            .iter()
            .all(|m| m.independent_response_passed == Some(false)
                && m.independently_confirmed == Some(false))
    );
    let (p, v) = derive(&f, &input, Some(MemberStop::Cancelled));
    let partial = assess_independent_members(
        Uuid::from_u128(611),
        &f.request,
        &p.output,
        &p.rows,
        &v,
        Some(&parent),
    )
    .unwrap();
    assert!(partial.members.iter().all(|m| m.independent_response_passed.is_none() && m.independently_confirmed.is_none()));
    let (f, input) = inputs(620, FACTS, "2026-12-01", "2026-12-15", Some(prior));
    let (p, v) = derive(&f, &input, None);
    let immature = assess_independent_members(
        Uuid::from_u128(630),
        &f.request,
        &p.output,
        &p.rows,
        &v,
        Some(&parent),
    )
    .unwrap();
    assert_eq!(v.window.status, WindowStatus::WaitingWindow);
    assert!(
        immature
            .members
            .iter()
            .all(|m| m.independent_response_passed.is_none())
    );
}

#[test]
fn parent_proof_must_match_actual_identity_clock_source_and_confirmations() {
    let (first, p, parent) = independent_parent();
    let (f, input) = inputs(
        700,
        FACTS,
        "2026-12-01",
        "2026-12-29",
        Some(predecessor(parent.run_id, &first, &p)),
    );
    let (p, v) = derive(&f, &input, None);
    let run = Uuid::from_u128(710);
    assert!(assess_independent_members(run, &f.request, &p.output, &p.rows, &v, None).is_err());
    for mutation in 0..5 {
        let mut changed = parent.clone();
        match mutation {
            0 => changed.run_id = Uuid::from_u128(999),
            1 => changed.original_run_hash = "e".repeat(64),
            2 => changed.as_of = f.freeze.as_of,
            3 => changed.origin_hash = "e".repeat(64),
            _ => changed.members[0].confirmations.clear(),
        }
        changed.content_hash = changed.fingerprint().unwrap();
        assert!(
            assess_independent_members(run, &f.request, &p.output, &p.rows, &v, Some(&changed))
                .is_err(),
            "mutation {mutation}"
        );
    }
}
