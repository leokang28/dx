use super::*;
use crate::domain::{
    explanation_inputs::tests::fixture as explanation_fixture,
    explanation_score::tests::state,
    member_pools::tests::fixture as member_fixture,
    member_reference::{ReferenceKind, ReferenceMember, tests::feature},
    member_result::{MemberCounts, MemberFrozenContext, MemberSummary},
    member_window::{
        align_window,
        tests::{market, residual},
    },
};
pub(crate) fn refresh(input: &mut RoleInputs) {
    for row in &mut input.members {
        row.frozen.freeze_feature_hash = row
            .freeze_feature
            .as_ref()
            .map(content_hash)
            .transpose()
            .unwrap();
        row.frozen.evaluation_feature_hash = row
            .evaluation_feature
            .as_ref()
            .map(content_hash)
            .transpose()
            .unwrap();
    }
    let codes = input
        .members
        .iter()
        .map(|m| m.frozen.security_id.clone())
        .collect::<Vec<_>>();
    let features = input
        .members
        .iter()
        .filter_map(|m| m.evaluation_feature.clone())
        .collect::<Vec<_>>();
    let w = align_window(
        &input.member_request,
        &input.freeze,
        &input.evaluation,
        &input.freeze_market,
        &input.evaluation_market,
        &features,
        &codes,
    )
    .unwrap();
    input.run.frozen_context.window = MemberWindowContext::new(&w).unwrap();
}
pub(crate) fn fixture() -> (RoleRequest, RoleInputs) {
    let f = member_fixture();
    let freeze_market = market(&f.freeze);
    let evaluation_market = market(&f.evaluation);
    let dates = evaluation_market
        .calendar
        .trading_days()
        .unwrap()
        .into_iter()
        .filter(|d| *d > f.freeze.session_date)
        .collect::<Vec<_>>();
    let members = (1..=5)
        .map(|i| {
            let code = format!("{i:06}.SZ");
            let mut freeze = feature(&code, f.freeze.session_date, "10000000.1", "0");
            freeze.residuals = vec![residual(f.freeze.session_date, 0.)];
            let mut evaluation = feature(&code, f.evaluation.session_date, "10000000.1", "0");
            evaluation.residuals = dates.iter().map(|d| residual(*d, 0.001)).collect();
            let mut member = state(&explanation_fixture().0);
            member.security_id = code.clone();
            RoleMemberInput {
                frozen: FrozenSecurity {
                    security_id: code,
                    discovered: true,
                    discovery_link_ids: vec!["a".repeat(64)],
                    prior: None,
                    formal_rank: None,
                    response_rank: Some(i),
                    formal_exclusion: Some("no_prior".into()),
                    bootstrap_exclusion: None,
                    freeze_feature_hash: None,
                    evaluation_feature_hash: None,
                },
                member,
                freeze_feature: Some(freeze),
                evaluation_feature: Some(evaluation),
            }
        })
        .collect::<Vec<_>>();
    let codes = members
        .iter()
        .map(|m| m.frozen.security_id.clone())
        .collect::<Vec<_>>();
    let features = members
        .iter()
        .filter_map(|m| m.evaluation_feature.clone())
        .collect::<Vec<_>>();
    let window = align_window(
        &f.request,
        &f.freeze,
        &f.evaluation,
        &freeze_market,
        &evaluation_market,
        &features,
        &codes,
    )
    .unwrap();
    let frozen_context = MemberFrozenContext {
        origin: f.observations[0].content.origin().clone(),
        evidence_context: f.source.context.clone(),
        freeze_context: crate::domain::daily_report::ReportReadContext {
            as_of: f.freeze.as_of,
            mode: f.freeze.mode,
            input_manifest_id: f.freeze.input_manifest_id,
        },
        evidence_content_hash: "a".repeat(64),
        freeze_report_hash: f.freeze.content_hash.clone(),
        evaluation_report_hash: f.evaluation.content_hash.clone(),
        previous_content_hash: None,
        formal_references: vec![],
        response_kind: ReferenceKind::Bootstrap,
        response_references: members
            .iter()
            .map(|m| ReferenceMember {
                security_id: m.frozen.security_id.clone(),
                freeze_amount: "10000000.1".into(),
                reference: m
                    .freeze_feature
                    .as_ref()
                    .unwrap()
                    .price_context
                    .current
                    .as_ref()
                    .unwrap()
                    .reference
                    .clone(),
            })
            .collect(),
        window: MemberWindowContext::new(&window).unwrap(),
    };
    let null=serde_json::from_value(serde_json::json!({"status":"unavailable","reason":"synthetic","method":"synthetic","requested":999,"completed":0,"seed":20261119,"pair_products":0,"candidate_count":5,"eligible_count":0,"family_hash":"a".repeat(64),"input_hash":"b".repeat(64),"maxima":[],"maxima_hash":"c".repeat(64),"limitations":["synthetic"]})).unwrap();
    let run = MemberRun {
        id: uuid::Uuid::from_u128(90),
        evidence_run_id: f.request.evidence_run_id,
        theme_id: f.request.theme_id.clone(),
        freeze_report_id: f.freeze.id,
        evaluation_report_id: f.evaluation.id,
        previous_member_run_id: None,
        context: f.request.evaluation_context.clone(),
        rule_version: f.request.rules.version.clone(),
        rule_hash: f.request.rules.content_hash().unwrap(),
        expected_observations: 1,
        expected_links: 5,
        expected_members: 5,
        frozen_context,
        prepared_hash: "c".repeat(64),
        sealed: true,
        content_hash: Some("c".repeat(64)),
        summary: Some(MemberSummary {
            counts: MemberCounts::from_rows(
                &members.iter().map(|m| m.member.clone()).collect::<Vec<_>>(),
            ),
            null,
            limitations: vec!["synthetic".into()],
        }),
    };
    let request = RoleRequest {
        member_run_id: run.id,
        context: run.context.clone(),
        rule_version: crate::domain::role_request::ROLE_VERSION.into(),
    };
    let mut input = RoleInputs {
        run,
        member_request: f.request,
        freeze: f.freeze,
        evaluation: f.evaluation,
        freeze_market,
        evaluation_market,
        members,
    };
    refresh(&mut input);
    (request, input)
}
#[test]
fn role_inputs_bind_versions_confirmations_rows_and_scope() {
    let (r, input) = fixture();
    input.validate(&r).unwrap();
    for case in 0..7 {
        let mut bad = input.clone();
        match case {
            0 => bad.run.sealed = false,
            1 => bad.run.evaluation_report_id = uuid::Uuid::new_v4(),
            2 => {
                bad.members[0].member.valid_from =
                    Some(r.context.as_of + chrono::Duration::seconds(1))
            }
            3 => {
                bad.members[0]
                    .evaluation_feature
                    .as_mut()
                    .unwrap()
                    .activity
                    .current_amount = Some("999".into())
            }
            4 => {
                bad.members.pop();
            }
            5 => bad.evaluation_market.return_policy.version = "unknown".into(),
            _ => {
                bad.members[0]
                    .evaluation_feature
                    .as_mut()
                    .unwrap()
                    .residuals[0]
                    .date = input.evaluation.session_date + chrono::Duration::days(1)
            }
        }
        assert!(bad.validate(&r).is_err(), "case {case}");
    }
    let mut reversed = input.clone();
    reversed.members.reverse();
    assert_eq!(
        input.canonical_hash(&r).unwrap(),
        reversed.canonical_hash(&r).unwrap()
    );
    let mut missing = input;
    missing.members[0].evaluation_feature = None;
    refresh(&mut missing);
    assert!(
        !missing.validate(&r).unwrap().series["000001.SZ"]
            .missing_dates
            .is_empty()
    );
}
