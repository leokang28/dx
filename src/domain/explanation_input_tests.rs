use super::*;
pub(crate) fn fixture() -> (ExplanationRequest, ExplanationInputs) {
    let f = crate::domain::member_pools::tests::fixture();
    let request = ExplanationRequest {
        report_id: f.evaluation.id,
        context: f.request.evaluation_context,
        security_id: "000001.SZ".into(),
        evidence_run_ids: vec![f.source.id],
        member_run_ids: vec![],
        rule_version: ExplanationRules::baseline().version,
    };
    let discovery = BTreeMap::from([(
        f.links[0].theme_id.clone(),
        BTreeSet::from([request.security_id.clone()]),
    )]);
    let input = ExplanationInputs {
        report: f.evaluation,
        feature: None,
        sources: vec![ExplanationSource {
            run: f.source,
            links: f.links,
            observations: f.observations,
            discovery,
        }],
        members: vec![],
    };
    (request, input)
}
pub(crate) fn member(request: &ExplanationRequest, input: &ExplanationInputs) -> ExplanationMember {
    ExplanationMember {
        run_id: Uuid::from_u128(40),
        evidence_run_id: input.sources[0].run.id,
        theme_id: input.sources[0].observations[0].theme_id.clone(),
        evaluation_report_id: request.report_id,
        context: request.context.clone(),
        sealed: true,
        content_hash: Some("c".repeat(64)),
        rule_version: "m2-member-v1".into(),
        rule_hash: crate::domain::member_rules::MemberRules::baseline()
            .content_hash()
            .unwrap(),
        member: None,
    }
}
#[test]
fn sealed_contexts_reject_future_sources_foreign_and_ambiguous_member_versions() {
    let (mut r, mut input) = fixture();
    input.validate(&r).unwrap();
    input.members.push(member(&r, &input));
    r.member_run_ids.push(input.members[0].run_id);
    input.validate(&r).unwrap();
    for case in 0..9 {
        let mut bad = input.clone();
        match case {
            0 => bad.sources[0].run.sealed = false,
            1 => bad.sources[0].run.context.as_of = r.context.as_of + chrono::Duration::days(1),
            2 => bad.report.id = Uuid::new_v4(),
            3 => bad.members[0].sealed = false,
            4 => bad.members[0].evaluation_report_id = Uuid::new_v4(),
            5 => bad.members[0].context.as_of -= chrono::Duration::days(1),
            6 => bad.members[0].evidence_run_id = Uuid::new_v4(),
            7 => bad.sources[0].discovery.clear(),
            _ => bad.sources[0].links[0].evidence.security_id = "000002.SZ".into(),
        };
        assert!(bad.validate(&r).is_err(), "case {case}");
    }
    let mut ambiguous = input.clone();
    let mut source = ambiguous.sources[0].clone();
    source.run.id = Uuid::from_u128(50);
    r.evidence_run_ids.push(source.run.id);
    ambiguous.sources.push(source);
    assert!(ambiguous.validate(&r).is_err());
}
#[test]
fn only_sealed_selected_rows_participate_and_canonical_order_is_stable() {
    let (r, mut input) = fixture();
    let original = input.canonical_hash(&r).unwrap();
    input.sources[0].links.reverse();
    input.sources[0].observations.reverse();
    assert_eq!(original, input.canonical_hash(&r).unwrap());
    input.sources[0].links.clear();
    input.sources[0].observations.clear();
    input.sources[0].discovery.clear();
    input.validate(&r).unwrap();
    assert_ne!(original, input.canonical_hash(&r).unwrap());
}
