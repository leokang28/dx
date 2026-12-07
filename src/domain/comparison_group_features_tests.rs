//! Synthetic frozen M1 analytics, projected through the actual M2 mapper; no statistical validity claim.
use super::*;
use crate::domain::{
    comparison_features::ComparisonFeatureContext,
    daily_report::ReportReadContext,
    episode_contract::EpisodeObservation,
    market_features::{FitSummary, PriceContext, ResidualPoint, SecurityFeature},
    market_graph::{CandidateGroup, GraphResult, NullSummary},
    market_result::{GraphSummary, MarketRun},
    market_rules::{MarketCapabilities, MarketRules},
    market_series::{ActivityFeature, ReturnPoint},
    theme_market::{MarketEvidenceProjection, MarketProjectionStatus, project_market_groups},
    time::{Mode, TimeEvidence},
};
use chrono::{DateTime, Duration, Utc};

type Inventory = BTreeMap<String, ComparisonSourceReference>;

#[path = "comparison_group_prepared_tests.rs"]
mod prepared_tests;
fn code(i: usize) -> String {
    format!("{i:06}.SZ")
}
fn fixture() -> (ComparisonGroupInput, Inventory) {
    let at: DateTime<Utc> = "2026-11-17T07:00:00Z".parse().unwrap();
    fixture_at(at)
}
pub(crate) fn fixture_at(at: DateTime<Utc>) -> (ComparisonGroupInput, Inventory) {
    let date = at.date_naive();
    let source = ComparisonSourceReference {
        family: ResearchFeatureFamily::AbnormalGroups,
        source_key: "synthetic-original-group-bodies".into(),
        root_hash: content_hash(&"synthetic-market-manifest").unwrap(),
        content_hash: content_hash(&"synthetic-groups-and-members").unwrap(),
        source_as_of: at,
        known_at: TimeEvidence::Unverified {
            at,
            reason: "synthetic_original_derivation".into(),
        },
        received_at: at + Duration::days(10),
        provenance: Provenance::Synthetic,
    };
    let hash = source.fingerprint().unwrap();
    let inv = BTreeMap::from([(hash.clone(), source)]);
    let report_id = Uuid::from_u128(1);
    let mut input = ComparisonGroupInput {
        context: ComparisonFeatureContext {
            trigger_at: at,
            mode: Mode::Exploratory,
            provenance: Provenance::Synthetic,
        },
        report_id,
        observation: EpisodeObservation::new(
            ThemeOrigin::NewsEvent {
                event_id: content_hash(&"synthetic-news-origin").unwrap(),
            },
            vec![content_hash(&"synthetic-news-observation").unwrap()],
            vec![
                "TEST.000001.SZ".into(),
                "TEST.000002.SZ".into(),
                "TEST.000005.SZ".into(),
            ],
            0,
            Provenance::Synthetic,
        )
        .unwrap(),
        window: Some(ComparisonGroupWindow {
            report_id,
            run: MarketRun {
                id: Uuid::from_u128(2),
                input_manifest_id: Uuid::from_u128(3),
                session_date: date,
                as_of: at,
                sealed: true,
                security_count: 5,
                content_hash: Some(content_hash(&"synthetic-market-root").unwrap()),
            },
            rule_hash: MarketRules {
                null_replicates: 19,
                ..MarketRules::baseline()
            }
            .fingerprint()
            .unwrap(),
            capabilities: MarketCapabilities::observed_daily(true),
            graph: GraphSummary {
                status: "complete".into(),
                candidate_count: 4,
                possible_pairs: 6,
                compared_pairs: 6,
                insufficient_overlap_pairs: 0,
                constant_pairs: 0,
                null: NullSummary {
                    status: "complete".into(),
                    reason: None,
                    universe_size: 5,
                    requested: 19,
                    completed: 19,
                    capacity_exceeded: 0,
                    seed: 1,
                    pair_products: 1000,
                    pair_comparisons: 100,
                    fixed_tail_points: 0,
                    immovable_blocks: 0,
                    maxima: vec!["0.5".into(); 19],
                    input_hash: content_hash(&"synthetic-null-input").unwrap(),
                },
            },
            complete_inventory: true,
            expected_groups: 2,
            groups: vec![
                CandidateGroup {
                    id: String::new(),
                    members: (1..=4).map(code).collect(),
                    name: None,
                    status: "unvalidated_candidate".into(),
                    edge_count: 4,
                    density: "0.666666666667".into(),
                    weakest_edge: "0.65".into(),
                    bridges: 1,
                },
                CandidateGroup {
                    id: String::new(),
                    members: (1..=3).map(code).collect(),
                    name: None,
                    status: "passed_registered_null".into(),
                    edge_count: 3,
                    density: "1".into(),
                    weakest_edge: "0.9".into(),
                    bridges: 0,
                },
            ],
            projection: MarketEvidenceProjection {
                status: MarketProjectionStatus::Unavailable,
                graph_status: String::new(),
                null_status: String::new(),
                null_reason: None,
                observations: vec![],
                links: vec![],
            },
            member_features: Some(
                ["1", "-2", "3", "10"]
                    .iter()
                    .enumerate()
                    .map(|(i, z)| SecurityFeature {
                        security_id: code(i + 1),
                        session_date: date,
                        source_status: "accepted".into(),
                        source_error: None,
                        activity: ActivityFeature {
                            status: "normal".into(),
                            current_amount: None,
                            historical_count: 20,
                            median_amount: None,
                            ratio: None,
                            anomaly: false,
                            history_hash: content_hash(&"synthetic-activity").unwrap(),
                        },
                        price_return: ReturnPoint {
                            status: "synthetic_not_used".into(),
                            adjusted_change: None,
                            raw_close_change: None,
                            previous_reference: None,
                            current_reference: None,
                        },
                        price_context: PriceContext {
                            current: None,
                            previous_trading_day: None,
                        },
                        residuals: vec![ResidualPoint {
                            date,
                            status: "anomaly".into(),
                            residual: Some(n::store(
                                n::product(n::number(z).unwrap(), n::number("0.001").unwrap())
                                    .unwrap(),
                            )),
                            z: Some((*z).into()),
                            fit: Some(FitSummary {
                                training_from: date - Duration::days(60),
                                training_to: date - Duration::days(1),
                                observations: 50,
                                intercept: "0".into(),
                                market_slope: "1".into(),
                                residual_center: "0".into(),
                                residual_scale: "0.001".into(),
                                training_hash: content_hash(&("synthetic-training", i)).unwrap(),
                            }),
                        }],
                        graph_qualified: true,
                        candidate: true,
                    })
                    .collect(),
            ),
            source: hash,
        }),
    };
    refresh(&mut input, &inv);
    (input, inv)
}
pub(crate) fn refresh(input: &mut ComparisonGroupInput, inv: &Inventory) {
    let w = input.window.as_mut().unwrap();
    for group in &mut w.groups {
        group.id = content_hash(&(w.run.session_date, &w.rule_hash, &group.members)).unwrap();
    }
    w.groups.sort_by(|a, b| a.id.cmp(&b.id));
    w.projection = project_market_groups(
        w.report_id,
        &ReportReadContext {
            as_of: w.run.as_of,
            mode: input.context.mode,
            input_manifest_id: w.run.input_manifest_id,
        },
        inv[&w.source].received_at,
        &w.run,
        &GraphResult {
            status: w.graph.status.clone(),
            candidate_count: w.graph.candidate_count,
            possible_pairs: w.graph.possible_pairs,
            compared_pairs: w.graph.compared_pairs,
            insufficient_overlap_pairs: w.graph.insufficient_overlap_pairs,
            constant_pairs: w.graph.constant_pairs,
            edges: vec![],
            groups: w.groups.clone(),
            null: w.graph.null.clone(),
        },
        &w.capabilities,
    )
    .unwrap();
}
fn compute(input: &ComparisonGroupInput, inv: &Inventory) -> ComparisonGroupFeatures {
    group_features(input, inv, &ComparisonRules::baseline()).unwrap()
}
fn value(out: &ComparisonGroupFeatures, index: usize, expected: &str) {
    assert_eq!(
        out.cells[index].value,
        ComparisonFeatureValue::Observed {
            value: expected.into()
        }
    );
}
fn missing(out: &ComparisonGroupFeatures, reason: &str) {
    assert!(out.cells.iter().all(|c| c.value
        == ComparisonFeatureValue::Missing {
            reason: reason.into()
        }));
}
fn source_change(
    input: &mut ComparisonGroupInput,
    inv: &mut Inventory,
    change: impl FnOnce(&mut ComparisonSourceReference),
) {
    let w = input.window.as_mut().unwrap();
    let mut source = inv.remove(&w.source).unwrap();
    change(&mut source);
    w.source = source.fingerprint().unwrap();
    inv.insert(w.source.clone(), source);
}
pub(crate) fn make_untested(input: &mut ComparisonGroupInput, inv: &Inventory) {
    let w = input.window.as_mut().unwrap();
    w.graph.null.status = "null_unavailable".into();
    w.graph.null.reason = Some("time_or_cancellation_budget".into());
    w.graph.null.completed = 0;
    w.graph.null.maxima.clear();
    for group in &mut w.groups {
        group.status = "unvalidated_candidate".into();
    }
    refresh(input, inv);
}
pub(crate) fn group_origin(input: &mut ComparisonGroupInput) {
    let w = input.window.as_ref().unwrap();
    let group = w.groups.iter().find(|g| g.members.len() == 4).unwrap();
    let row = w
        .projection
        .observations
        .iter()
        .find(|o| {
            o.origin
                == (ThemeOrigin::MarketGroup {
                    group_id: group.id.clone(),
                })
        })
        .unwrap();
    let id = ThemeObservationRow::new(ThemeObservation::Group {
        market_run_id: w.run.id,
        observation: row.clone(),
    })
    .unwrap()
    .id;
    input.observation = EpisodeObservation::new(
        ThemeOrigin::MarketGroup {
            group_id: group.id.clone(),
        },
        vec![id],
        group.members.iter().map(|s| format!("TEST.{s}")).collect(),
        0,
        Provenance::Synthetic,
    )
    .unwrap();
}

#[test]
fn comparison_b5_all_matching_groups_and_complete_members_have_registered_equal_weights() {
    let (input, inv) = fixture();
    let before = serde_json::to_vec(&input).unwrap();
    let out = compute(&input, &inv);
    for (i, v) in [
        "2",
        "0.666666666667",
        "0.833333333334",
        "0.775",
        "3",
        "0.5",
        "0",
        "1",
    ]
    .iter()
    .enumerate()
    {
        value(&out, i, v);
    }
    assert_eq!(out.counts.matched_members, 2);
    assert_eq!(out.counts.original_members, 3);
    assert_eq!(out.counts.matched_group_member_references, 7);
    assert_eq!(out.counts.complete_null_unvalidated, 1);
    assert_eq!(out.counts.passed_labels, 1);
    assert_eq!(out.counts.untested, 0);
    assert_eq!(
        out.cells[4].coverage,
        ComparisonFeatureCoverage {
            covered: 4,
            expected: Some(4)
        }
    );
    assert!(out.groups.iter().all(|g| g.member_features_hash.is_some()));
    assert_eq!(out, compute(&input, &inv));
    assert_eq!(before, serde_json::to_vec(&input).unwrap());
}

#[test]
fn comparison_b5_unavailable_null_is_observed_untested_not_failed_or_passed() {
    let (mut input, inv) = fixture();
    make_untested(&mut input, &inv);
    let out = compute(&input, &inv);
    value(&out, 5, "0");
    value(&out, 6, "1");
    assert_eq!(out.counts.untested, 2);
    assert_eq!(out.counts.complete_null_unvalidated, 0);
    assert!(
        out.groups
            .iter()
            .all(|g| g.untested && g.statistical_status == "unvalidated_candidate")
    );
    assert!(out.groups.iter().all(|g| {
        g.limitations
            .contains(&"statistical_control_unavailable".into())
    }));
    assert_eq!(
        out.window.unwrap().null_reason.as_deref(),
        Some("time_or_cancellation_budget")
    );
    // An untested input cannot keep a formerly passing label, even if a caller changes summaries.
    input.window.as_mut().unwrap().groups[0].status = "passed_registered_null".into();
    assert!(group_features(&input, &inv, &ComparisonRules::baseline()).is_err());
}

#[test]
fn comparison_b5_complete_no_match_is_zero_with_presence_and_not_applicable_statistics() {
    for empty in [false, true] {
        let (mut input, inv) = fixture();
        input.observation.members = vec!["TEST.000005.SZ".into()];
        if empty {
            let w = input.window.as_mut().unwrap();
            w.groups.clear();
            w.expected_groups = 0;
            w.member_features = None;
            refresh(&mut input, &inv);
        }
        let out = compute(&input, &inv);
        assert_eq!(out.counts.matched_groups, 0);
        assert_eq!(
            out.window.as_ref().unwrap().capabilities,
            input.window.as_ref().unwrap().capabilities
        );
        for (i, definition) in group_feature_definitions().iter().enumerate() {
            assert_eq!(
                out.cells[i].encoded_value(definition).unwrap(),
                Some(Decimal::ZERO)
            );
            if [0, 1, 7].contains(&i) {
                assert!(matches!(
                    out.cells[i].value,
                    ComparisonFeatureValue::KnownAbsence { .. }
                ));
            } else {
                assert!(matches!(
                    out.cells[i].value,
                    ComparisonFeatureValue::NotApplicable { .. }
                ));
            }
        }
    }
}

#[test]
fn comparison_b5_missing_discovery_empty_target_and_unknown_clock_do_not_mean_no_match() {
    let (input, inv) = fixture();
    let mut changed = input.clone();
    changed.window = None;
    missing(
        &compute(&changed, &inv),
        "original_group_window_unavailable",
    );
    let mut changed = input.clone();
    changed.observation.members.clear();
    missing(&compute(&changed, &inv), "group_target_members_missing");
    let mut changed = input.clone();
    changed.window.as_mut().unwrap().complete_inventory = false;
    let out = compute(&changed, &inv);
    missing(&out, "original_group_inventory_incomplete");
    assert_eq!(out.cells[0].coverage.expected, None);
    assert_eq!(out.counts.matched_groups, 2);
    let (mut changed, mut inv) = (input, inv);
    source_change(&mut changed, &mut inv, |s| {
        s.known_at = TimeEvidence::Missing {
            reason: "not_observed".into(),
        }
    });
    missing(&compute(&changed, &inv), "group_source_time_unknown");
}

#[test]
fn comparison_b5_graph_capacity_failure_has_unknown_inventory_not_zero_groups() {
    let (mut input, inv) = fixture();
    make_untested(&mut input, &inv);
    let w = input.window.as_mut().unwrap();
    w.graph.status = "graph_capacity_exceeded".into();
    w.groups.clear();
    w.expected_groups = 0;
    w.member_features = Some(vec![]);
    refresh(&mut input, &inv);
    let out = compute(&input, &inv);
    missing(&out, "original_group_inventory_incomplete");
    assert_eq!(out.cells[0].coverage.expected, None);
}

#[test]
fn comparison_b5_missing_member_body_or_current_residual_only_withholds_full_strength() {
    let (input, inv) = fixture();
    for absent_body in [true, false] {
        let mut changed = input.clone();
        let w = changed.window.as_mut().unwrap();
        if absent_body {
            w.member_features = None;
        } else {
            let f = &mut w.member_features.as_mut().unwrap()[3];
            f.graph_qualified = false;
            let p = &mut f.residuals[0];
            p.status = "insufficient_history".into();
            p.z = None;
            p.residual = None;
            p.fit = None;
        }
        let out = compute(&changed, &inv);
        assert_eq!(
            out.cells[4].value,
            ComparisonFeatureValue::Missing {
                reason: "original_group_member_residual_unavailable".into()
            }
        );
        value(&out, 0, "2");
        value(&out, 2, "0.833333333334");
        value(&out, 5, "0.5");
        assert_eq!(
            out.cells[4].coverage,
            ComparisonFeatureCoverage {
                covered: if absent_body { 0 } else { 3 },
                expected: Some(4)
            }
        );
        let wide = out.groups.iter().find(|g| g.member_count == 4).unwrap();
        assert!(wide.mean_abs_residual_z.is_none());
        if !absent_body {
            assert_eq!(
                out.groups
                    .iter()
                    .find(|g| g.member_count == 3)
                    .unwrap()
                    .mean_abs_residual_z
                    .as_deref(),
                Some("2")
            );
        }
    }
}

#[test]
fn comparison_b5_zero_residual_is_observed_and_earlier_window_point_cannot_fill_today() {
    let (mut input, inv) = fixture();
    for f in input
        .window
        .as_mut()
        .unwrap()
        .member_features
        .as_mut()
        .unwrap()
    {
        f.residuals[0].z = Some("0".into());
        f.residuals[0].residual = Some("0".into());
        f.residuals[0].status = "normal".into();
        f.activity.anomaly = true;
    }
    value(&compute(&input, &inv), 4, "0");
    let f = &mut input
        .window
        .as_mut()
        .unwrap()
        .member_features
        .as_mut()
        .unwrap()[0];
    f.residuals[0].date -= Duration::days(1);
    f.residuals[0].fit.as_mut().unwrap().training_to -= Duration::days(1);
    let out = compute(&input, &inv);
    assert!(matches!(
        out.cells[4].value,
        ComparisonFeatureValue::Missing { .. }
    ));
    assert_eq!(
        out.cells[4].coverage,
        ComparisonFeatureCoverage {
            covered: 3,
            expected: Some(4)
        }
    );
}

#[test]
fn comparison_b5_original_market_origin_binds_full_members_and_actual_m2_observation() {
    let (mut input, inv) = fixture();
    group_origin(&mut input);
    let out = compute(&input, &inv);
    value(&out, 1, "1");
    assert_eq!(out.counts.matched_groups, 2);
    for case in 0..4 {
        let mut changed = input.clone();
        match case {
            0 => {
                changed.observation.members.pop();
            }
            1 => {
                changed.observation.source_observation_ids =
                    vec![content_hash(&"wrong-row").unwrap()]
            }
            2 => changed.observation.omitted_name_hints = 1,
            3 => changed.window.as_mut().unwrap().run.id = Uuid::from_u128(99),
            _ => unreachable!(),
        }
        assert_eq!(
            group_features(&changed, &inv, &ComparisonRules::baseline())
                .unwrap_err()
                .field,
            "comparison_group_original_observation"
        );
    }
}

#[test]
fn comparison_b5_full_inventories_cannot_shrink_drop_duplicate_or_replace_members() {
    let (input, inv) = fixture();
    for case in 0..7 {
        let mut changed = input.clone();
        let w = changed.window.as_mut().unwrap();
        match case {
            0 => {
                w.groups.pop();
            }
            1 => {
                w.groups.swap(0, 1);
            }
            2 => {
                w.groups[1] = w.groups[0].clone();
            }
            3 => {
                w.member_features.as_mut().unwrap().pop();
            }
            4 => {
                w.member_features.as_mut().unwrap().swap(0, 1);
            }
            5 => {
                w.groups[0].members.pop();
            }
            6 => {
                w.member_features.as_mut().unwrap()[0].security_id = "000099.SZ".into();
            }
            _ => unreachable!(),
        }
        assert!(
            group_features(&changed, &inv, &ComparisonRules::baseline()).is_err(),
            "case {case}"
        );
    }
}

#[test]
fn comparison_b5_group_graph_analytics_and_projection_corruption_are_errors() {
    let (input, inv) = fixture();
    for case in 0..9 {
        let mut changed = input.clone();
        let w = changed.window.as_mut().unwrap();
        match case {
            0 => w.groups[0].density = "0.1".into(),
            1 => w.groups[0].weakest_edge = "1.1".into(),
            2 => w.groups[0].edge_count = 0,
            3 => w.groups[0].bridges = 100,
            4 => w.graph.null.completed -= 1,
            5 => w.graph.compared_pairs -= 1,
            6 => w.projection.links.pop().map(|_| ()).unwrap(),
            7 => w.graph.null.maxima[0] = "NaN".into(),
            8 => w.rule_hash = content_hash(&"other-rules").unwrap(),
            _ => unreachable!(),
        }
        assert!(
            group_features(&changed, &inv, &ComparisonRules::baseline()).is_err(),
            "case {case}"
        );
    }
}

#[test]
fn comparison_b5_future_report_residual_training_or_changed_scope_never_enters_features() {
    let (input, inv) = fixture();
    for case in 0..6 {
        let mut changed = input.clone();
        let w = changed.window.as_mut().unwrap();
        match case {
            0 => w.run.as_of += Duration::seconds(1),
            1 => w.member_features.as_mut().unwrap()[0].session_date += Duration::days(1),
            2 => w.member_features.as_mut().unwrap()[0].residuals[0].date += Duration::days(1),
            3 => {
                w.member_features.as_mut().unwrap()[0].residuals[0]
                    .fit
                    .as_mut()
                    .unwrap()
                    .training_to = w.run.session_date
            }
            4 => w.report_id = Uuid::from_u128(99),
            5 => w.run.session_date -= Duration::days(1),
            _ => unreachable!(),
        }
        assert!(
            group_features(&changed, &inv, &ComparisonRules::baseline()).is_err(),
            "case {case}"
        );
    }
}

#[test]
fn comparison_b5_source_identity_future_availability_and_numeric_failure_are_explicit() {
    let (input, inv) = fixture();
    for case in 0..5 {
        let (mut changed, mut inv) = (input.clone(), inv.clone());
        source_change(&mut changed, &mut inv, |s| match case {
            0 => s.source_as_of += Duration::seconds(1),
            1 => {
                s.known_at = TimeEvidence::Unverified {
                    at: s.source_as_of + Duration::seconds(1),
                    reason: "later".into(),
                }
            }
            2 => {
                s.known_at = TimeEvidence::Unverified {
                    at: s.source_as_of - Duration::seconds(1),
                    reason: "false_early".into(),
                }
            }
            3 => s.family = ResearchFeatureFamily::News,
            4 => s.provenance = Provenance::Source,
            _ => unreachable!(),
        });
        assert!(
            group_features(&changed, &inv, &ComparisonRules::baseline()).is_err(),
            "case {case}"
        );
    }
    let mut changed = input.clone();
    changed
        .window
        .as_mut()
        .unwrap()
        .member_features
        .as_mut()
        .unwrap()[0]
        .residuals[0]
        .z = Some("NaN".into());
    assert!(group_features(&changed, &inv, &ComparisonRules::baseline()).is_err());
    let mut changed = input;
    for f in changed
        .window
        .as_mut()
        .unwrap()
        .member_features
        .as_mut()
        .unwrap()
    {
        f.residuals[0].z = Some(Decimal::MAX.to_string());
    }
    assert_eq!(
        group_features(&changed, &inv, &ComparisonRules::baseline())
            .unwrap_err()
            .code,
        "numeric_overflow"
    );
}

#[test]
fn comparison_b5_candidate_without_mapping_does_not_inherit_group_name() {
    let (mut input, inv) = fixture();
    input.observation.members = vec!["TEST.000005.SZ".into()];
    for group in &mut input.window.as_mut().unwrap().groups {
        group.name = Some("看起来相同的热门题材".into());
    }
    refresh(&mut input, &inv);
    let out = compute(&input, &inv);
    assert_eq!(out.counts.matched_groups, 0);
    assert!(matches!(
        out.cells[0].value,
        ComparisonFeatureValue::KnownAbsence { .. }
    ));
}

#[test]
fn comparison_b5_capacity_limits_are_checked_before_invalid_material_is_processed() {
    let (input, inv) = fixture();
    for case in 0..4 {
        let mut changed = input.clone();
        let w = changed.window.as_mut().unwrap();
        match case {
            0 => w.expected_groups = 1025,
            1 => w.run.security_count = 10001,
            2 => w.graph.null.requested = 10000,
            3 => {
                let f = &mut w.member_features.as_mut().unwrap()[0];
                f.residuals = vec![f.residuals[0].clone(); 61];
            }
            _ => unreachable!(),
        }
        assert!(
            group_features(&changed, &inv, &ComparisonRules::baseline()).is_err(),
            "case {case}"
        );
    }
}

#[test]
fn comparison_b5_complete_discovery_cannot_exceed_original_graph_candidate_limit() {
    let (mut input, inv) = fixture();
    let w = input.window.as_mut().unwrap();
    w.groups.clear();
    w.expected_groups = 0;
    w.member_features = Some(vec![]);
    w.run.security_count = 1025;
    w.graph.candidate_count = 1025;
    w.graph.null.universe_size = 1025;
    w.graph.possible_pairs = 1025 * 1024 / 2;
    w.graph.compared_pairs = w.graph.possible_pairs;
    refresh(&mut input, &inv);
    assert!(group_features(&input, &inv, &ComparisonRules::baseline()).is_err());
}

#[test]
fn comparison_b5_unmatched_group_member_failure_does_not_remove_matching_group_features() {
    let (mut input, inv) = fixture();
    let w = input.window.as_mut().unwrap();
    let mut group = w
        .groups
        .iter()
        .find(|g| g.members.len() == 3)
        .unwrap()
        .clone();
    group.members = (6..=8).map(code).collect();
    group.status = "unvalidated_candidate".into();
    w.groups.push(group);
    w.expected_groups = 3;
    let features = w.member_features.as_mut().unwrap();
    let mut original = features[0].clone();
    original.residuals.clear();
    original.graph_qualified = false;
    for i in 6..=8 {
        let mut f = original.clone();
        f.security_id = code(i);
        features.push(f);
    }
    w.run.security_count = 8;
    w.graph.candidate_count = 7;
    w.graph.null.universe_size = 8;
    w.graph.possible_pairs = 21;
    w.graph.compared_pairs = 21;
    refresh(&mut input, &inv);
    let out = compute(&input, &inv);
    value(&out, 4, "3");
    assert_eq!(out.counts.matched_groups, 2);
    assert_eq!(out.window.unwrap().original_groups, 3);
    assert_eq!(
        out.cells[0].coverage,
        ComparisonFeatureCoverage {
            covered: 3,
            expected: Some(3)
        }
    );
}

#[test]
fn comparison_b5_not_evaluated_cannot_hide_completed_null_trials() {
    let (mut input, inv) = fixture();
    let w = input.window.as_mut().unwrap();
    w.graph.null.status = "not_evaluated".into();
    for g in &mut w.groups {
        g.status = "unvalidated_candidate".into();
    }
    refresh(&mut input, &inv);
    assert!(group_features(&input, &inv, &ComparisonRules::baseline()).is_err());
    let w = input.window.as_mut().unwrap();
    w.graph.null.completed = 0;
    w.graph.null.maxima.clear();
    refresh(&mut input, &inv);
    value(&compute(&input, &inv), 6, "1");
}

#[test]
fn comparison_b5_original_analytic_rounding_and_signed_zero_are_preserved() {
    let (mut input, inv) = fixture();
    for v in [
        -0.0,
        -0.0000000000001,
        0.0000000000001,
        1.2345678901235,
        -1.2345678901235,
    ] {
        let original = crate::domain::market_numeric::store(v).unwrap();
        for f in input
            .window
            .as_mut()
            .unwrap()
            .member_features
            .as_mut()
            .unwrap()
        {
            f.residuals[0].z = Some(original.clone());
        }
        let out = compute(&input, &inv);
        value(&out, 4, &n::store(n::number(&original).unwrap().abs()));
    }
}
