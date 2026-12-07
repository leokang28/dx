//! Synthetic original member and state computations; no asserted independent state flags.
//! M2 emits original exchange identifiers; this integration fixture uses the Source namespace
//! contract with explicitly synthetic intent/source/material markers, never a real-source claim.
use super::*;
use crate::{
    application::{
        research_market_report::ResearchMarketReport, research_members::ResearchMemberRun,
        research_state_episodes::ResearchStateEpisodeSource, research_states::ResearchStateRun,
        state_inputs::PreparedStateInput,
    },
    domain::{
        comparison_member_features::tests as member,
        episode_contract::{
            EpisodeContext, EpisodeMatchEvidence, EpisodeObservation, EpisodeParent,
            EpisodeTransition,
        },
        episode_inputs::{EpisodeCoverage, EpisodeCoverageStatus},
        member_window::tests::residual,
        record::Provenance,
        research_member_independence::tests::inputs,
        state_inputs::{StateDailyInput, StateInputs},
        state_projection::{merge_calendars, project_confirmed, project_market_feature},
        state_request::{StateRunRequest, StateSourceRequest},
        state_rules::{StateMetric, StateRules},
        state_tracking::{StateStatus, track_states},
        time::{Mode, TimeEvidence},
    },
};
use chrono::Duration;
const FACTS: &str = "000001.SZ签订订单。000002.SZ签订订单。000003.SZ签订订单。000004.SZ签订订单。";

#[path = "comparison_state_episode_reuse_tests.rs"]
mod episode_reuse_tests;
#[path = "comparison_b6_state_fit_tests.rs"]
mod fit_tests;
fn hash(s: &str) -> String {
    content_hash(&s).unwrap()
}
struct Case {
    state: ResearchStateRun,
    reports: BTreeMap<Uuid, ResearchMarketReport>,
    receipts: BTreeMap<Uuid, crate::application::research_state_evidence::ResearchStateReceipt>,
    episodes: BTreeMap<Uuid, ResearchStateEpisodeSource>,
    members: BTreeMap<Uuid, ResearchMemberRun>,
    proofs: BTreeMap<Uuid, crate::domain::comparison_member_features::ComparisonMemberProof>,
    candidate: EpisodeSnapshot,
}
fn record(c: &member::Case) -> ResearchMemberRun {
    ResearchMemberRun {
        run: c.run.clone(),
        request: c.f.request.clone(),
        business_hash: c.prepared.output.business_hash.clone(),
        build_fingerprint: env!("DX_BUILD_FINGERPRINT").into(),
        rows: c.prepared.rows.clone(),
    }
}
fn case(current: bool, prior: bool) -> Case {
    case_with_dates(
        current,
        prior,
        FACTS,
        "2026-11-18",
        ["2026-11-19", "2026-11-20", "2026-11-23"],
    )
}
fn case_with_dates(
    current: bool,
    prior: bool,
    body: &str,
    prior_date: &str,
    dates: [&str; 3],
) -> Case {
    let first = member::case(7100, body, "2026-11-17", prior_date, None);
    let mut members = BTreeMap::new();
    let mut proofs = BTreeMap::new();
    if prior {
        proofs.insert(first.run.id, member::verify(&first, None).unwrap());
        members.insert(first.run.id, record(&first));
    }
    let mut reports = BTreeMap::new();
    let mut episodes = BTreeMap::new();
    let mut source_requests = Vec::new();
    let mut previous: Option<EpisodeSnapshot> = None;
    let mut previous_episode = None;
    let mut previous_root = None;
    for (i, date) in dates.into_iter().enumerate() {
        let id = 7200 + 100 * i as u128;
        let (f, mut input) = inputs(id, body, "2026-11-17", date, None);
        for (j, row) in input.evaluation_features.iter_mut().enumerate() {
            row.activity.status = "normal".into();
            row.activity.current_amount = Some(((j + 1) * 100).to_string());
            row.activity.median_amount = Some("100".into());
            row.activity.ratio = Some((j + 1).to_string());
            let mut point = residual(row.session_date, 0.0);
            point.residual = Some(["0.01", "0.02", "-0.01", "0"][j].into());
            point.z = Some(if j % 2 == 0 { "3" } else { "0" }.into());
            row.residuals = vec![point];
            row.price_context.current.as_mut().unwrap().raw_close = if i == 0 {
                "10"
            } else {
                ["11", "12", "9", "10"][j]
            }
            .into();
        }
        let m = member::finish(id, f, input, None);
        let report = ResearchMarketReport {
            report: m.input.evaluation.clone(),
            market_request: m.input.evaluation_market.clone(),
            market_material_hash: hash(&format!("synthetic-market-{i}")),
            latest_received_at: m.run.context.as_of + Duration::days(30),
            complete_market_scope: true,
            feature_hashes: m
                .input
                .evaluation_features
                .iter()
                .map(|f| (f.security_id.clone(), content_hash(f).unwrap()))
                .collect(),
            selected_securities: m
                .input
                .evaluation_features
                .iter()
                .map(|f| f.security_id.clone())
                .collect(),
            missing_securities: vec![],
            features: m.input.evaluation_features.clone(),
        };
        let ec = EpisodeContext {
            chain_id: hash("synthetic-state-chain"),
            previous_run_hash: previous_root.clone(),
            source_run_id: m.run.evidence_run_id,
            source_hash: hash(&format!("synthetic-episode-source-{i}")),
            input_manifest_id: report.report.input_manifest_id,
            as_of: report.report.as_of,
            mode: Mode::Exploratory,
            session_date: report.report.session_date,
            sequence: i as u32,
            policy_hash: hash("synthetic-episode-policy"),
            build_fingerprint: env!("DX_BUILD_FINGERPRINT").into(),
        };
        // The candidate maps one security; the independent state pool still contains all four.
        let observation = EpisodeObservation::new(
            m.run.frozen_context.origin.clone(),
            vec![hash(&format!("synthetic-observation-{i}"))],
            vec!["000001.SZ".into()],
            0,
            Provenance::Source,
        )
        .unwrap();
        let parents = previous
            .as_ref()
            .map(|p| {
                vec![EpisodeParent {
                    episode_id: p.episode_id.clone(),
                    snapshot_id: p.snapshot_id.clone(),
                    evidence: EpisodeMatchEvidence {
                        common_members: 1,
                        union_members: 1,
                        same_origin: true,
                        event_relation_ids: vec![],
                    },
                }]
            })
            .unwrap_or_default();
        let snapshot = EpisodeSnapshot::new(
            ec.clone(),
            observation,
            if previous.is_some() {
                EpisodeTransition::Continued
            } else {
                EpisodeTransition::Started
            },
            parents,
            &EpisodeRules::baseline(),
        )
        .unwrap();
        let episode_id = Uuid::from_u128(8000 + i as u128);
        let episode_hash = hash(&format!("synthetic-episode-root-{i}"));
        episodes.insert(
            episode_id,
            ResearchStateEpisodeSource {
                id: episode_id,
                previous_run_id: previous_episode,
                context: ec,
                episode_hash: episode_hash.clone(),
                input_hash: hash("synthetic-episode-input"),
                rule_hash: EpisodeRules::baseline().content_hash().unwrap(),
                report_id: report.report.id,
                report_hash: report.report.content_hash.clone(),
                provenance: Provenance::Source,
                coverage: EpisodeCoverage {
                    news: EpisodeCoverageStatus::Complete,
                    market: EpisodeCoverageStatus::Complete,
                    business: EpisodeCoverageStatus::Unavailable,
                },
                snapshots: vec![snapshot.clone()],
            },
        );
        source_requests.push(StateSourceRequest {
            episode_run_id: episode_id,
            as_of: report.report.as_of,
            member_run_id: current.then_some(m.run.id),
        });
        if current {
            proofs.insert(m.run.id, member::verify(&m, None).unwrap());
            members.insert(m.run.id, record(&m));
        }
        reports.insert(report.report.id, report);
        previous = Some(snapshot);
        previous_episode = Some(episode_id);
        previous_root = Some(episode_hash);
    }
    let candidate = previous.unwrap();
    let calendar = merge_calendars(
        &reports
            .values()
            .map(|r| &r.market_request.calendar)
            .collect::<Vec<_>>(),
    )
    .unwrap();
    let (pool, exclusions) = if prior {
        project_confirmed(
            &first.prepared.rows.members,
            first.run.context.as_of,
            source_requests[0].as_of,
            &calendar,
        )
        .unwrap()
    } else {
        (vec![], vec![])
    };
    let days = source_requests
        .iter()
        .map(|s| {
            let e = &episodes[&s.episode_run_id];
            let r = &reports[&e.report_id];
            let confirmed = s
                .member_run_id
                .map(|id| {
                    project_confirmed(&members[&id].rows.members, s.as_of, s.as_of, &calendar)
                        .unwrap()
                        .0
                })
                .unwrap_or_default();
            StateDailyInput {
                session_date: r.report.session_date,
                as_of: s.as_of,
                report_id: r.report.id,
                report_hash: r.report.content_hash.clone(),
                episode_run_id: e.id,
                episode_run_hash: e.episode_hash.clone(),
                candidate: Some(true),
                independent_evidence: Some(!pool.is_empty() || !confirmed.is_empty()),
                discovery_complete: true,
                confirmation_complete: current,
                confirmation_source_hash: s
                    .member_run_id
                    .map(|id| members[&id].run.prepared_hash.clone()),
                discovery: e.snapshots[0].observation.members.clone(),
                confirmed,
                observations: r
                    .features
                    .iter()
                    .filter(|f| pool.iter().any(|m| m.security_id == f.security_id))
                    .map(|f| project_market_feature(f, content_hash(f).unwrap(), s.as_of))
                    .collect(),
            }
        })
        .collect();
    let request = StateRunRequest {
        intent_key: "synthetic-state-comparison".into(),
        episode_id: candidate.episode_id.clone(),
        sources: source_requests,
        prior_member_run_id: prior.then_some(first.run.id),
        previous: None,
        rules: StateRules::baseline(),
        retry: Default::default(),
    };
    let input = StateInputs {
        episode_id: candidate.episode_id.clone(),
        provenance: Provenance::Source,
        mode: Mode::Exploratory,
        policy_hash: candidate.context.policy_hash.clone(),
        prior_member_hash: prior.then_some(first.run.prepared_hash),
        prior_member_as_of: prior.then_some(first.run.context.as_of),
        calendar,
        pool,
        days,
    };
    let prepared = PreparedStateInput {
        business_hash: request.business_hash(env!("DX_BUILD_FINGERPRINT")).unwrap(),
        build_fingerprint: env!("DX_BUILD_FINGERPRINT").into(),
        rule_hash: request.rules.content_hash().unwrap(),
        input_manifest_id: Uuid::from_u128(9000),
        input,
        previous: None,
        pool_exclusions: exclusions,
    };
    let result = track_states(&prepared.input, &request.rules, None).unwrap();
    let state = ResearchStateRun {
        id: Uuid::from_u128(9001),
        frozen_input_hash: prepared.content_hash(&request).unwrap(),
        request,
        input: prepared,
        result,
    };
    let receipts = reports
        .iter()
        .map(|(id, r)| {
            (
                *id,
                crate::application::research_state_evidence::ResearchStateReceipt {
                    report_id: *id,
                    report_hash: r.report.content_hash.clone(),
                    manifest_id: r.report.input_manifest_id,
                    manifest_hash: r.report.summary.input_content_hash.clone(),
                    receipt_hash: hash(&format!("synthetic-full-receipt-{id}")),
                    latest_received_at: r.latest_received_at + Duration::days(1),
                },
            )
        })
        .collect();
    Case {
        state,
        receipts,
        reports,
        episodes,
        members,
        proofs,
        candidate,
    }
}
fn verify(
    c: &Case,
    previous: Option<&ComparisonStateProof>,
) -> super::super::error::Result<ComparisonStateProof> {
    verify_state_feature_source(
        ComparisonStateVerification {
            state: &c.state,
            reports: &c.reports,
            receipts: &c.receipts,
            episodes: &c.episodes,
            members: &c.members,
            member_proofs: &c.proofs,
            previous,
        },
        &ComparisonRules::baseline(),
        || false,
    )
}
fn schema(c: &Case, has: bool) -> ComparisonStateSchema {
    let mut matrix = member::matrix(&[(c.candidate.context.as_of, true)]);
    matrix.sources[0].provenance = Provenance::Source;
    if !has {
        matrix.sources[0].families.insert(
            ResearchFeatureFamily::States,
            ResearchCapabilityEvidence::Missing {
                reason: "synthetic_missing_states".into(),
            },
        );
    }
    matrix = derive_capabilities(
        matrix.sources,
        &matrix.response,
        &matrix.random_seed,
        &ResearchRules::baseline(),
    )
    .unwrap();
    state_feature_schema(&matrix, &ComparisonRules::baseline()).unwrap()
}
fn context(c: &Case) -> ComparisonFeatureContext {
    ComparisonFeatureContext {
        trigger_at: c.candidate.context.as_of,
        mode: Mode::Exploratory,
        provenance: Provenance::Source,
    }
}
fn reference(p: &ComparisonStateProof) -> (String, BTreeMap<String, ComparisonSourceReference>) {
    let r = ComparisonSourceReference {
        family: ResearchFeatureFamily::States,
        source_key: format!("synthetic-original-state:{}", p.run_id()),
        root_hash: p.result_hash().into(),
        content_hash: p.material_hash().into(),
        source_as_of: p.snapshot.frame.as_of,
        known_at: TimeEvidence::Unverified {
            at: p.snapshot.frame.as_of,
            reason: "synthetic_original_derived".into(),
        },
        received_at: p.latest_supplied_receipt().unwrap(),
        provenance: Provenance::Source,
    };
    let key = r.fingerprint().unwrap();
    (key.clone(), BTreeMap::from([(key, r)]))
}
fn compute(c: &Case, p: &ComparisonStateProof, has: bool) -> ComparisonStateFeatures {
    let (key, inventory) = reference(p);
    state_features(
        &schema(c, has),
        ComparisonStateInput {
            context: &context(c),
            candidate: &c.candidate,
            selected: Some(ComparisonStateSelection {
                proof: p,
                source: &key,
            }),
        },
        &inventory,
        &ComparisonRules::baseline(),
    )
    .unwrap()
}
fn observed(out: &ComparisonStateFeatures, i: usize, value: &str) {
    assert_eq!(
        out.cells[i].value,
        ComparisonFeatureValue::Observed {
            value: value.into()
        }
    );
}
fn rehash(c: &mut Case) {
    c.state.input.business_hash = c
        .state
        .request
        .business_hash(&c.state.input.build_fingerprint)
        .unwrap();
    c.state.frozen_input_hash = c.state.input.content_hash(&c.state.request).unwrap();
    c.state.result = track_states(
        &c.state.input.input,
        &c.state.request.rules,
        c.state.input.previous.as_ref(),
    )
    .unwrap();
}

#[test]
fn comparison_b6_states_original_full_pool_values_and_qualified_label_repeat() {
    let c = case(true, true);
    let original = content_hash(&c.state).unwrap();
    let p = verify(&c, None).unwrap();
    assert!(
        p.qualification.state_label_qualified,
        "{:?}",
        p.qualification
    );
    let out = compute(&c, &p, true);
    for (i, v) in ["0.5", "0.005", "2.5", "0.05"].iter().enumerate() {
        observed(&out, i, v);
    }
    assert_eq!(out.original_observation_members, 1);
    assert_eq!(out.selected.as_ref().unwrap().window_sessions, 3);
    assert_eq!(
        out.selected.as_ref().unwrap().window_start,
        c.state.input.input.days[0].as_of
    );
    assert_eq!(
        out.selected.as_ref().unwrap().original_build,
        c.state.input.build_fingerprint
    );
    assert_eq!(out.cells.len(), 14);
    let state_name = serde_json::to_value(p.snapshot.state).unwrap();
    let expected_key = format!("state_is_{}", state_name.as_str().unwrap());
    for cell in &out.cells[4..] {
        assert_eq!(
            cell.value,
            ComparisonFeatureValue::Observed {
                value: if cell.key == expected_key { "1" } else { "0" }.into()
            }
        );
    }
    assert!(
        out.cells
            .iter()
            .all(|c| c.coverage.expected == Some(4) && c.coverage.covered == 4)
    );
    assert_eq!(
        out.cells[4..]
            .iter()
            .filter(|c| matches!(&c.value,ComparisonFeatureValue::Observed {value} if value=="1"))
            .count(),
        1
    );
    assert_eq!(
        out.selected.as_ref().unwrap().snapshot.frame.metrics.len(),
        16
    );
    assert_eq!(
        content_hash(&compute(&c, &p, true)).unwrap(),
        content_hash(&out).unwrap()
    );
    assert_eq!(content_hash(&c.state).unwrap(), original);
}
#[test]
fn comparison_b6_states_current_unknown_keeps_independent_metrics_but_no_label() {
    let c = case(false, true);
    let p = verify(&c, None).unwrap();
    assert!(p.qualification.fixed_pool_qualified);
    let out = compute(&c, &p, true);
    observed(&out, 0, "0.5");
    observed(&out, 2, "2.5");
    assert!(
        out.cells[4..]
            .iter()
            .all(|c| matches!(c.value, ComparisonFeatureValue::Missing { .. }))
    );
    assert!(!out.selected.unwrap().qualification.state_label_qualified);
}
#[test]
fn comparison_b6_states_current_confirmation_never_backfills_empty_frozen_pool() {
    let c = case(true, false);
    let p = verify(&c, None).unwrap();
    let out = compute(&c, &p, false);
    assert_eq!(p.qualification.frozen_denominator, 0);
    assert!(out.cells.iter().all(
        |c| matches!(c.value, ComparisonFeatureValue::Missing { .. })
            && c.coverage.expected == Some(0)
    ));
}
#[test]
fn comparison_b6_states_absent_selection_retains_fixed_columns_and_unknown_denominator() {
    let c = case(true, true);
    let s = schema(&c, false);
    assert_eq!(s.definitions().len(), 14);
    let out = state_features(
        &s,
        ComparisonStateInput {
            context: &context(&c),
            candidate: &c.candidate,
            selected: None,
        },
        &BTreeMap::new(),
        &ComparisonRules::baseline(),
    )
    .unwrap();
    assert!(out.cells.iter().all(
        |c| matches!(c.value, ComparisonFeatureValue::Missing { .. })
            && c.coverage.expected.is_none()
    ));
    assert!(out.selected.is_none());
}
#[test]
fn comparison_b6_states_original_inputs_market_members_and_episode_projection_are_binding() {
    for change in 0..6 {
        let mut c = case(true, true);
        match change {
            0 => c.state.input.input.pool.pop().map(|_| ()).unwrap(),
            1 => {
                c.state.input.input.days[0].observations[0].raw_close = Some("999".into());
            }
            2 => {
                c.state.input.input.days[0].discovery.clear();
            }
            3 => {
                c.members.values_mut().next().unwrap().rows.members.pop();
            }
            4 => {
                c.proofs.pop_first();
            }
            _ => {
                c.state.input.input.days[0].confirmation_source_hash =
                    Some(hash("synthetic_wrong_member_source"));
            }
        }
        if matches!(change, 1 | 2 | 5) {
            rehash(&mut c);
        }
        assert!(verify(&c, None).is_err(), "{change}");
    }
}

fn refresh_market(c: &mut Case) {
    for r in c.reports.values_mut() {
        r.feature_hashes = r
            .features
            .iter()
            .map(|f| (f.security_id.clone(), content_hash(f).unwrap()))
            .collect();
    }
    for day in &mut c.state.input.input.days {
        day.observations = c.reports[&day.report_id]
            .features
            .iter()
            .filter(|f| {
                c.state
                    .input
                    .input
                    .pool
                    .iter()
                    .any(|m| m.security_id == f.security_id)
            })
            .map(|f| project_market_feature(f, content_hash(f).unwrap(), day.as_of))
            .collect();
    }
    rehash(c);
}
fn select_days(c: &mut Case, from: usize, to: usize) {
    c.state.request.sources = c.state.request.sources[from..to].to_vec();
    c.state.input.input.days = c.state.input.input.days[from..to].to_vec();
    let report_ids: std::collections::BTreeSet<_> = c
        .state
        .input
        .input
        .days
        .iter()
        .map(|d| d.report_id)
        .collect();
    c.reports.retain(|id, _| report_ids.contains(id));
    c.receipts.retain(|id, _| report_ids.contains(id));
    let ids: std::collections::BTreeSet<_> = c
        .state
        .request
        .sources
        .iter()
        .filter_map(|s| s.member_run_id)
        .chain(c.state.request.prior_member_run_id)
        .collect();
    c.members.retain(|id, _| ids.contains(id));
    c.proofs.retain(|id, _| ids.contains(id));
    let last = c.state.input.input.days.last().unwrap();
    c.episodes.retain(|_, e| e.context.as_of <= last.as_of);
    c.candidate = c.episodes[&last.episode_run_id].snapshots[0].clone();
    c.state.input.input.calendar = merge_calendars(
        &c.reports
            .values()
            .map(|r| &r.market_request.calendar)
            .collect::<Vec<_>>(),
    )
    .unwrap();
    rehash(c);
}
#[test]
fn comparison_b6_states_known_zero_is_observed_without_discarding_other_original_metrics() {
    let mut c = case(true, true);
    for r in c.reports.values_mut() {
        for f in &mut r.features {
            f.activity.current_amount = Some("0".into());
            f.activity.ratio = Some("0".into());
            f.residuals[0].residual = Some("0".into());
            f.residuals[0].z = Some("0".into());
            f.price_context.current.as_mut().unwrap().raw_close = "10".into();
        }
    }
    refresh_market(&mut c);
    let p = verify(&c, None).unwrap();
    let out = compute(&c, &p, true);
    for i in 0..4 {
        observed(&out, i, "0");
    }
    let concentration =
        &out.selected.as_ref().unwrap().snapshot.frame.metrics[&StateMetric::Concentration];
    assert_eq!(
        concentration.status,
        crate::domain::state_features::MetricStatus::NotApplicable
    );
    assert_eq!(concentration.denominator, 4);
    assert!(concentration.value.is_none());
}
#[test]
fn comparison_b6_states_missing_member_value_never_renormalizes_the_original_pool() {
    let mut c = case(true, true);
    let last = c.reports.values_mut().last().unwrap();
    last.features[0].residuals[0].residual = None;
    last.features[0].residuals[0].z = None;
    last.features[0].activity.median_amount = None;
    refresh_market(&mut c);
    let p = verify(&c, None).unwrap();
    let out = compute(&c, &p, true);
    for i in 0..3 {
        assert!(matches!(
            out.cells[i].value,
            ComparisonFeatureValue::Missing { .. }
        ));
        assert_eq!(
            out.cells[i].coverage,
            ComparisonFeatureCoverage {
                covered: 3,
                expected: Some(4)
            }
        );
    }
    observed(&out, 3, "0.05");
}
#[test]
fn comparison_b6_states_factor_change_uses_original_price_coordinate_and_provisional_is_preserved()
{
    let mut c = case(true, true);
    for r in c.reports.values_mut() {
        for f in &mut r.features {
            f.price_context.current.as_mut().unwrap().raw_close = "10".into();
        }
    }
    c.reports.values_mut().last().unwrap().features[0]
        .price_context
        .current
        .as_mut()
        .unwrap()
        .adj_factor = Some("2".into());
    refresh_market(&mut c);
    let p = verify(&c, None).unwrap();
    observed(&compute(&c, &p, true), 3, "0.25");
    let mut first = case(true, true);
    select_days(&mut first, 0, 1);
    for report in first.reports.values_mut() {
        for f in &mut report.features {
            f.residuals[0].z = Some("0".into());
            f.activity.current_amount = Some("50".into());
            f.activity.ratio = Some("0.5".into());
        }
    }
    refresh_market(&mut first);
    let proof = verify(&first, None).unwrap();
    assert_eq!(proof.snapshot.state_status, StateStatus::Provisional);
    assert!(proof.qualification.state_label_qualified);
    let out = compute(&first, &proof, true);
    assert_eq!(
        out.selected.unwrap().qualification.original_status,
        StateStatus::Provisional
    );
    assert!(
        out.cells[4..]
            .iter()
            .all(|c| matches!(c.value, ComparisonFeatureValue::Observed { .. }))
    );
}
#[test]
fn comparison_b6_states_later_window_terminal_cannot_replace_an_earlier_candidate() {
    let mut earlier = case(true, true);
    select_days(&mut earlier, 0, 2);
    let proof = verify(&earlier, None).unwrap();
    let saved = content_hash(&compute(&earlier, &proof, true)).unwrap();
    let mut later = case(true, true);
    later.reports.values_mut().last().unwrap().features[0]
        .price_context
        .current
        .as_mut()
        .unwrap()
        .raw_close = "999".into();
    refresh_market(&mut later);
    let later_proof = verify(&later, None).unwrap();
    let (key, inventory) = reference(&later_proof);
    assert!(
        state_features(
            &schema(&earlier, true),
            ComparisonStateInput {
                context: &context(&earlier),
                candidate: &earlier.candidate,
                selected: Some(ComparisonStateSelection {
                    proof: &later_proof,
                    source: &key
                })
            },
            &inventory,
            &ComparisonRules::baseline()
        )
        .is_err()
    );
    assert_eq!(
        content_hash(&compute(&earlier, &proof, true)).unwrap(),
        saved
    );
}
#[test]
fn comparison_b6_states_actual_state_predecessor_is_required_and_bound_to_original_last_frame() {
    let mut first = case(true, true);
    select_days(&mut first, 0, 2);
    first.state.id = Uuid::from_u128(9011);
    let previous = verify(&first, None).unwrap();
    let mut next = case(true, true);
    select_days(&mut next, 2, 3);
    next.state.request.previous = Some(crate::domain::state_request::StatePreviousRequest {
        run_id: previous.run_id(),
        snapshot_as_of: previous.snapshot.frame.as_of,
    });
    next.state.input.previous = Some(previous.snapshot.clone());
    rehash(&mut next);
    assert!(verify(&next, None).is_err());
    let proof = verify(&next, Some(&previous)).unwrap();
    assert_eq!(proof.snapshot.state_status, StateStatus::InsufficientData);
    assert!(!proof.qualification.state_label_qualified);
    observed(&compute(&next, &proof, true), 3, "0");
    next.state.request.previous.as_mut().unwrap().run_id = Uuid::from_u128(9012);
    rehash(&mut next);
    assert_eq!(
        verify(&next, Some(&previous)).unwrap_err().code(),
        "context_conflict"
    );
}
#[test]
fn comparison_b6_states_reference_identity_time_and_actual_receipt_cannot_be_rehashed_away() {
    let c = case(true, true);
    let p = verify(&c, None).unwrap();
    let (_, inventory) = reference(&p);
    for change in 0..6 {
        let mut r = inventory.values().next().unwrap().clone();
        match change {
            0 => r.family = ResearchFeatureFamily::ValidatedMembers,
            1 => r.root_hash = hash("other-root"),
            2 => r.content_hash = hash("other-body"),
            3 => r.source_as_of += Duration::microseconds(1),
            4 => {
                r.known_at = TimeEvidence::Unverified {
                    at: c.candidate.context.as_of - Duration::microseconds(1),
                    reason: "synthetic_backdated".into(),
                }
            }
            _ => r.received_at -= Duration::microseconds(1),
        }
        let key = r.fingerprint().unwrap();
        let map = BTreeMap::from([(key.clone(), r)]);
        assert!(
            state_features(
                &schema(&c, true),
                ComparisonStateInput {
                    context: &context(&c),
                    candidate: &c.candidate,
                    selected: Some(ComparisonStateSelection {
                        proof: &p,
                        source: &key
                    })
                },
                &map,
                &ComparisonRules::baseline()
            )
            .is_err(),
            "{change}"
        );
    }
}
#[test]
fn comparison_b6_states_unknown_source_clock_and_original_missing_capability_stay_separate() {
    let c = case(true, true);
    let p = verify(&c, None).unwrap();
    let (_, inventory) = reference(&p);
    let mut r = inventory.values().next().unwrap().clone();
    r.known_at = TimeEvidence::Missing {
        reason: "synthetic_unknown".into(),
    };
    let key = r.fingerprint().unwrap();
    let map = BTreeMap::from([(key.clone(), r)]);
    let run = |s: &ComparisonStateSchema| {
        state_features(
            s,
            ComparisonStateInput {
                context: &context(&c),
                candidate: &c.candidate,
                selected: Some(ComparisonStateSelection {
                    proof: &p,
                    source: &key,
                }),
            },
            &map,
            &ComparisonRules::baseline(),
        )
    };
    assert!(
        run(&schema(&c, true))
            .unwrap()
            .cells
            .iter()
            .all(|c| matches!(c.value, ComparisonFeatureValue::Missing { .. }))
    );
    assert_eq!(
        run(&schema(&c, false)).unwrap_err().field,
        "comparison_state_original_capability"
    );
}
#[test]
fn comparison_b6_states_original_matrix_cannot_be_modified_locally_to_grant_capability() {
    let c = case(true, true);
    let mut original = member::matrix(&[(c.candidate.context.as_of, true)]);
    original.sources[0].families.insert(
        ResearchFeatureFamily::States,
        ResearchCapabilityEvidence::Missing {
            reason: "synthetic_rehashed".into(),
        },
    );
    original.content_hash = hash("synthetic_rehashed_capability");
    assert!(state_feature_schema(&original, &ComparisonRules::baseline()).is_err());
}
#[test]
fn comparison_b6_states_cancellation_never_produces_partial_proof() {
    let c = case(true, true);
    let calls = std::cell::Cell::new(0);
    let err = verify_state_feature_source(
        ComparisonStateVerification {
            state: &c.state,
            reports: &c.reports,
            receipts: &c.receipts,
            episodes: &c.episodes,
            members: &c.members,
            member_proofs: &c.proofs,
            previous: None,
        },
        &ComparisonRules::baseline(),
        || {
            calls.set(calls.get() + 1);
            calls.get() == 4
        },
    )
    .unwrap_err();
    assert_eq!(err.code(), "cancelled");
    assert_eq!(calls.get(), 4);
}

#[test]
fn comparison_b6_states_bootstrap_and_expired_independence_do_not_grant_fixed_pool_features() {
    const MENTIONS: &str = "000001.SZ、000002.SZ、000003.SZ、000004.SZ今日股价波动。";
    let bootstrap = case_with_dates(
        false,
        true,
        MENTIONS,
        "2026-12-15",
        ["2026-12-16", "2026-12-17", "2026-12-18"],
    );
    let expired = case_with_dates(
        false,
        true,
        FACTS,
        "2026-11-18",
        ["2026-12-14", "2026-12-15", "2026-12-16"],
    );
    for (c, at_freeze) in [(&bootstrap, 0), (&expired, 4)] {
        let proof = verify(c, None).unwrap();
        assert_eq!(proof.qualification.frozen_denominator, 4);
        assert_eq!(proof.qualification.independent_members_at_freeze, at_freeze);
        assert!(!proof.qualification.fixed_pool_qualified);
        let out = compute(c, &proof, false);
        assert!(
            out.cells
                .iter()
                .all(|c| matches!(c.value, ComparisonFeatureValue::Missing { .. }))
        );
        assert!(out.cells.iter().all(|c| c.coverage.expected == Some(4)));
    }
}

#[test]
fn comparison_b6_states_coherent_rehashed_original_result_still_requires_recomputation() {
    let mut c = case(true, true);
    c.state
        .result
        .snapshots
        .last_mut()
        .unwrap()
        .frame
        .metrics
        .get_mut(&StateMetric::PriceExtension)
        .unwrap()
        .value = Some("0.99".into());
    crate::domain::research_state_calculation::tests::rehash_last(&mut c.state.result);
    c.state
        .result
        .validate_for(&c.state.input.input, &c.state.request.rules, None)
        .unwrap();
    match verify(&c, None).unwrap_err() {
        super::super::error::AppError::Domain(e) => {
            assert_eq!(e.field, "research_state_calculation")
        }
        e => panic!("{e}"),
    }
}
#[test]
fn comparison_b6_states_unqualified_predecessor_cannot_promote_new_window_label() {
    let mut first = case(false, true);
    select_days(&mut first, 0, 1);
    first.state.id = Uuid::from_u128(9013);
    let prior = verify(&first, None).unwrap();
    assert!(!prior.qualification.state_label_qualified);
    let mut next = case(true, true);
    select_days(&mut next, 1, 3);
    next.state.request.previous = Some(crate::domain::state_request::StatePreviousRequest {
        run_id: prior.run_id(),
        snapshot_as_of: prior.snapshot.frame.as_of,
    });
    next.state.input.previous = Some(prior.snapshot.clone());
    rehash(&mut next);
    let proof = verify(&next, Some(&prior)).unwrap();
    assert!(proof.qualification.fixed_pool_qualified);
    assert!(!proof.qualification.state_label_qualified);
    assert!(
        proof
            .qualification
            .limitations
            .iter()
            .any(|s| s == "original_predecessor_label_source_unqualified")
    );
    let out = compute(&next, &proof, true);
    observed(&out, 0, "0.5");
    assert!(
        out.cells[4..]
            .iter()
            .all(|c| matches!(c.value, ComparisonFeatureValue::Missing { .. }))
    );
}
#[test]
fn comparison_b6_states_both_registered_state_rule_versions_preserve_original_values() {
    for version in ["m3-state-v1", "m3-state-v2"] {
        let mut c = case(true, true);
        c.state.request.rules = StateRules::registered(version).unwrap();
        c.state.input.rule_hash = c.state.request.rules.content_hash().unwrap();
        rehash(&mut c);
        let p = verify(&c, None).unwrap();
        let out = compute(&c, &p, true);
        observed(&out, 3, "0.05");
        assert_eq!(
            out.selected.unwrap().snapshot.rule_hash,
            c.state.input.rule_hash
        );
    }
}
#[test]
fn comparison_b6_states_source_budget_rejects_before_replay_or_projection() {
    let mut c = case(true, true);
    let rules = ComparisonRules::baseline();
    c.reports.values_mut().next().unwrap().market_material_hash =
        "s".repeat(rules.maximum_batch_bytes);
    let calls = std::cell::Cell::new(0);
    let e = verify_state_feature_source(
        ComparisonStateVerification {
            state: &c.state,
            reports: &c.reports,
            receipts: &c.receipts,
            episodes: &c.episodes,
            members: &c.members,
            member_proofs: &c.proofs,
            previous: None,
        },
        &rules,
        || {
            calls.set(calls.get() + 1);
            false
        },
    )
    .unwrap_err();
    assert_eq!(e.code(), "capacity_exceeded");
    assert_eq!(calls.get(), 1);
}

#[test]
fn comparison_b6_states_later_day_capability_cannot_grant_an_earlier_source_day() {
    let c = case(true, true);
    let proof = verify(&c, None).unwrap();
    let at = c.candidate.context.as_of;
    let mut matrix = member::matrix(&[(at, true), (at + Duration::days(3), true)]);
    for day in &mut matrix.sources {
        day.provenance = Provenance::Source;
    }
    matrix.sources[0].families.insert(
        ResearchFeatureFamily::States,
        ResearchCapabilityEvidence::Missing {
            reason: "synthetic_original_missing".into(),
        },
    );
    matrix = derive_capabilities(
        matrix.sources,
        &matrix.response,
        &matrix.random_seed,
        &ResearchRules::baseline(),
    )
    .unwrap();
    let schema = state_feature_schema(&matrix, &ComparisonRules::baseline()).unwrap();
    assert_eq!(schema.definitions().len(), 14);
    let (key, map) = reference(&proof);
    let error = state_features(
        &schema,
        ComparisonStateInput {
            context: &context(&c),
            candidate: &c.candidate,
            selected: Some(ComparisonStateSelection {
                proof: &proof,
                source: &key,
            }),
        },
        &map,
        &ComparisonRules::baseline(),
    )
    .unwrap_err();
    assert_eq!(error.field, "comparison_state_original_capability");
}

#[test]
fn comparison_b6_states_full_report_receipts_include_news_later_than_market() {
    let c = case(true, true);
    let p = verify(&c, None).unwrap();
    let latest = c
        .receipts
        .values()
        .map(|r| r.latest_received_at)
        .max()
        .unwrap();
    assert!(
        latest
            > c.reports
                .values()
                .map(|r| r.latest_received_at)
                .max()
                .unwrap()
    );
    assert_eq!(p.latest_supplied_receipt(), Some(latest));
    let (_, inventory) = reference(&p);
    let mut r = inventory.values().next().unwrap().clone();
    r.received_at = c
        .reports
        .values()
        .map(|r| r.latest_received_at)
        .max()
        .unwrap();
    let key = r.fingerprint().unwrap();
    let map = BTreeMap::from([(key.clone(), r)]);
    assert!(
        state_features(
            &schema(&c, true),
            ComparisonStateInput {
                context: &context(&c),
                candidate: &c.candidate,
                selected: Some(ComparisonStateSelection {
                    proof: &p,
                    source: &key
                })
            },
            &map,
            &ComparisonRules::baseline()
        )
        .is_err()
    );
    for kind in 0..4 {
        let mut bad = case(true, true);
        let receipt = bad.receipts.values_mut().next().unwrap();
        match kind {
            0 => receipt.manifest_hash = hash("wrong-manifest"),
            1 => receipt.report_hash = hash("wrong-report"),
            2 => receipt.latest_received_at -= Duration::days(2),
            _ => {
                bad.receipts.pop_first();
            }
        }
        assert!(verify(&bad, None).is_err(), "{kind}");
    }
}
