//! Synthetic classification arithmetic; opaque publication binding is checked by existing PG flows.
use super::*;
use crate::{
    application::{
        comparison_feature_range::ComparisonFeatureDayReceipt,
        validation_product_catalog::ValidationCatalogScope,
        validation_strata_population::ValidationStrataHistory,
    },
    domain::{
        comparison_features::{
            ComparisonFeatureCell, ComparisonFeatureContext, ComparisonFeatureCoverage,
            ComparisonFeatureValue,
        },
        error::DomainError,
        record::Provenance,
        research_partitions::ResearchStage,
        time::Mode,
        validation_dependency_graph::{
            DependencyGraphSource, connect_dependency_graph,
            tests::{facts, hash},
        },
        validation_dependency_projection::ValidationDependencyFacts,
        validation_dependency_scopes::prepare_dependency_scopes,
    },
};
use std::sync::atomic::{AtomicUsize, Ordering};

type Summaries = (
    Vec<Option<BTreeMap<Purpose, ValidationStrataSummary>>>,
    Vec<ValidationStrataScope>,
);

struct Fixture {
    hashes: [String; 3],
    facts: [ValidationDependencyFacts; 3],
    days: [Vec<ValidationStrataDayReference>; 3],
    rows: [Vec<ValidationStrataRow>; 3],
}
impl Fixture {
    fn new() -> Self {
        let a = facts(1, &[(2, 11, &["A"]), (1, 25, &["D"])]);
        let mut bridge = facts(2, &[(1, 18, &["A", "D"])]);
        bridge.rows[0].isolation.stage = Some(ResearchStage::Train);
        let mut b = facts(3, &[(1, 11, &["A"]), (1, 30, &["E"])]);
        b.rows[0].observation_id = a.rows[0].observation_id.clone();
        let facts = [a, bridge, b];
        let mut result = Self {
            hashes: [hash("main-early"), hash("window"), hash("main-late")],
            facts,
            days: std::array::from_fn(|_| vec![]),
            rows: std::array::from_fn(|_| vec![]),
        };
        for (s, facts) in result.facts.iter().enumerate() {
            for row in &facts.rows {
                let i = row.ordinal;
                let unknown = s == 0 && i == 0;
                let band = if s == 2 {
                    Band::High
                } else {
                    [Band::Low, Band::Middle, Band::High][i]
                };
                result.days[s].push(ValidationStrataDayReference {
                    original: ComparisonFeatureDayReceipt {
                        ordinal: i,
                        candidate_day_hash: hash("day-candidate"),
                        context: ComparisonFeatureContext {
                            trigger_at: row.isolation.interval.trigger_at,
                            mode: Mode::Exploratory,
                            provenance: Provenance::Synthetic,
                        },
                        candidates: 1,
                        source_material_hashes: BTreeMap::new(),
                        content_hash: hash("original-day"),
                    },
                    classification_hash: hash("classified-day"),
                    market: ComparisonFeatureCell {
                        key: "market_proxy_momentum_5".into(),
                        value: ComparisonFeatureValue::Observed { value: "0".into() },
                        coverage: ComparisonFeatureCoverage {
                            covered: 5,
                            expected: Some(5),
                        },
                        sources: vec![],
                    },
                    market_band: band,
                    historical: std::array::from_fn(|_| ValidationStrataHistory {
                        band: Band::Unknown,
                        status: "unsupported".into(),
                        reason: "original_history_unavailable".into(),
                        original_capability: None,
                    }),
                    candidates: vec![ValidationStrataCandidate {
                        sample_id: row.sample_id.clone(),
                        snapshot_id: row.snapshot_id.clone(),
                        members_hash: hash("members"),
                        population_member: true,
                        member_count: 3,
                        observed_amounts: if unknown { 1 } else { 3 },
                        liquidity: if unknown { Band::Unknown } else { band },
                        liquidity_reason: unknown
                            .then(|| "incomplete_original_member_amounts".into()),
                        numerical_error: None,
                        missing_member_reasons: if unknown {
                            BTreeMap::from([("original_member_amount_missing".into(), 2)])
                        } else {
                            BTreeMap::new()
                        },
                    }],
                });
                result.rows[s].push(ValidationStrataRow {
                    ordinal: i,
                    original_row_hash: hash(&format!("row-{s}-{i}")),
                    day_ordinal: i,
                    candidate_ordinal: 0,
                    purpose: Purpose::from_stage(row.isolation.stage),
                    known_label: !unknown,
                    partition_eligible: true,
                    original_group_id: facts.groups[row.combined_group].original_group_id.clone(),
                });
            }
        }
        result
    }
    fn stage(&mut self, s: usize, row: usize, stage: Option<ResearchStage>) {
        self.facts[s].rows[row].isolation.stage = stage;
        self.rows[s][row].purpose = Purpose::from_stage(stage);
    }
    fn run(
        &self,
        failed: [bool; 3],
        held: usize,
        visits: &mut usize,
        check: Check<'_>,
    ) -> Result<Summaries> {
        let declarations = scopes(failed);
        let inputs: Vec<_> = (0..3)
            .map(|s| {
                (!failed[s]).then_some(Input {
                    source_hash: &self.hashes[s],
                    rows: &self.rows[s],
                    days: &self.days[s],
                })
            })
            .collect();
        if failed.iter().any(|f| *f) {
            return state::summarize(&declarations, &inputs, None, held, visits, check);
        }
        let original: Vec<_> = (0..3)
            .map(|s| DependencyGraphSource {
                source_hash: &self.hashes[s],
                facts: &self.facts[s],
            })
            .collect();
        let graph = connect_dependency_graph(&original, 0, &|| Ok::<_, DomainError>(()))?;
        let scope =
            prepare_dependency_scopes(&original, &[0, 2], &graph, 0, &|| Ok::<_, DomainError>(()))?;
        let facts: Vec<_> = self.facts.iter().collect();
        state::summarize(
            &declarations,
            &inputs,
            Some(&OriginalGraph {
                facts: &facts,
                graph: &graph,
                scopes: &scope,
            }),
            held,
            visits,
            check,
        )
    }
}
fn scopes(failed: [bool; 3]) -> Vec<ValidationCatalogScope> {
    let inputs = [vec![0, 2], vec![0], vec![0], vec![1], vec![], vec![2]];
    inputs
        .into_iter()
        .enumerate()
        .map(|(i, input_sources)| ValidationCatalogScope {
            scope: if i == 0 {
                ValidationHypothesisScope::MainTests {}
            } else {
                ValidationHypothesisScope::ScenarioTest {
                    scenario_id: format!("scope-{i}"),
                }
            },
            failed_input_sources: input_sources
                .iter()
                .copied()
                .filter(|s| failed[*s])
                .collect(),
            input_sources,
            no_alternative_selected: i == 4,
            contrasts: vec![],
        })
        .collect()
}
fn bucket(
    s: &ValidationStrataSummary,
    dimension: Dimension,
    band: Band,
) -> &ValidationStrataCounts {
    &s.buckets
        .iter()
        .find(|b| b.dimension == dimension && b.band == band)
        .unwrap()
        .counts
}
fn encoded(value: &impl Serialize) -> Vec<u8> {
    serde_json::to_vec(value).unwrap()
}

#[test]
fn complete_graph_keeps_non_test_bridge_and_fixed_unknown_representative() {
    let f = Fixture::new();
    let (raw, scopes) = f.run([false; 3], 0, &mut 0, &|| Ok(())).unwrap();
    let main = scopes[0].test.as_ref().unwrap();
    assert_eq!(scopes[0].complete_physical_rows, Some(5));
    let d = main.total.dependencies.as_ref().unwrap();
    assert_eq!(
        (
            d.physical_rows,
            d.representative_rows,
            d.duplicate_rows,
            d.groups.len()
        ),
        (5, 4, 1, 2)
    );
    let share = d.largest_group_share.as_ref().unwrap();
    assert_eq!((share.numerator, share.denominator), (3, 4));
    let represented = main.total.represented.as_ref().unwrap();
    assert_eq!(
        (
            represented.rows.known_labels,
            represented.rows.unknown_labels
        ),
        (3, 1)
    );
    let high = bucket(main, Dimension::Market, Band::High);
    assert_eq!(
        (
            high.physical.rows.registered,
            high.represented.as_ref().unwrap().rows.registered
        ),
        (3, 2)
    );
    let unknown = bucket(main, Dimension::Liquidity, Band::Unknown);
    assert_eq!(
        (
            unknown.physical.rows.registered,
            unknown.represented.as_ref().unwrap().rows.registered
        ),
        (1, 1)
    );
    // The unknown original still owns its missing member evidence; later known duplicates cannot replace it.
    assert_eq!(
        represented.missing_member_reasons["original_member_amount_missing"],
        2
    );
    assert_eq!(
        (represented.members, represented.observed_amounts),
        (12, 10)
    );
    assert_eq!(
        raw[1].as_ref().unwrap()[&Purpose::TrainDiagnostic]
            .total
            .physical
            .rows
            .registered,
        1
    );
    assert_eq!(scopes[3].complete_physical_rows, Some(0)); // Bridge is diagnostic, not a Test sample.
}

#[test]
fn every_purpose_and_empty_band_retains_original_denominators() {
    let mut f = Fixture::new();
    f.stage(0, 1, Some(ResearchStage::Train));
    f.stage(0, 2, Some(ResearchStage::Tune));
    f.stage(1, 0, Some(ResearchStage::Calibration));
    f.stage(2, 0, None);
    f.rows[0][1].partition_eligible = false;
    f.facts[0].rows[1].isolation.partition_eligible = false;
    f.days[0][1].candidates[0].population_member = false;
    f.facts[0].rows[1].isolation.interval.population_member = false;
    let (raw, _) = f.run([false; 3], 0, &mut 0, &|| Ok(())).unwrap();
    let mut all = BTreeMap::new();
    for source in raw.iter().flatten() {
        assert_eq!(source.len(), 5);
        for (purpose, summary) in source {
            *all.entry(*purpose).or_insert(0) += summary.total.physical.rows.registered;
            assert_eq!(summary.buckets.len(), 10);
            for dimension in Dimension::ALL {
                let buckets: Vec<_> = summary
                    .buckets
                    .iter()
                    .filter(|b| b.dimension == dimension)
                    .collect();
                assert_eq!(
                    buckets
                        .iter()
                        .map(|b| b.counts.physical.rows.registered)
                        .sum::<usize>(),
                    summary.total.physical.rows.registered
                );
                assert_eq!(
                    buckets
                        .iter()
                        .map(|b| b.counts.physical.rows.unknown_labels)
                        .sum::<usize>(),
                    summary.total.physical.rows.unknown_labels
                );
            }
        }
    }
    assert_eq!(Purpose::ALL.map(|p| all[&p]), [1, 1, 1, 2, 1]);
    let train = &raw[0].as_ref().unwrap()[&Purpose::TrainDiagnostic]
        .total
        .physical
        .rows;
    assert_eq!(
        (train.registered, train.population, train.partition_eligible),
        (1, 0, 0)
    );
}

#[test]
fn threshold_reuses_original_test_without_inflating_main_and_unselected_has_no_zero_population() {
    let (_, scopes) = Fixture::new()
        .run([false; 3], 0, &mut 0, &|| Ok(()))
        .unwrap();
    assert_eq!(scopes.len(), 6);
    assert_eq!(scopes[1].input_sources, scopes[2].input_sources);
    assert_eq!(scopes[1].test, scopes[2].test);
    assert_eq!(scopes[0].complete_physical_rows, Some(5));
    assert!(scopes[4].test.is_none());
    assert!(scopes[4].complete_physical_rows.is_none());
    assert!(scopes[4].no_alternative_selected);
}

#[test]
fn failed_sensitivity_keeps_main_counts_but_disables_all_group_claims() {
    let (raw, scopes) = Fixture::new()
        .run([false, true, false], 0, &mut 0, &|| Ok(()))
        .unwrap();
    assert!(raw[1].is_none());
    assert_eq!(scopes[0].complete_physical_rows, Some(5));
    assert_eq!(scopes[3].failed_input_sources, [1]);
    assert_eq!(scopes[3].complete_physical_rows, None);
    assert!(
        scopes[3]
            .test
            .as_ref()
            .unwrap()
            .buckets
            .iter()
            .all(|b| b.availability == ValidationStrataAvailability::IncompleteOriginalSources)
    );
    assert!(
        scopes[0]
            .test
            .as_ref()
            .unwrap()
            .buckets
            .iter()
            .all(|b| b.availability != ValidationStrataAvailability::IncompleteOriginalSources)
    );
    for summary in scopes.iter().filter_map(|s| s.test.as_ref()) {
        assert!(summary.total.dependencies.is_none());
        assert!(summary.total.represented.is_none());
        assert!(
            summary
                .buckets
                .iter()
                .all(|b| b.counts.dependencies.is_none())
        );
    }
    assert_eq!(
        scopes[3]
            .test
            .as_ref()
            .unwrap()
            .total
            .physical
            .rows
            .registered,
        0
    );
}

#[test]
fn failed_main_retains_subtotal_and_all_failed_is_not_complete_empty() {
    let f = Fixture::new();
    for failed in [[true, false, false], [true; 3]] {
        let (_, scopes) = f.run(failed, 0, &mut 0, &|| Ok(())).unwrap();
        let main = &scopes[0];
        assert_eq!(main.complete_physical_rows, None);
        assert_eq!(
            main.test.as_ref().unwrap().total.physical.rows.registered,
            if failed[2] { 0 } else { 2 }
        );
        assert!(main.test.as_ref().unwrap().total.dependencies.is_none());
        assert_eq!(
            scopes[1].failed_input_sources,
            scopes[2].failed_input_sources
        );
    }
}

#[test]
fn zero_published_sources_keep_empty_categories_and_verified_zero_groups() {
    let mut f = Fixture::new();
    for i in 0..3 {
        f.facts[i] = facts(i + 1, &[]);
        f.rows[i].clear();
        f.days[i].truncate(1);
        f.days[i][0].candidates.clear();
        f.days[i][0].original.candidates = 0;
    }
    let (raw, scopes) = f.run([false; 3], 0, &mut 0, &|| Ok(())).unwrap();
    for s in scopes.iter().filter(|s| !s.no_alternative_selected) {
        assert_eq!(s.complete_physical_rows, Some(0));
        let total = &s.test.as_ref().unwrap().total;
        assert_eq!(total.dependencies.as_ref().unwrap().groups.len(), 0);
        assert_eq!(total.represented.as_ref().unwrap().rows.registered, 0);
    }
    assert!(raw.iter().all(|s| s.as_ref().unwrap().len() == 5));
    f.days[0][0].historical[0].status = "available".into();
    assert!(f.run([false; 3], 0, &mut 0, &|| Ok(())).is_err());
}

#[test]
fn mismatched_original_group_sample_stage_and_representative_are_rejected() {
    for case in 0..5 {
        let mut f = Fixture::new();
        match case {
            0 => f.rows[0][0].original_group_id = hash("wrong"),
            1 => f.days[0][0].candidates[0].sample_id = hash("wrong"),
            2 => f.rows[0][0].purpose = Purpose::TrainDiagnostic,
            3 => f.rows[0][0].partition_eligible = false,
            _ => f.rows[0][0].ordinal = 1,
        }
        assert!(f.run([false; 3], 0, &mut 0, &|| Ok(())).is_err(), "{case}");
    }
}

#[test]
fn market_liquidity_errors_and_historical_gaps_do_not_shrink_denominators() {
    let mut f = Fixture::new();
    f.days[0][0].market_band = Band::Unknown;
    f.days[0][0].market.value = ComparisonFeatureValue::Missing {
        reason: "short_history".into(),
    };
    f.days[0][0].candidates[0].numerical_error =
        Some(DomainError::new("overflow", "total", "synthetic overflow"));
    let (_, scopes) = f.run([false; 3], 0, &mut 0, &|| Ok(())).unwrap();
    let main = scopes[0].test.as_ref().unwrap();
    let unknown = bucket(main, Dimension::Market, Band::Unknown);
    assert_eq!(unknown.physical.rows.unknown_labels, 1);
    assert_eq!(
        unknown.physical.market_unavailable_reasons["short_history"],
        1
    );
    assert_eq!(unknown.physical.numerical_failures, 1);
    for b in main
        .buckets
        .iter()
        .filter(|b| b.availability == ValidationStrataAvailability::UnsupportedOriginalHistory)
    {
        assert_eq!(b.band, Band::Unknown);
        assert_eq!(b.counts.physical.rows.registered, 5);
        assert_eq!(b.counts.represented.as_ref().unwrap().rows.registered, 4);
    }
}

#[test]
fn shared_space_visits_and_final_cancellation_reject_without_mutating_inputs() {
    let f = Fixture::new();
    let before = encoded(&(&f.facts, &f.days, &f.rows));
    let calls = AtomicUsize::new(0);
    let mut visits = 101;
    let expected = f
        .run([false; 3], 0, &mut visits, &|| {
            calls.fetch_add(1, Ordering::SeqCst);
            Ok(())
        })
        .unwrap();
    assert!(visits > 101);
    let work = visits - 101;
    let last = calls.load(Ordering::SeqCst) - 1;
    calls.store(0, Ordering::SeqCst);
    assert!(
        f.run([false; 3], 0, &mut 101, &|| {
            if calls.fetch_add(1, Ordering::SeqCst) == last {
                Err(super::super::error::AppError::WorkTimeout)
            } else {
                Ok(())
            }
        })
        .is_err()
    );
    assert!(
        f.run(
            [false; 3],
            ValidationRules::baseline().maximum_frozen_bytes,
            &mut 0,
            &|| Ok(())
        )
        .is_err()
    );
    assert!(
        f.run(
            [false; 3],
            0,
            &mut ValidationRules::baseline().maximum_visits,
            &|| Ok(())
        )
        .is_err()
    );
    let repeated = f.run([false; 3], 0, &mut visits, &|| Ok(())).unwrap();
    assert_eq!(encoded(&expected), encoded(&repeated));
    assert_eq!(encoded(&(&f.facts, &f.days, &f.rows)), before);
    let mut last_prefix = ValidationRules::baseline().maximum_visits - work;
    assert_eq!(
        encoded(&f.run([false; 3], 0, &mut last_prefix, &|| Ok(())).unwrap()),
        encoded(&expected)
    );
    assert_eq!(last_prefix, ValidationRules::baseline().maximum_visits);
    assert!(
        f.run([false; 3], 0, &mut (last_prefix - work + 1), &|| Ok(()))
            .is_err()
    );
    let (mut good, mut bad) = (0, ValidationRules::baseline().maximum_frozen_bytes);
    while bad - good > 1 {
        let middle = good + (bad - good) / 2;
        if f.run([false; 3], middle, &mut 0, &|| Ok(())).is_ok() {
            good = middle;
        } else {
            bad = middle;
        }
    }
    assert_eq!(
        encoded(&f.run([false; 3], good, &mut 0, &|| Ok(())).unwrap()),
        encoded(&expected)
    );
    assert!(f.run([false; 3], bad, &mut 0, &|| Ok(())).is_err());
}
