//! Synthetic original M2 calculations, never manually asserted independent member flags.
use super::*;
use crate::{
    application::{
        member_inputs::MemberInputs,
        member_runs::{PreparedMembers, project_members},
    },
    domain::{
        member_null::MemberStop,
        member_pools::{PoolInputs, PreviousMembership, tests::Fixture},
        record::Provenance,
        research_capabilities::ResearchCapabilityStatus,
        research_member_independence::tests::{derive, inputs, predecessor},
        research_member_verification::RecordedMemberSources,
        research_request::ResearchResponse,
        time::{Mode, TimeEvidence},
    },
};
use chrono::{DateTime, Duration, Utc};
const FACTS: &str = "000001.SZ签订订单。000002.SZ签订订单。000003.SZ签订订单。000004.SZ签订订单。";
const MENTIONS: &str = "000001.SZ、000002.SZ、000003.SZ、000004.SZ今日股价波动。";
type Inventory = BTreeMap<String, ComparisonSourceReference>;
fn hash(v: &str) -> String {
    content_hash(&v).unwrap()
}
pub(crate) struct Case {
    pub(crate) f: Fixture,
    pub(crate) input: MemberInputs,
    pub(crate) prepared: PreparedMembers,
    pub(crate) run: MemberRun,
}
pub(crate) fn finish(id: u128, f: Fixture, input: MemberInputs, stop: Option<MemberStop>) -> Case {
    let (prepared, _) = derive(&f, &input, stop);
    let run = MemberRun {
        id: Uuid::from_u128(id),
        evidence_run_id: f.request.evidence_run_id,
        theme_id: f.request.theme_id.clone(),
        freeze_report_id: f.request.freeze_report_id,
        evaluation_report_id: f.request.evaluation_report_id,
        previous_member_run_id: f.request.previous_member_run_id,
        context: f.request.evaluation_context.clone(),
        rule_version: f.request.rules.version.clone(),
        rule_hash: f.request.rules.content_hash().unwrap(),
        expected_observations: prepared.rows.observations.len(),
        expected_links: prepared.rows.links.len(),
        expected_members: prepared.rows.members.len(),
        frozen_context: prepared.output.frozen_context.clone(),
        prepared_hash: prepared.output.content_hash.clone(),
        sealed: true,
        content_hash: Some(prepared.output.content_hash.clone()),
        summary: Some(prepared.output.summary.clone()),
    };
    Case {
        f,
        input,
        prepared,
        run,
    }
}
pub(crate) fn case(
    id: u128,
    body: &str,
    freeze: &str,
    evaluation: &str,
    prior: Option<PreviousMembership>,
) -> Case {
    let (f, input) = inputs(id, body, freeze, evaluation, prior);
    finish(id, f, input, None)
}
pub(crate) fn verify(
    c: &Case,
    previous: Option<&ComparisonMemberProof>,
) -> Result<ComparisonMemberProof> {
    verify_with_build(c, previous, env!("DX_BUILD_FINGERPRINT"))
}
fn verify_with_build(
    c: &Case,
    previous: Option<&ComparisonMemberProof>,
    build: &str,
) -> Result<ComparisonMemberProof> {
    verify_member_feature_source(
        ComparisonMemberVerification {
            run: &c.run,
            request: &c.f.request,
            recorded_build: build,
            rows: &c.prepared.rows,
            output: &c.prepared.output,
            previous,
            sources: RecordedMemberSources {
                pool: PoolInputs {
                    evidence_run: &c.input.source,
                    evidence_report: &c.input.evidence_report,
                    observations: &c.input.observations,
                    links: &c.input.links,
                    freeze_report: &c.input.freeze,
                    evaluation_report: &c.input.evaluation,
                    freeze_calendar: &c.input.freeze_market.calendar,
                    previous: c.f.previous.as_ref(),
                },
                freeze_market: &c.input.freeze_market,
                evaluation_market: &c.input.evaluation_market,
                freeze_features: &c.input.freeze_features,
                evaluation_features: &c.input.evaluation_features,
                news: &c.input.news,
                business: &c.input.business,
            },
        },
        &ComparisonRules::baseline(),
    )
}
pub(crate) fn matrix(days: &[(DateTime<Utc>, bool)]) -> ResearchCapabilities {
    let sources = days
        .iter()
        .map(|(at, has)| ResearchCapabilityDay {
            source_day_hash: content_hash(&("synthetic", at)).unwrap(),
            as_of: *at,
            mode: Mode::Exploratory,
            provenance: Provenance::Synthetic,
            families: ResearchFeatureFamily::ALL
                .into_iter()
                .map(|f| {
                    (
                        f,
                        if f == ResearchFeatureFamily::ValidatedMembers && !has {
                            ResearchCapabilityEvidence::Missing {
                                reason: "synthetic_unavailable".into(),
                            }
                        } else {
                            ResearchCapabilityEvidence::Available {
                                source_ref_hash: content_hash(&(at, f)).unwrap(),
                                rule_hash: hash("synthetic-rule"),
                                known_at: TimeEvidence::Unverified {
                                    at: *at,
                                    reason: "synthetic".into(),
                                },
                                received_at: *at + Duration::days(30),
                                limitations: vec![],
                            }
                        },
                    )
                })
                .collect(),
        })
        .collect();
    derive_capabilities(
        sources,
        &ResearchResponse::Continuous {},
        "0123456789abcdef",
        &ResearchRules::baseline(),
    )
    .unwrap()
}
fn schema(c: &Case, has: bool) -> ComparisonMemberSchema {
    member_feature_schema(
        &matrix(&[(c.run.context.as_of, has)]),
        &ComparisonRules::baseline(),
    )
    .unwrap()
}
pub(crate) fn context(c: &Case) -> ComparisonFeatureContext {
    ComparisonFeatureContext {
        trigger_at: c.run.context.as_of,
        mode: Mode::Exploratory,
        provenance: Provenance::Synthetic,
    }
}
pub(crate) fn observation(c: &Case) -> EpisodeObservation {
    EpisodeObservation::new(
        c.run.frozen_context.origin.clone(),
        vec![hash("synthetic-original-candidate-observation")],
        vec!["TEST.000001.SZ".into()],
        0,
        Provenance::Synthetic,
    )
    .unwrap()
}
pub(crate) fn reference(c: &Case, proof: &ComparisonMemberProof) -> (String, Inventory) {
    let r = ComparisonSourceReference {
        family: ResearchFeatureFamily::ValidatedMembers,
        source_key: format!("synthetic-original-members:{}", c.run.id),
        root_hash: c.run.prepared_hash.clone(),
        content_hash: proof.material_hash().into(),
        source_as_of: c.run.context.as_of,
        known_at: TimeEvidence::Unverified {
            at: c.run.context.as_of,
            reason: "synthetic_derived".into(),
        },
        received_at: c.run.context.as_of + Duration::days(30),
        provenance: Provenance::Synthetic,
    };
    let id = r.fingerprint().unwrap();
    (id.clone(), BTreeMap::from([(id, r)]))
}
fn compute(
    c: &Case,
    proof: &ComparisonMemberProof,
    schema: &ComparisonMemberSchema,
) -> ComparisonMemberFeatures {
    let (source, inventory) = reference(c, proof);
    member_features(
        schema,
        ComparisonMemberInput {
            context: &context(c),
            observation: &observation(c),
            selected: Some(ComparisonMemberSelection {
                run: &c.run,
                proof,
                source: &source,
            }),
        },
        &inventory,
        &ComparisonRules::baseline(),
    )
    .unwrap()
}
fn observed(out: &ComparisonMemberFeatures, expected: &str) {
    assert_eq!(
        out.cells[0].value,
        ComparisonFeatureValue::Observed {
            value: expected.into()
        }
    );
}
fn missing(out: &ComparisonMemberFeatures, reason: &str) {
    assert_eq!(
        out.cells[0].value,
        ComparisonFeatureValue::Missing {
            reason: reason.into()
        }
    );
}

#[test]
fn comparison_b6_members_schema_uses_full_original_matrix_and_fixed_optional_columns() {
    let at: DateTime<Utc> = "2026-11-30T08:00:00Z".parse().unwrap();
    for availability in [[false, false], [true, false], [false, true], [true, true]] {
        let original = matrix(&[
            (at, availability[0]),
            (at + Duration::days(1), availability[1]),
        ]);
        let s = member_feature_schema(&original, &ComparisonRules::baseline()).unwrap();
        assert_eq!(
            s.definitions().len(),
            usize::from(availability.iter().any(|v| *v))
        );
        assert_eq!(s.original_b6(), &original.baselines[&ResearchBaseline::B6]);
        assert_eq!(
            s.original_b6().status,
            if availability == [true, true] {
                ResearchCapabilityStatus::Supported
            } else {
                ResearchCapabilityStatus::Degraded
            }
        );
        let again = member_feature_schema(&original, &ComparisonRules::baseline()).unwrap();
        assert_eq!(s.content_hash(), again.content_hash());
    }
    let original = matrix(&[(at, true)]);
    for change in 0..4 {
        let mut wrong = original.clone();
        match change {
            0 => wrong
                .baselines
                .get_mut(&ResearchBaseline::B6)
                .unwrap()
                .actual_feature_families
                .clear(),
            1 => wrong.sources[0]
                .families
                .insert(
                    ResearchFeatureFamily::ValidatedMembers,
                    ResearchCapabilityEvidence::Missing {
                        reason: "changed".into(),
                    },
                )
                .map(|_| ())
                .unwrap(),
            2 => wrong.content_hash = hash("wrong-root"),
            _ => wrong.sources.push(wrong.sources[0].clone()),
        }
        assert!(member_feature_schema(&wrong, &ComparisonRules::baseline()).is_err());
    }
}

#[test]
fn comparison_b6_members_complete_core_pool_uses_all_original_members_and_is_repeatable() {
    let c = case(1000, FACTS, "2026-11-17", "2026-11-30", None);
    let before = content_hash(&(&c.run, &c.prepared.rows, &c.prepared.output)).unwrap();
    let proof = verify(&c, None).unwrap();
    let schema = schema(&c, true);
    let out = compute(&c, &proof, &schema);
    observed(&out, "1");
    assert_eq!(out.counts.original_pool, 4);
    assert_eq!(out.counts.independently_confirmed, 4);
    assert_eq!(out.counts.response_unknown, 4);
    assert_eq!(
        out.original_observation_members, 1,
        "candidate mapping is not the validation denominator"
    );
    assert_eq!(
        out.coverage,
        ComparisonFeatureCoverage {
            covered: 4,
            expected: Some(4)
        }
    );
    assert_eq!(out.content_hash, compute(&c, &proof, &schema).content_hash);
    assert_eq!(
        before,
        content_hash(&(&c.run, &c.prepared.rows, &c.prepared.output)).unwrap()
    );
}

#[test]
fn comparison_b6_members_partial_core_does_not_renormalize_away_unknown_members() {
    let c = case(
        1100,
        "000001.SZ签订订单。000002.SZ拟签订订单。000003.SZ拟签订订单。000004.SZ拟签订订单。",
        "2026-11-17",
        "2026-11-30",
        None,
    );
    let proof = verify(&c, None).unwrap();
    let out = compute(&c, &proof, &schema(&c, true));
    missing(&out, "original_member_independence_incomplete");
    assert_eq!(out.counts.original_pool, 4);
    assert_eq!(out.counts.independently_confirmed, 1);
    assert_eq!(out.counts.unknown, 3);
    assert_eq!(
        out.coverage,
        ComparisonFeatureCoverage {
            covered: 1,
            expected: Some(4)
        }
    );
}

#[test]
fn comparison_b6_members_bootstrap_and_inherited_bootstrap_never_become_independent() {
    let first = case(1200, MENTIONS, "2026-11-17", "2026-12-15", None);
    let proof = verify(&first, None).unwrap();
    let later = case(
        1300,
        MENTIONS,
        "2026-12-16",
        "2027-01-13",
        Some(predecessor(first.run.id, &first.f, &first.prepared)),
    );
    let later_proof = verify(&later, Some(&proof)).unwrap();
    for (c, p) in [(&first, &proof), (&later, &later_proof)] {
        assert_eq!(c.prepared.output.summary.counts.responsive, 4);
        let s = member_feature_schema(
            &matrix(&[
                (c.run.context.as_of, false),
                (c.run.context.as_of + Duration::days(1), true),
            ]),
            &ComparisonRules::baseline(),
        )
        .unwrap();
        let out = compute(c, p, &s);
        missing(&out, "original_member_capability_unavailable");
        assert_eq!(out.counts.unknown, 4);
        assert_eq!(out.counts.independently_confirmed, 0);
        assert_eq!(out.counts.response_unknown, 4);
        assert!(compute(c, p, &schema(c, false)).cells.is_empty());
    }
}

fn parent() -> (Case, ComparisonMemberProof) {
    let c = case(1400, FACTS, "2026-11-17", "2026-11-30", None);
    let proof = verify(&c, None).unwrap();
    (c, proof)
}
#[test]
fn comparison_b6_members_independent_response_uses_actual_earlier_confirmations() {
    let (first, proof) = parent();
    let c = case(
        1500,
        FACTS,
        "2026-12-01",
        "2026-12-29",
        Some(predecessor(first.run.id, &first.f, &first.prepared)),
    );
    let next = verify(&c, Some(&proof)).unwrap();
    assert_eq!(c.prepared.output.summary.counts.current_core_qualified, 0);
    let out = compute(&c, &next, &schema(&c, true));
    observed(&out, "1");
    assert_eq!(out.counts.response_passed, 4);
    assert_eq!(out.counts.response_unknown, 0);
}

#[test]
fn comparison_b6_members_complete_zero_is_observed_but_cancelled_control_stays_unknown() {
    let (first, proof) = parent();
    let (f, mut input) = inputs(
        1600,
        FACTS,
        "2026-12-01",
        "2026-12-29",
        Some(predecessor(first.run.id, &first.f, &first.prepared)),
    );
    for (i, row) in input.evaluation_features.iter_mut().enumerate() {
        if i % 2 == 1 {
            for point in &mut row.residuals {
                let value = -n::number(point.residual.as_ref().unwrap()).unwrap();
                point.residual = Some(n::store(value));
            }
        }
    }
    let mut c = finish(1600, f, input, None);
    let zero = verify(&c, Some(&proof)).unwrap();
    let out = compute(&c, &zero, &schema(&c, true));
    observed(&out, "0");
    assert_eq!(out.counts.independently_failed, 4);
    assert_eq!(out.counts.response_failed, 4);
    let prepared = project_members(&c.f.request, &c.input, || Some(MemberStop::Cancelled)).unwrap();
    // Rebuild a different original terminal computation, retaining the same original inputs.
    c = finish(1601, c.f, c.input, Some(MemberStop::Cancelled));
    assert_eq!(prepared.output.content_hash, c.prepared.output.content_hash);
    let partial = verify(&c, Some(&proof)).unwrap();
    let s = member_feature_schema(
        &matrix(&[
            (c.run.context.as_of, false),
            (c.run.context.as_of + Duration::days(1), true),
        ]),
        &ComparisonRules::baseline(),
    )
    .unwrap();
    let out = compute(&c, &partial, &s);
    missing(&out, "original_member_capability_unavailable");
    assert_eq!(out.counts.unknown, 4);
    assert_eq!(out.counts.response_unknown, 4);
}

#[test]
fn comparison_b6_members_actual_parent_body_and_proof_are_both_required() {
    let (first, proof) = parent();
    let mut c = case(
        1700,
        FACTS,
        "2026-12-01",
        "2026-12-29",
        Some(predecessor(first.run.id, &first.f, &first.prepared)),
    );
    assert!(verify(&c, None).is_err());
    let actual = c.f.previous.clone().unwrap();
    for change in 0..4 {
        let p = c.f.previous.as_mut().unwrap();
        *p = actual.clone();
        match change {
            0 => p.members.pop().map(|_| ()).unwrap(),
            1 => p.members[0].confirmations.clear(),
            2 => p.as_of += Duration::seconds(1),
            _ => p.sealed = false,
        }
        assert!(verify(&c, Some(&proof)).is_err(), "parent case {change}");
    }
    c.f.previous = Some(actual);
    verify(&c, Some(&proof)).unwrap();
}

#[test]
fn comparison_b6_members_complete_original_rows_and_header_cannot_be_replaced() {
    let mut c = case(1800, FACTS, "2026-11-17", "2026-11-30", None);
    let rows = c.prepared.rows.clone();
    let run = c.run.clone();
    for change in 0..8 {
        c.prepared.rows = rows.clone();
        c.run = run.clone();
        match change {
            0 => c.prepared.rows.members.pop().map(|_| ()).unwrap(),
            1 => c.prepared.rows.frozen.pop().map(|_| ()).unwrap(),
            2 => c.prepared.rows.members.swap(0, 1),
            3 => c.prepared.rows.members[0].confirmations.clear(),
            4 => c.run.expected_members -= 1,
            5 => c.run.previous_member_run_id = Some(Uuid::from_u128(9)),
            6 => c.run.sealed = false,
            _ => c.run.frozen_context.window.calendar_hash = hash("wrong-calendar"),
        }
        assert!(verify(&c, None).is_err(), "case {change}");
    }
    c.prepared.rows = rows;
    c.run = run;
    verify(&c, None).unwrap();
}

#[test]
fn comparison_b6_members_mutated_actual_news_and_market_input_fail_original_derivation() {
    let mut c = case(1900, FACTS, "2026-11-17", "2026-11-30", None);
    let features = c.input.freeze_features.clone();
    c.input.freeze_features[0].candidate = !c.input.freeze_features[0].candidate;
    assert!(verify(&c, None).is_err());
    c.input.freeze_features = features;
    c.input.news.clear();
    assert!(verify(&c, None).is_err());
}

#[test]
fn comparison_b6_members_future_trigger_foreign_origin_and_reference_binding_are_rejected() {
    let c = case(2000, FACTS, "2026-11-17", "2026-11-30", None);
    let proof = verify(&c, None).unwrap();
    let s = member_feature_schema(
        &matrix(&[
            (c.run.context.as_of - Duration::days(1), true),
            (c.run.context.as_of, true),
        ]),
        &ComparisonRules::baseline(),
    )
    .unwrap();
    let (source, inv) = reference(&c, &proof);
    for change in 0..8 {
        let mut ctx = context(&c);
        let mut o = observation(&c);
        let mut inv = inv.clone();
        let mut r = inv.remove(&source).unwrap();
        let mut run = c.run.clone();
        match change {
            0 => ctx.trigger_at -= Duration::days(1),
            1 => {
                o.origin = crate::domain::theme_evidence::ThemeOrigin::NewsEvent {
                    event_id: hash("other"),
                };
            }
            2 => r.root_hash = hash("wrong-root"),
            3 => r.content_hash = hash("wrong-material"),
            4 => r.family = ResearchFeatureFamily::States,
            5 => {
                r.known_at = TimeEvidence::Unverified {
                    at: ctx.trigger_at - Duration::seconds(1),
                    reason: "wrong".into(),
                }
            }
            6 => run.expected_members -= 1,
            _ => {
                r.known_at = TimeEvidence::Unverified {
                    at: ctx.trigger_at + Duration::seconds(1),
                    reason: "future".into(),
                }
            }
        }
        let id = r.fingerprint().unwrap();
        inv.insert(id.clone(), r);
        assert!(
            member_features(
                &s,
                ComparisonMemberInput {
                    context: &ctx,
                    observation: &o,
                    selected: Some(ComparisonMemberSelection {
                        run: &run,
                        proof: &proof,
                        source: &id
                    })
                },
                &inv,
                &ComparisonRules::baseline()
            )
            .is_err(),
            "case {change}"
        );
    }
}

#[test]
fn comparison_b6_members_unknown_source_clock_and_absent_selection_do_not_become_zero() {
    let c = case(2100, FACTS, "2026-11-17", "2026-11-30", None);
    let proof = verify(&c, None).unwrap();
    let s = schema(&c, true);
    let (source, mut inv) = reference(&c, &proof);
    let mut r = inv.remove(&source).unwrap();
    r.known_at = TimeEvidence::Missing {
        reason: "no-derived-clock".into(),
    };
    let id = r.fingerprint().unwrap();
    inv.insert(id.clone(), r);
    let out = member_features(
        &s,
        ComparisonMemberInput {
            context: &context(&c),
            observation: &observation(&c),
            selected: Some(ComparisonMemberSelection {
                run: &c.run,
                proof: &proof,
                source: &id,
            }),
        },
        &inv,
        &ComparisonRules::baseline(),
    )
    .unwrap();
    missing(&out, "member_source_time_unknown");
    assert_eq!(out.counts.independently_confirmed, 4);
    let out = member_features(
        &s,
        ComparisonMemberInput {
            context: &context(&c),
            observation: &observation(&c),
            selected: None,
        },
        &BTreeMap::new(),
        &ComparisonRules::baseline(),
    )
    .unwrap();
    missing(&out, "no_selected_member_validation_run");
    assert_eq!(out.coverage.expected, None);
    let out = member_features(
        &schema(&c, false),
        ComparisonMemberInput {
            context: &context(&c),
            observation: &observation(&c),
            selected: None,
        },
        &BTreeMap::new(),
        &ComparisonRules::baseline(),
    )
    .unwrap();
    assert!(out.cells.is_empty());
}

#[test]
fn comparison_b6_members_optional_selection_never_grants_missing_state_capability() {
    let c = case(2200, FACTS, "2026-11-17", "2026-11-30", None);
    let mut original = matrix(&[(c.run.context.as_of, true)]);
    original.sources[0].families.insert(
        ResearchFeatureFamily::States,
        ResearchCapabilityEvidence::Missing {
            reason: "synthetic-no-independent-state".into(),
        },
    );
    original = derive_capabilities(
        original.sources,
        &original.response,
        &original.random_seed,
        &ResearchRules::baseline(),
    )
    .unwrap();
    let s = member_feature_schema(&original, &ComparisonRules::baseline()).unwrap();
    assert_eq!(s.definitions().len(), 1);
    assert_eq!(
        s.original_b6().status,
        ResearchCapabilityStatus::Unsupported
    );
    let proof = verify(&c, None).unwrap();
    observed(&compute(&c, &proof, &s), "1");
    let absent = schema(&c, false);
    assert!(
        member_features(
            &absent,
            ComparisonMemberInput {
                context: &context(&c),
                observation: &observation(&c),
                selected: Some(ComparisonMemberSelection {
                    run: &c.run,
                    proof: &proof,
                    source: &reference(&c, &proof).0
                })
            },
            &reference(&c, &proof).1,
            &ComparisonRules::baseline()
        )
        .is_err(),
        "original missing capability cannot hide proven members"
    );
}

#[test]
fn comparison_b6_members_prior_only_rows_remain_in_full_pool_denominator() {
    let (first, proof) = parent();
    let (mut f, mut input) =
        crate::domain::research_member_independence::tests::inputs_with_discovery(
            2300,
            "000001.SZ签订订单。000002.SZ签订订单。000003.SZ签订订单。",
            "2026-12-01",
            "2026-12-01",
            None,
        );
    // Explicit synthetic M1 canonical-event selection for an article with three members.
    // A different origin must not borrow the first event's independently confirmed pool.
    let origin = first.run.frozen_context.origin.clone();
    let crate::domain::theme_evidence::ThemeOrigin::NewsEvent { event_id } = &origin else {
        unreachable!()
    };
    for candidate in input.news.values_mut() {
        candidate.event_id = event_id.clone();
    }
    assert_eq!(f.observations.len(), 1);
    let mut content = f.observations[0].content.clone();
    if let crate::domain::theme_result::ThemeObservation::News { observation, .. } = &mut content {
        observation.origin = origin.clone();
    }
    let observation = crate::domain::theme_result::ThemeObservationRow::new(content).unwrap();
    f.links = f
        .links
        .iter()
        .map(|row| {
            let mut evidence = row.evidence.clone();
            evidence.origin = origin.clone();
            crate::domain::theme_result::ThemeLinkRow::new(&observation, evidence).unwrap()
        })
        .collect();
    f.observations = vec![observation];
    f.request.theme_id = origin.theme_id().unwrap();
    f.request.previous_member_run_id = Some(first.run.id);
    f.previous = Some(predecessor(first.run.id, &first.f, &first.prepared));
    input.observations = f.observations.clone();
    input.links = f.links.clone();
    input.pools = f.pools().unwrap();
    let c = finish(2300, f, input, None);
    assert_eq!(c.prepared.output.summary.counts.discovery, 3);
    assert_eq!(c.prepared.output.summary.counts.prior_only, 1);
    let next = verify(&c, Some(&proof)).unwrap();
    let out = compute(&c, &next, &schema(&c, true));
    observed(&out, "1");
    assert_eq!(out.counts.original_pool, 4);
    assert_eq!(out.counts.independently_confirmed, 4);
    assert_eq!(out.selected.unwrap().original_summary.counts.prior_only, 1);
}

#[test]
fn comparison_b6_members_complete_empty_original_pool_does_not_grant_zero_fraction() {
    let (f, input) = crate::domain::research_member_independence::tests::inputs_with_discovery(
        2400,
        "行业会议讨论经营情况。",
        "2026-11-17",
        "2026-11-30",
        None,
    );
    let c = finish(2400, f, input, None);
    let proof = verify(&c, None).unwrap();
    let out = compute(&c, &proof, &schema(&c, true));
    missing(&out, "original_member_pool_empty");
    assert_eq!(out.counts.original_pool, 0);
    assert_eq!(
        out.coverage,
        ComparisonFeatureCoverage {
            covered: 0,
            expected: Some(0)
        }
    );
    assert!(out.selected.is_some());
}

#[test]
fn comparison_b6_members_fraction_keeps_complete_independent_failures_in_denominator() {
    let (first, proof) = parent();
    let (f, mut input) = inputs(
        2500,
        FACTS,
        "2026-12-01",
        "2026-12-29",
        Some(predecessor(first.run.id, &first.f, &first.prepared)),
    );
    for point in &mut input.evaluation_features[3].residuals {
        point.residual = Some(n::store(
            -n::number(point.residual.as_ref().unwrap()).unwrap(),
        ));
    }
    let c = finish(2500, f, input, None);
    let next = verify(&c, Some(&proof)).unwrap();
    let out = compute(&c, &next, &schema(&c, true));
    observed(&out, "0.75");
    assert_eq!(out.counts.independently_confirmed, 3);
    assert_eq!(out.counts.independently_failed, 1);
    assert_eq!(
        out.coverage,
        ComparisonFeatureCoverage {
            covered: 4,
            expected: Some(4)
        }
    );
}

// Deliberately rebuild the complete original manifest, to test semantics beyond hash equality.
fn rehash(c: &mut Case) {
    let out = &mut c.prepared.output;
    out.member_hashes = c
        .prepared
        .rows
        .members
        .iter()
        .map(|m| (m.security_id.clone(), content_hash(m).unwrap()))
        .collect();
    out.content_hash = content_hash(&(
        "m2-member-output-v1",
        &out.business_hash,
        &out.observation_hashes,
        &out.link_hashes,
        &out.pool_hashes,
        &out.member_hashes,
        &out.frozen_context,
        &out.summary,
    ))
    .unwrap();
    c.run.prepared_hash = out.content_hash.clone();
    c.run.content_hash = Some(out.content_hash.clone());
}
#[test]
fn comparison_b6_members_original_build_is_preserved_instead_of_replaced_by_current_build() {
    let mut c = case(2600, FACTS, "2026-11-17", "2026-11-30", None);
    let build = hash("synthetic-previous-build");
    c.prepared.output.business_hash = c.f.request.business_hash_recorded(&build).unwrap();
    rehash(&mut c);
    assert!(verify(&c, None).is_err());
    let proof = verify_with_build(&c, None, &build).unwrap();
    observed(&compute(&c, &proof, &schema(&c, true)), "1");
}
#[test]
fn comparison_b6_members_rehashed_confirmation_cannot_be_backfilled_to_an_earlier_time() {
    let mut c = case(2700, FACTS, "2026-11-17", "2026-11-30", None);
    c.prepared.rows.members[0].confirmations[0].confirmed_at -= Duration::days(1);
    c.prepared.rows.members[0].valid_from = c.prepared.rows.members[0]
        .confirmations
        .first()
        .map(|p| p.confirmed_at);
    rehash(&mut c);
    c.prepared.output.validate().unwrap();
    assert!(verify(&c, None).is_err());
}

#[test]
fn comparison_b6_members_source_receipt_cannot_precede_supplied_original_evidence() {
    let c = case(2800, FACTS, "2026-11-17", "2026-11-30", None);
    let proof = verify(&c, None).unwrap();
    let s = schema(&c, true);
    let (source, mut inv) = reference(&c, &proof);
    let mut r = inv.remove(&source).unwrap();
    r.received_at = c
        .input
        .news
        .values()
        .map(|n| n.anchor.first_read_at)
        .max()
        .unwrap()
        - Duration::microseconds(1);
    let id = r.fingerprint().unwrap();
    inv.insert(id.clone(), r);
    assert!(
        member_features(
            &s,
            ComparisonMemberInput {
                context: &context(&c),
                observation: &observation(&c),
                selected: Some(ComparisonMemberSelection {
                    run: &c.run,
                    proof: &proof,
                    source: &id
                })
            },
            &inv,
            &ComparisonRules::baseline()
        )
        .is_err()
    );
}
