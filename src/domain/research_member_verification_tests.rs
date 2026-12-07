//! Synthetic local-rule proofs; real source membership and independent ancestry are separate.
use super::*;
use crate::{
    application::{
        member_inputs::MemberInputs,
        member_runs::{PreparedMembers, project_members},
    },
    domain::{
        member_core::tests::with_news,
        member_pools::{PreviousMembership, tests::Fixture},
        member_reference::{ReferenceKind, tests::feature},
        member_state::MemberRole,
        member_window::{WindowStatus, tests::market},
    },
};

fn fixture(prior: bool) -> (Fixture, MemberInputs, PreparedMembers) {
    let (mut f, news) = with_news(Some("000001.SZ签订订单。"), "公告");
    if prior {
        f.prior();
    }
    let codes = if prior {
        vec!["000001.SZ", "000002.SZ"]
    } else {
        vec!["000001.SZ"]
    };
    let input = MemberInputs {
        source: f.source.clone(),
        evidence_report: f.evidence.clone(),
        freeze: f.freeze.clone(),
        evaluation: f.evaluation.clone(),
        freeze_market: market(&f.freeze),
        evaluation_market: market(&f.evaluation),
        observations: f.observations.clone(),
        links: f.links.clone(),
        news,
        business: BTreeMap::new(),
        pools: f.pools().unwrap(),
        freeze_features: codes
            .iter()
            .map(|c| {
                feature(
                    c,
                    f.freeze.session_date,
                    "10000000000000000.0000000001",
                    "0.01",
                )
            })
            .collect(),
        evaluation_features: codes
            .iter()
            .map(|c| feature(c, f.evaluation.session_date, "1000000", "0.01"))
            .collect(),
    };
    let mut prepared = project_members(&f.request, &input, || None).unwrap();
    // Persisted inventory is canonical even when source projection order differs.
    prepared
        .rows
        .observations
        .sort_by(|a, b| a.observation_id.cmp(&b.observation_id));
    prepared
        .rows
        .links
        .sort_by(|a, b| a.link_id.cmp(&b.link_id));
    (f, input, prepared)
}

fn verify(
    request: &MemberRunRequest,
    build: &str,
    input: &MemberInputs,
    prior: Option<&PreviousMembership>,
    prepared: &PreparedMembers,
) -> Result<VerifiedMemberDerivation> {
    verify_recorded_members(
        request,
        build,
        RecordedMemberSources {
            pool: PoolInputs {
                evidence_run: &input.source,
                evidence_report: &input.evidence_report,
                observations: &input.observations,
                links: &input.links,
                freeze_report: &input.freeze,
                evaluation_report: &input.evaluation,
                freeze_calendar: &input.freeze_market.calendar,
                previous: prior,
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
}

/// Deliberately coherent rewritten manifests prove rejection is beyond checking local hashes.
fn rehash(prepared: &mut PreparedMembers) {
    let o = &mut prepared.output;
    o.pool_hashes = prepared
        .rows
        .frozen
        .iter()
        .map(|r| (r.security_id.clone(), content_hash(r).unwrap()))
        .collect();
    o.member_hashes = prepared
        .rows
        .members
        .iter()
        .map(|r| (r.security_id.clone(), content_hash(r).unwrap()))
        .collect();
    o.summary.counts = MemberCounts::from_rows(&prepared.rows.members);
    o.content_hash = content_hash(&(
        "m2-member-output-v1",
        &o.business_hash,
        &o.observation_hashes,
        &o.link_hashes,
        &o.pool_hashes,
        &o.member_hashes,
        &o.frozen_context,
        &o.summary,
    ))
    .unwrap();
    o.validate().unwrap();
}

#[test]
fn original_core_fact_pool_and_waiting_window_are_reconstructed_without_mutation() {
    let (f, input, p) = fixture(false);
    let before = content_hash(&(&p.rows, &p.output)).unwrap();
    let result = verify(&f.request, env!("DX_BUILD_FINGERPRINT"), &input, None, &p).unwrap();
    assert_eq!(result.window.status, WindowStatus::WaitingWindow);
    assert_eq!(result.references.response_kind, ReferenceKind::Bootstrap);
    assert!(result.core[0].eligible);
    assert!(result.pools.validation.is_empty());
    assert_eq!(p.rows.members[0].membership, MemberRole::Core);
    assert_eq!(
        p.rows.members[0].confirmations[0].confirmed_at,
        f.evaluation.as_of
    );
    assert_eq!(result.response.null.status, "unavailable");
    assert_eq!(content_hash(&(&p.rows, &p.output)).unwrap(), before);
}

#[test]
fn archive_retains_original_build_and_abi_but_execution_rejects_them() {
    let (mut f, mut input, mut p) = fixture(false);
    let old_numeric = "b".repeat(64);
    let old_build = "c".repeat(64);
    f.request.numeric_environment = old_numeric.clone();
    input.freeze_market.numeric_environment = old_numeric.clone();
    input.evaluation_market.numeric_environment = old_numeric;
    p.output.business_hash = f.request.business_hash_recorded(&old_build).unwrap();
    rehash(&mut p);
    let original = content_hash(&(&f.request, &p.output, &p.rows)).unwrap();
    verify(&f.request, &old_build, &input, None, &p).unwrap();
    assert_eq!(
        original,
        content_hash(&(&f.request, &p.output, &p.rows)).unwrap()
    );
    assert!(f.request.validate().is_err());
    assert!(input.freeze_market.validate().is_err());
    assert!(input.evaluation_market.validate().is_err());
    assert!(project_members(&f.request, &input, || None).is_err());
    assert!(verify(&f.request, env!("DX_BUILD_FINGERPRINT"), &input, None, &p).is_err());
    input.freeze_market.numeric_environment = env!("DX_NUMERIC_ENV").into();
    assert!(verify(&f.request, &old_build, &input, None, &p).is_err());
}

#[test]
fn rewritten_pool_window_confirmation_and_source_references_fail_actual_derivation() {
    let (f, input, original) = fixture(false);
    for change in 0..7 {
        let mut p = PreparedMembers {
            rows: original.rows.clone(),
            output: original.output.clone(),
        };
        match change {
            0 => p.rows.frozen[0].freeze_feature_hash = None,
            1 => p.rows.frozen[0].response_rank = None,
            2 => p
                .output
                .frozen_context
                .window
                .dates
                .pop()
                .map(|_| ())
                .unwrap(),
            3 => {
                p.output.frozen_context.response_references[0].freeze_amount =
                    "10000000000000000.0000000002".into()
            }
            4 => p.rows.members[0].confirmations[0].confirmed_at = f.freeze.as_of,
            5 => p.rows.members[0].strength.own.adjusted_change = Some("0.2".into()),
            _ => p.rows.links[0].security_id = "000002.SZ".into(),
        }
        rehash(&mut p);
        assert!(
            verify(&f.request, env!("DX_BUILD_FINGERPRINT"), &input, None, &p).is_err(),
            "mutation {change}"
        );
    }
}

#[test]
fn missing_late_or_changed_news_facts_cannot_support_original_core_confirmation() {
    for change in 0..3 {
        let (f, mut input, p) = fixture(false);
        match change {
            0 => input.news.clear(),
            1 => input.news.get_mut(&0).unwrap().anchor.published_at = input.evaluation.as_of,
            _ => input.news.get_mut(&0).unwrap().content.facts[0].fact.status = "planned".into(),
        }
        assert!(verify(&f.request, env!("DX_BUILD_FINGERPRINT"), &input, None, &p).is_err());
    }
}

#[test]
fn prior_only_members_retain_original_denominator_and_need_exact_prior_confirmations() {
    let (mut f, input, p) = fixture(true);
    let result = verify(
        &f.request,
        env!("DX_BUILD_FINGERPRINT"),
        &input,
        f.previous.as_ref(),
        &p,
    )
    .unwrap();
    assert_eq!(p.rows.frozen.len(), 2);
    assert_eq!(p.rows.members.len(), 2);
    assert_eq!(p.output.summary.counts.prior_only, 1);
    assert_eq!(result.pools.validation, vec!["000002.SZ"]);
    assert_eq!(result.references.formal.len(), 1);
    assert_eq!(result.references.response_kind, ReferenceKind::Bootstrap);
    assert!(verify(&f.request, env!("DX_BUILD_FINGERPRINT"), &input, None, &p).is_err());
    f.previous.as_mut().unwrap().members[0]
        .confirmations
        .clear();
    assert!(
        verify(
            &f.request,
            env!("DX_BUILD_FINGERPRINT"),
            &input,
            f.previous.as_ref(),
            &p
        )
        .is_err()
    );
}

#[test]
fn full_twenty_session_response_keeps_bootstrap_and_original_confirmation_fingerprint() {
    use crate::domain::{
        member_pools::{ConfirmationBasis, tests::report},
        member_window::tests::residual,
    };
    use chrono::{Datelike, Duration, Weekday};
    let (mut f, news) = with_news(
        Some("000001.SZ、000002.SZ、000003.SZ、000004.SZ今日股价波动。"),
        "行情",
    );
    f.evaluation = report(3, "2026-12-15");
    f.request.evaluation_context.as_of = f.evaluation.as_of;
    f.calendar.to = f.evaluation.session_date.succ_opt().unwrap();
    f.calendar.days = (0..(f.calendar.to - f.calendar.from).num_days())
        .map(|i| {
            let d = f.calendar.from + Duration::days(i);
            (d, !matches!(d.weekday(), Weekday::Sat | Weekday::Sun))
        })
        .collect();
    f.calendar.source_content_hash = content_hash(&f.calendar.days).unwrap();
    let mut evaluation_market = market(&f.evaluation);
    evaluation_market.calendar = f.calendar.clone();
    let pools = f.pools().unwrap();
    assert_eq!(pools.discovery.len(), 4);
    let dates: Vec<_> = f
        .calendar
        .trading_days()
        .unwrap()
        .into_iter()
        .filter(|d| *d > f.freeze.session_date)
        .collect();
    assert_eq!(dates.len(), 20);
    let mut input = MemberInputs {
        source: f.source.clone(),
        evidence_report: f.evidence.clone(),
        freeze: f.freeze.clone(),
        evaluation: f.evaluation.clone(),
        freeze_market: market(&f.freeze),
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
                let mut value =
                    feature(&p.security_id, f.evaluation.session_date, "1000000", "0.01");
                value.residuals = dates
                    .iter()
                    .enumerate()
                    .map(|(i, d)| residual(*d, ((i * 17) % 23) as f64 / 1000. - 0.011))
                    .collect();
                value
            })
            .collect(),
        pools,
    };
    let mut p = project_members(&f.request, &input, || None).unwrap();
    p.rows.links.sort_by(|a, b| a.link_id.cmp(&b.link_id));
    let result = verify(&f.request, env!("DX_BUILD_FINGERPRINT"), &input, None, &p).unwrap();
    assert_eq!(result.window.status, WindowStatus::Ready);
    assert_eq!(result.response.null.completed, 999);
    assert_eq!(result.references.response_kind, ReferenceKind::Bootstrap);
    assert!(
        p.rows
            .members
            .iter()
            .all(|m| m.membership == MemberRole::Responsive)
    );
    assert_eq!(result.response.results.len(), 4);
    // Synthetic recorded identity, not a claim to have executed an old binary.
    f.request.numeric_environment = "b".repeat(64);
    input.freeze_market.numeric_environment = f.request.numeric_environment.clone();
    input.evaluation_market.numeric_environment = f.request.numeric_environment.clone();
    let original_build = "c".repeat(64);
    p.output.business_hash = f.request.business_hash_recorded(&original_build).unwrap();
    let response_hash = content_hash(&result.response).unwrap();
    for member in &mut p.rows.members {
        assert_eq!(member.confirmations.len(), 1);
        let ConfirmationBasis::Responsive {
            validation_hash, ..
        } = &mut member.confirmations[0].basis
        else {
            panic!("responsive proof required")
        };
        *validation_hash =
            content_hash(&(&p.output.business_hash, &response_hash, &member.security_id)).unwrap();
    }
    rehash(&mut p);
    verify(&f.request, &original_build, &input, None, &p).unwrap();
    assert!(project_members(&f.request, &input, || None).is_err());
    if let ConfirmationBasis::Responsive {
        validation_hash, ..
    } = &mut p.rows.members[0].confirmations[0].basis
    {
        *validation_hash = "f".repeat(64);
    }
    rehash(&mut p);
    assert_eq!(
        verify(&f.request, &original_build, &input, None, &p)
            .err()
            .unwrap()
            .field,
        "research_member_confirmation"
    );
}
