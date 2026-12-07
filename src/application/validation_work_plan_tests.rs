//! Synthetic scheduling arithmetic. Actual input binding is exercised in reused original PG flows.
use super::super::{
    validation_product_catalog::ValidationCatalogMetricRule,
    validation_strata_inventory::{
        ValidationStrataAvailability, ValidationStrataBucket, ValidationStrataDenominators,
        ValidationStrataSummary,
    },
};
use super::*;
use crate::domain::{
    validation_dependency_scopes::{
        ValidationDependencyGroupCount, ValidationDependencyScopeCounts, ValidationDependencyShare,
    },
    validation_hypotheses::ValidationHypothesisScope,
};
use ValidationCatalogProduct as P;
use ValidationStatisticsWork as W;
use ValidationStratumBand as B;
use std::sync::atomic::{AtomicUsize, Ordering};

fn ok() -> Result<()> {
    Ok(())
}
fn counts(rows: usize, complete: bool) -> ValidationStrataCounts {
    let mut physical = ValidationStrataDenominators::default();
    physical.rows.registered = rows;
    physical.rows.known_labels = rows;
    ValidationStrataCounts {
        physical: physical.clone(),
        represented: complete.then_some(physical),
        dependencies: complete.then_some(ValidationDependencyScopeCounts {
            physical_rows: rows,
            representative_rows: rows,
            duplicate_rows: 0,
            groups: (0..rows)
                .step_by(4)
                .enumerate()
                .map(|(group_index, first)| ValidationDependencyGroupCount {
                    group_index,
                    rows: (rows - first).min(4),
                })
                .collect(),
            largest_group_share: (rows > 0).then_some(ValidationDependencyShare {
                numerator: rows.min(4),
                denominator: rows,
            }),
        }),
    }
}
struct Fixture {
    products: Vec<P>,
    scopes: Vec<ValidationCatalogScope>,
    strata: Vec<ValidationStrataScope>,
    metrics: Vec<ValidationCatalogMetricRule>,
    sources: Vec<Source>,
    thresholds: Vec<Threshold>,
    common: bool,
    complete: bool,
}
impl Fixture {
    fn new(rows: usize, complete: bool, unselected: bool) -> Self {
        let mut f = Self {
            products: vec![],
            scopes: vec![],
            strata: vec![],
            metrics: ValidationCatalogMetric::ALL
                .into_iter()
                .map(|metric| ValidationCatalogMetricRule {
                    metric,
                    applicability: ValidationCatalogApplicability::PendingOriginalEvaluation,
                })
                .collect(),
            sources: vec![if complete {
                Source::Published {
                    rows: rows.max(129),
                    days: vec![rows],
                    pages: (0..rows.max(129))
                        .step_by(128)
                        .map(|first| (first, (rows.max(129) - first).min(128)))
                        .collect(),
                }
            } else {
                Source::Failed
            }],
            thresholds: vec![Threshold {
                scope_index: 2,
                source_index: 0,
            }],
            common: true,
            complete,
        };
        for index in 0..(3 + usize::from(unselected)) {
            let no_alternative = index == 3;
            let scope = if index == 0 {
                ValidationHypothesisScope::MainTests {}
            } else {
                ValidationHypothesisScope::ScenarioTest {
                    scenario_id: format!("scenario-{index}"),
                }
            };
            let sources = if no_alternative { vec![] } else { vec![0] };
            let failed = if complete || no_alternative {
                vec![]
            } else {
                vec![0]
            };
            f.scopes.push(ValidationCatalogScope {
                scope: scope.clone(),
                input_sources: sources.clone(),
                failed_input_sources: failed.clone(),
                no_alternative_selected: no_alternative,
                contrasts: [
                    ValidationComponent::B1,
                    ValidationComponent::B2,
                    ValidationComponent::B4,
                    ValidationComponent::B5,
                ]
                .into_iter()
                .map(|b| (ValidationComponent::B6, b))
                .collect(),
            });
            let summary = if no_alternative {
                None
            } else {
                let mut buckets = vec![];
                for dimension in ValidationCatalogStratum::ALL {
                    let bands = if matches!(
                        dimension,
                        ValidationCatalogStratum::Market | ValidationCatalogStratum::Liquidity
                    ) {
                        vec![B::Low, B::Middle, B::High, B::Unknown]
                    } else {
                        vec![B::Unknown]
                    };
                    for band in bands {
                        let n = if band == B::Unknown { rows } else { 0 };
                        buckets.push(ValidationStrataBucket {
                            dimension,
                            band,
                            availability: if complete {
                                ValidationStrataAvailability::ClassifiedOriginalRows
                            } else {
                                ValidationStrataAvailability::IncompleteOriginalSources
                            },
                            counts: counts(if complete { n } else { 0 }, complete),
                        });
                    }
                }
                Some(ValidationStrataSummary {
                    total: counts(if complete { rows } else { 0 }, complete),
                    buckets,
                })
            };
            f.strata.push(ValidationStrataScope {
                scope,
                input_sources: sources,
                failed_input_sources: failed,
                no_alternative_selected: no_alternative,
                complete_physical_rows: (complete && !no_alternative).then_some(rows),
                test: summary,
            });
        }
        f.products();
        f
    }
    fn products(&mut self) {
        let mut p = vec![];
        for source_index in 0..self.sources.len() {
            p.extend([
                P::SourceEvaluation { source_index },
                P::SourceRawDiagnostics { source_index },
                P::SourceEvidenceAudit { source_index },
            ]);
            for component in ValidationComponent::ALL {
                p.push(P::Calibration {
                    source_index,
                    component,
                });
            }
        }
        p.push(P::CompleteDependencies);
        for (scope_index, s) in self.scopes.iter().enumerate() {
            for component in ValidationComponent::ALL {
                p.push(P::ComponentTest {
                    scope_index,
                    component,
                });
            }
            for &(candidate, baseline) in &s.contrasts {
                p.push(P::PairedTest {
                    scope_index,
                    candidate,
                    baseline,
                });
            }
            for dimension in ValidationCatalogStratum::ALL {
                p.push(P::StratifiedTest {
                    scope_index,
                    dimension,
                });
            }
            p.push(P::ScopeResult { scope_index });
        }
        for hypothesis_index in 0..4 {
            p.push(P::Hypothesis {
                family_index: 0,
                hypothesis_index,
                scope_index: 0,
                contrast_index: hypothesis_index,
            });
        }
        p.extend([
            P::HolmFamily { family_index: 0 },
            P::ReleaseDecision,
            P::Summary,
        ]);
        self.products = p;
    }
    fn run(
        &self,
        capacity: usize,
        held: usize,
        visits: &mut usize,
        check: Check<'_>,
    ) -> Result<Contents> {
        schedule::build(
            &"a".repeat(64),
            Layout {
                products: &self.products,
                scopes: &self.scopes,
                strata: &self.strata,
                metrics: &self.metrics,
                common_pair_applicable: self.common,
                complete_graph: self.complete,
                sources: &self.sources,
                thresholds: &self.thresholds,
            },
            capacity,
            held,
            visits,
            check,
        )
    }
}

#[test]
fn failed_sensitivity_keeps_successful_source_work_but_blocks_every_independent_test() {
    let mut f = Fixture::new(64, false, false);
    f.sources = vec![
        Source::Published {
            rows: 129,
            days: vec![64],
            pages: vec![(0, 128), (128, 1)],
        },
        Source::Failed,
    ];
    for (scope, strata) in f.scopes.iter_mut().zip(&mut f.strata) {
        scope.failed_input_sources.clear();
        strata.failed_input_sources.clear();
        strata.complete_physical_rows = Some(64);
        let test = strata.test.as_mut().unwrap();
        test.total = counts(64, false);
        for bucket in &mut test.buckets {
            bucket.counts = counts(if bucket.band == B::Unknown { 64 } else { 0 }, false);
        }
    }
    let scope = ValidationHypothesisScope::ScenarioTest {
        scenario_id: "failed-window".into(),
    };
    f.scopes.push(ValidationCatalogScope {
        scope: scope.clone(),
        input_sources: vec![1],
        failed_input_sources: vec![1],
        no_alternative_selected: false,
        contrasts: f.scopes[0].contrasts.clone(),
    });
    let mut failed = Fixture::new(0, false, false).strata.pop().unwrap();
    failed.scope = scope;
    failed.input_sources = vec![1];
    failed.failed_input_sources = vec![1];
    f.strata.push(failed);
    f.products();
    let p = f.run(1015, 0, &mut 0, &ok).unwrap();
    assert_eq!(p.mathematical_batches, 0);
    assert!(p.series.iter().all(|s| s.row_upper_bound.is_none()));
    assert!(
        p.ranges
            .iter()
            .take(33)
            .all(|r| r.complete_physical_rows.is_some())
    );
    assert!(
        p.ranges
            .iter()
            .skip(33)
            .all(|r| r.complete_physical_rows.is_none())
    );
    assert_eq!(
        p.units
            .iter()
            .filter(|u| matches!(u.work, W::Calibration { .. }))
            .count(),
        8
    );
    assert!(
        p.units
            .iter()
            .any(|u| matches!(u.work, W::FailedSource { source_index: 1 }))
    );
    assert!(p.product_units.iter().all(|u| !u.is_empty()));
    // An unrelated failed window blocks global statistics, not this published threshold's audit.
    assert_eq!(
        p.units
            .iter()
            .filter(|u| matches!(u.work, W::ThresholdDetectionPage { .. }))
            .count(),
        2
    );
    assert!(
        !p.units
            .iter()
            .any(|u| matches!(u.work, W::ThresholdFailedSource { .. }))
    );
}
fn encoded(x: &impl Serialize) -> Vec<u8> {
    serde_json::to_vec(x).unwrap()
}

#[test]
fn complete_main_threshold_and_all_buckets_fit_without_dropping_original_products() {
    let f = Fixture::new(64, true, false);
    let p = f.run(1019, 0, &mut 0, &ok).unwrap();
    assert_eq!(p.ranges.len(), 33);
    assert_eq!(p.series.len(), 2508);
    assert_eq!(p.mathematical_batches, 80256);
    assert_eq!(p.units.len(), 505);
    assert_eq!(p.replicate_rows_upper_bound, 3 * 5 * 64 * 76 * 1024);
    assert!(p.product_units.iter().all(|u| !u.is_empty()));
    assert_eq!(
        p.series
            .iter()
            .filter(|s| s.mathematical_batches == 32)
            .count(),
        2508
    );
    assert_eq!(
        p.units
            .iter()
            .filter(|u| matches!(u.work, W::Calibration { .. }))
            .count(),
        8
    );
    assert_eq!(
        p.units
            .iter()
            .filter(|u| matches!(u.work, W::EvaluationPage { .. }))
            .count(),
        2
    );
    assert_eq!(
        p.units
            .iter()
            .filter(|u| matches!(u.work, W::Resampling { .. }))
            .count(),
        314
    );
    assert!(matches!(p.units.last().unwrap().work, W::Summary));
    // A threshold is a distinct mathematical scope even when all original inputs/counts are equal.
    assert_ne!(p.series[0].work_key, p.series[11 * 76].work_key);
    for (i, u) in p.units.iter().enumerate() {
        assert_eq!(u.ordinal, i);
        for &product in &u.products {
            assert!(p.product_units[product].contains(&i));
        }
    }
}

#[test]
fn threshold_has_two_complete_page_passes_before_its_final_scope_result() {
    // The fixture's third scope is the threshold scenario over the same main physical source.
    let f = Fixture::new(64, true, false);
    let p = f.run(1019, 0, &mut 0, &ok).unwrap();
    let units = serde_json::to_value(&p.units).unwrap();
    let work: Vec<_> = units
        .as_array()
        .unwrap()
        .iter()
        .filter_map(|u| {
            let w = &u["work"];
            (w["scope_index"] == 2).then_some(w)
        })
        .collect();
    let kinds: Vec<_> = work.iter().map(|w| w["kind"].as_str().unwrap()).collect();
    assert_eq!(
        kinds,
        [
            "threshold_detection_page",
            "threshold_detection_page",
            "threshold_detection_complete",
            "threshold_delay_page",
            "threshold_delay_page",
            "threshold_delay_complete",
            "scope_result",
        ]
    );
    for positions in [[0, 1], [3, 4]] {
        for (page, position) in positions.into_iter().enumerate() {
            assert_eq!(work[position]["source_index"], 0);
            assert_eq!(work[position]["page_ordinal"], page);
            assert_eq!(work[position]["first_sample"], page * 128);
            assert_eq!(work[position]["samples"], if page == 0 { 128 } else { 1 });
        }
    }
    let complete = p
        .units
        .iter()
        .find(|u| matches!(u.work, W::ThresholdDetectionComplete { scope_index: 2, .. }))
        .unwrap()
        .ordinal;
    let delay_complete = p
        .units
        .iter()
        .find(|u| matches!(u.work, W::ThresholdDelayComplete { scope_index: 2, .. }))
        .unwrap()
        .ordinal;
    for u in &p.units {
        match u.work {
            W::ThresholdDelayPage {
                detection_complete_unit,
                ..
            }
            | W::ThresholdDelayComplete {
                detection_complete_unit,
                ..
            } => {
                assert_eq!(detection_complete_unit, complete);
                assert!(complete < u.ordinal);
            }
            W::ScopeResult {
                scope_index,
                threshold_result_unit,
            } => {
                assert_eq!(
                    threshold_result_unit,
                    (scope_index == 2).then_some(delay_complete)
                );
                assert!(delay_complete < u.ordinal);
            }
            _ => {}
        }
    }
}

#[test]
fn all_thresholds_and_extra_contrasts_keep_their_own_products_without_extra_pair_scans() {
    let mut f = Fixture::new(64, true, false);
    let mut extra = Fixture::new(64, true, false);
    let mut scope = extra.scopes.pop().unwrap();
    let mut strata = extra.strata.pop().unwrap();
    scope.scope = ValidationHypothesisScope::ScenarioTest {
        scenario_id: "threshold-second".into(),
    };
    strata.scope = scope.scope.clone();
    f.scopes.push(scope);
    f.strata.push(strata);
    f.thresholds.push(Threshold {
        scope_index: 3,
        source_index: 0,
    });
    f.scopes[3].contrasts.extend([
        (ValidationComponent::B1, ValidationComponent::B0Historical),
        (ValidationComponent::B0Historical, ValidationComponent::B1),
    ]);
    f.scopes[3].contrasts.sort();
    f.products();
    let p = f.run(1019, 0, &mut 0, &ok).unwrap();
    for (scope_index, contrast_count) in [(2, 4), (3, 6)] {
        let expected: Vec<_> = f
            .products
            .iter()
            .enumerate()
            .filter_map(|(i, p)| match p {
                P::PairedTest { scope_index: s, .. } | P::ScopeResult { scope_index: s }
                    if *s == scope_index =>
                {
                    Some(i)
                }
                _ => None,
            })
            .collect();
        assert_eq!(expected.len(), contrast_count + 1);
        let first: Vec<_> = p.units.iter().filter(|u| matches!(u.work,
            W::ThresholdDetectionPage { scope_index: s, .. } | W::ThresholdDetectionComplete { scope_index: s, .. } if s == scope_index
        )).collect();
        assert_eq!(first.len(), 3); // Two physical pages and one complete result, regardless of pairs.
        for u in first {
            assert_eq!(u.products, expected);
        }
        let second: Vec<_> = p.units.iter().filter(|u| matches!(u.work,
            W::ThresholdDelayPage { scope_index: s, .. } | W::ThresholdDelayComplete { scope_index: s, .. } if s == scope_index
        )).collect();
        assert_eq!(second.len(), 3);
        for u in second {
            assert_eq!(u.products.len(), 1);
            assert_eq!(f.products[u.products[0]], P::ScopeResult { scope_index });
        }
    }
    // The new diagnostics do not rewrite the original mathematical obligations or physical audit.
    f.thresholds.clear();
    let original = f.run(1019, 0, &mut 0, &ok).unwrap();
    assert_eq!(encoded(&p.series), encoded(&original.series));
    assert_eq!(p.mathematical_batches, original.mathematical_batches);
    assert_eq!(
        p.replicate_rows_upper_bound,
        original.replicate_rows_upper_bound
    );
    assert_eq!(p.units.len(), original.units.len() + 12);
    let audit = f
        .products
        .iter()
        .position(|p| *p == P::SourceEvidenceAudit { source_index: 0 })
        .unwrap();
    assert_eq!(p.product_units[audit], original.product_units[audit]);
}

#[test]
fn threshold_binding_rejects_duplicate_out_of_order_wrong_source_and_unselected_scope() {
    for thresholds in [
        vec![
            Threshold {
                scope_index: 2,
                source_index: 0
            };
            2
        ],
        vec![
            Threshold {
                scope_index: 2,
                source_index: 0,
            },
            Threshold {
                scope_index: 1,
                source_index: 0,
            },
        ],
        vec![Threshold {
            scope_index: 0,
            source_index: 0,
        }],
        vec![Threshold {
            scope_index: 3,
            source_index: 0,
        }],
        vec![Threshold {
            scope_index: 2,
            source_index: 1,
        }],
        vec![Threshold {
            scope_index: 99,
            source_index: 0,
        }],
    ] {
        let mut f = Fixture::new(0, true, true);
        f.thresholds = thresholds;
        assert!(f.run(1024, 0, &mut 0, &ok).is_err());
    }
    let mut f = Fixture::new(0, true, false);
    f.scopes[2].failed_input_sources = vec![0];
    assert!(f.run(1024, 0, &mut 0, &ok).is_err());
}

#[test]
fn complete_threshold_pages_reach_the_joint_1024_limit_without_losing_math() {
    let mut f = Fixture::new(64, true, false);
    let first = f.run(1019, 0, &mut 0, &ok).unwrap();
    let pages = 2 + (1019 - first.units.len()) / 3;
    let extra_days = (1019 - first.units.len()) % 3;
    f.sources = vec![Source::Published {
        rows: pages * 128,
        days: vec![64; 1 + extra_days],
        pages: (0..pages).map(|page| (page * 128, 128)).collect(),
    }];
    let at_limit = f.run(1019, 0, &mut 0, &ok).unwrap();
    assert_eq!(at_limit.units.len() + 5, 1024);
    assert_eq!(at_limit.mathematical_batches, first.mathematical_batches);
    assert_eq!(encoded(&at_limit.series), encoded(&first.series));
    let Source::Published { rows, pages, .. } = &mut f.sources[0] else {
        panic!()
    };
    pages.push((*rows, 1));
    *rows += 1;
    assert_eq!(
        f.run(1019, 0, &mut 0, &ok).err().unwrap().code(),
        "capacity_exceeded"
    );
}

#[test]
fn threshold_capacity_vectors_keep_full_original_rows_and_reject_oversized_plans() {
    for rows in [0usize, 129, 1644, 4096, 65536] {
        let mut f = Fixture::new(rows.min(64), true, false);
        let pages = rows.div_ceil(128);
        f.sources = vec![Source::Published {
            rows,
            days: vec![rows],
            pages: (0..rows)
                .step_by(128)
                .map(|first| (first, (rows - first).min(128)))
                .collect(),
        }];
        let start = std::time::Instant::now();
        match f.run(1019, 0, &mut 0, &ok) {
            Ok(p) => {
                assert!(rows < 65536);
                assert_eq!(p.mathematical_batches, 80256);
                let phase_rows = |first| {
                    p.units
                        .iter()
                        .filter_map(|u| match u.work {
                            W::ThresholdDetectionPage { samples, .. } if first => Some(samples),
                            W::ThresholdDelayPage { samples, .. } if !first => Some(samples),
                            _ => None,
                        })
                        .sum::<usize>()
                };
                assert_eq!(phase_rows(true), rows);
                assert_eq!(phase_rows(false), rows);
                assert_eq!(
                    p.units
                        .iter()
                        .filter(|u| matches!(
                            u.work,
                            W::ThresholdDetectionPage { .. } | W::ThresholdDelayPage { .. }
                        ))
                        .count(),
                    2 * pages
                );
                eprintln!(
                    "threshold_capacity_vector {}",
                    serde_json::json!({"rows": rows, "pages": pages, "statistics_units": p.units.len(), "coordination_units": 5, "mathematical_batches": p.mathematical_batches, "plan_millis": start.elapsed().as_millis()})
                );
            }
            Err(e) => {
                assert_eq!(rows, 65536);
                assert_eq!(e.code(), "capacity_exceeded");
                eprintln!(
                    "threshold_capacity_vector {}",
                    serde_json::json!({"rows": rows, "pages": pages, "error": e.code(), "plan_millis": start.elapsed().as_millis()})
                );
            }
        }
    }
}

#[test]
fn every_series_has_one_input_complete_ordered_batches_and_one_later_interval() {
    let f = Fixture::new(3333, true, false);
    let p = f.run(1024, 0, &mut 0, &ok).unwrap();
    let mut inputs = vec![None; p.series.len()];
    let mut next = vec![0; p.series.len()];
    let mut latest = vec![0; p.series.len()];
    let mut finished = vec![false; p.series.len()];
    for u in &p.units {
        match &u.work {
            W::StatisticsInputs {
                series,
                row_upper_bound,
                input_pages_upper_bound,
            } => {
                assert!(series.len() <= 32);
                assert!(*row_upper_bound <= 262144);
                assert_eq!(
                    *row_upper_bound,
                    series
                        .iter()
                        .map(|i| p.series[*i].row_upper_bound.unwrap())
                        .sum::<usize>()
                );
                assert_eq!(
                    *input_pages_upper_bound,
                    series
                        .iter()
                        .map(|i| {
                            let s = &p.series[*i];
                            s.row_upper_bound.unwrap().div_ceil(128)
                                + p.ranges[s.range_index]
                                    .original_groups
                                    .unwrap()
                                    .div_ceil(128)
                        })
                        .sum::<usize>()
                );
                for &i in series {
                    assert!(inputs[i].replace(u.ordinal).is_none());
                }
            }
            W::Resampling {
                spans,
                replicate_rows_upper_bound,
                output_pages,
            } => {
                let n = spans.iter().map(|s| s.batches).sum::<usize>();
                assert!(n <= 256);
                assert!(spans.len() <= 8);
                assert_eq!(*output_pages, n.div_ceil(4));
                assert_eq!(
                    *replicate_rows_upper_bound,
                    spans
                        .iter()
                        .map(|s| p.series[s.series_index].row_upper_bound.unwrap() * 32 * s.batches)
                        .sum::<usize>()
                );
                assert!(*replicate_rows_upper_bound <= 8388608);
                for s in spans {
                    let i = s.series_index;
                    assert!(inputs[i].unwrap() < u.ordinal);
                    assert_eq!(s.first_batch, next[i]);
                    next[i] += s.batches;
                    latest[i] = u.ordinal;
                }
            }
            W::Intervals {
                series,
                observation_rows,
                output_pages,
            } => {
                assert!(series.len() <= 32);
                assert_eq!(
                    *observation_rows,
                    series
                        .iter()
                        .map(|i| p.series[*i].interval_selections * 1024)
                        .sum::<usize>()
                );
                assert_eq!(*output_pages, *observation_rows / 128);
                for &i in series {
                    assert_eq!(next[i], 32);
                    assert!(latest[i] < u.ordinal);
                    assert!(!std::mem::replace(&mut finished[i], true));
                }
            }
            _ => (),
        }
    }
    assert!(finished.into_iter().all(|v| v));
}

#[test]
fn input_pages_keep_numeric_rows_and_complete_group_records_separate() {
    // Four original rows per group: 512 rows / 128 groups need 4 + 1 pages;
    // the next row creates both a fifth row page and a second group page.
    for (rows, groups, pages_per_series) in [(0, 0, 0), (512, 128, 5), (513, 129, 7)] {
        let p = Fixture::new(rows, true, false)
            .run(1024, 0, &mut 0, &ok)
            .unwrap();
        assert_eq!(p.ranges[0].original_groups, Some(groups));
        let W::StatisticsInputs {
            series,
            input_pages_upper_bound,
            ..
        } = &p
            .units
            .iter()
            .find(|u| matches!(u.work, W::StatisticsInputs { .. }))
            .unwrap()
            .work
        else {
            unreachable!()
        };
        assert_eq!(series.len(), 32);
        assert!(series.iter().all(|i| p.series[*i].range_index == 0));
        assert_eq!(*input_pages_upper_bound, 32 * pages_per_series);
    }
}

#[test]
fn failed_empty_and_unselected_ranges_have_distinct_complete_obligations() {
    let fail = Fixture::new(0, false, true)
        .run(1024, 0, &mut 0, &ok)
        .unwrap();
    let mut empty = Fixture::new(0, true, true);
    empty.sources = vec![Source::Published {
        rows: 0,
        days: vec![0],
        pages: vec![],
    }];
    let empty = empty.run(1024, 0, &mut 0, &ok).unwrap();
    assert_eq!(fail.mathematical_batches, 0);
    assert_eq!(empty.mathematical_batches, 80256);
    assert!(fail.series.iter().all(|s| s.row_upper_bound.is_none()));
    assert!(
        empty
            .series
            .iter()
            .take(2508)
            .all(|s| s.row_upper_bound == Some(0))
    );
    assert!(
        empty
            .series
            .iter()
            .skip(2508)
            .all(|s| s.row_upper_bound.is_none() && s.mathematical_batches == 0)
    );
    assert_eq!(fail.ranges.len(), 38);
    assert_eq!(empty.ranges.len(), 38);
    assert_eq!(
        fail.units
            .iter()
            .filter(|u| matches!(u.work, W::FailedSource { .. }))
            .count(),
        1
    );
    assert!(
        !empty
            .units
            .iter()
            .any(|u| matches!(u.work, W::EvaluationPage { .. }))
    );
    assert!(
        empty
            .units
            .iter()
            .any(|u| matches!(u.work, W::OriginalDay { candidates: 0, .. }))
    );
    assert!(fail.product_units.iter().all(|v| !v.is_empty()));
    assert!(empty.product_units.iter().all(|v| !v.is_empty()));
    let failed = fail
        .units
        .iter()
        .find(|u| {
            matches!(
                u.work,
                W::ThresholdFailedSource {
                    scope_index: 2,
                    source_index: 0
                }
            )
        })
        .unwrap();
    assert_eq!(failed.products.len(), 5);
    assert!(fail.units.iter().any(|u| matches!(u.work, W::ScopeResult { scope_index: 2, threshold_result_unit: Some(i) } if i == failed.ordinal)));
    assert!(!fail.units.iter().any(|u| matches!(
        u.work,
        W::ThresholdDetectionComplete { .. }
            | W::ThresholdDelayComplete { .. }
            | W::ThresholdDetectionPage { .. }
            | W::ThresholdDelayPage { .. }
    )));
    assert!(!empty.units.iter().any(|u| matches!(
        u.work,
        W::ThresholdDetectionPage { .. }
            | W::ThresholdDelayPage { .. }
            | W::ThresholdFailedSource { .. }
    )));
    assert_eq!(
        empty
            .units
            .iter()
            .filter(|u| matches!(
                u.work,
                W::ThresholdDetectionComplete { .. } | W::ThresholdDelayComplete { .. }
            ))
            .count(),
        2
    );
}

#[test]
fn applicability_and_detector_keep_all_series_without_fabricating_math() {
    for non_continuous in [true, false] {
        let mut f = Fixture::new(32, true, false);
        f.common = false;
        for m in &mut f.metrics {
            let continuous = matches!(
                m.metric,
                ValidationCatalogMetric::MeanAbsoluteError
                    | ValidationCatalogMetric::MeanSquaredError
                    | ValidationCatalogMetric::MeanBias
            );
            if non_continuous == continuous {
                m.applicability = if non_continuous {
                    ValidationCatalogApplicability::NotContinuousResponse
                } else {
                    ValidationCatalogApplicability::NoDeclaredEvent
                };
            }
        }
        let p = f.run(1024, 0, &mut 0, &ok).unwrap();
        assert_eq!(p.series.len(), 2508);
        for s in &p.series {
            if matches!(s.subject, ValidationSeriesSubject::Pair { .. })
                || s.applicability != ValidationCatalogApplicability::PendingOriginalEvaluation
            {
                assert_eq!(s.mathematical_batches, 0);
            } else {
                assert_eq!(s.mathematical_batches, 32);
            }
        }
        assert!(p.product_units.iter().all(|v| !v.is_empty()));
    }
}

#[test]
fn extra_contrast_is_retained_in_its_exact_scope_and_all_strata() {
    let mut f = Fixture::new(16, true, false);
    f.scopes[0]
        .contrasts
        .push((ValidationComponent::B2, ValidationComponent::B1));
    f.products();
    let p = f.run(1024, 0, &mut 0, &ok).unwrap();
    let selected: Vec<_> = p
        .series
        .iter()
        .filter(|s| {
            s.subject
                == ValidationSeriesSubject::Pair {
                    candidate: ValidationComponent::B2,
                    baseline: ValidationComponent::B1,
                }
        })
        .collect();
    assert_eq!(selected.len(), 11 * 5);
    assert!(
        selected
            .iter()
            .all(|s| p.ranges[s.range_index].scope_index == 0)
    );
    assert_eq!(p.mathematical_batches, (2508 + 55) * 32);
}

#[test]
fn exact_joint_unit_limit_rejects_one_extra_required_page_without_truncation() {
    let mut f = Fixture::new(64, true, false);
    let first = f.run(1019, 0, &mut 0, &ok).unwrap();
    assert!(f.run(first.units.len(), 0, &mut 0, &ok).is_ok());
    assert!(f.run(first.units.len() - 1, 0, &mut 0, &ok).is_err());
    f.sources = vec![Source::Published {
        rows: 257,
        days: vec![64],
        pages: vec![(0, 128), (128, 128), (256, 1)],
    }];
    assert!(f.run(first.units.len(), 0, &mut 0, &ok).is_err());
    let larger = f.run(1019, 0, &mut 0, &ok).unwrap();
    // One physical page plus both threshold passes; mathematical work stays complete and unchanged.
    assert_eq!(larger.units.len(), first.units.len() + 3);
    assert_eq!(larger.mathematical_batches, first.mathematical_batches);
    assert!(f.run(0, 0, &mut 0, &ok).is_err());
    assert!(f.run(1025, 0, &mut 0, &ok).is_err());
}

#[test]
fn wrong_original_page_or_scope_and_missing_catalog_product_are_rejected() {
    let mut f = Fixture::new(64, true, false);
    f.sources = vec![Source::Published {
        rows: 129,
        days: vec![64],
        pages: vec![(0, 128), (127, 1)],
    }];
    assert!(f.run(1024, 0, &mut 0, &ok).is_err());
    let mut f = Fixture::new(64, true, false);
    f.strata[1].input_sources = vec![1];
    assert!(f.run(1024, 0, &mut 0, &ok).is_err());
    let mut f = Fixture::new(64, true, false);
    f.products.retain(|p| {
        !matches!(
            p,
            P::ComponentTest {
                component: ValidationComponent::B4,
                ..
            }
        )
    });
    assert!(f.run(1024, 0, &mut 0, &ok).is_err());
}

#[test]
fn planning_shares_space_visits_and_final_cancellation_without_altering_identity() {
    let f = Fixture::new(0, true, false);
    let mut used = 0;
    let a = f.run(1024, 0, &mut used, &ok).unwrap();
    let mut later = used + 23;
    let b = f.run(1024, 8192, &mut later, &ok).unwrap();
    assert_eq!(encoded(&a), encoded(&b));
    let max = ValidationRules::baseline().maximum_visits;
    assert!(f.run(1024, 0, &mut (max - used + 1), &ok).is_err());
    assert!(f.run(1024, 0, &mut (max - used), &ok).is_ok());
    assert!(f.run(1024, usize::MAX, &mut 0, &ok).is_err());
    let (mut good, mut bad) = (0, ValidationRules::baseline().maximum_frozen_bytes);
    while bad - good > 1 {
        let mid = good + (bad - good) / 2;
        if f.run(1024, mid, &mut 0, &ok).is_ok() {
            good = mid;
        } else {
            bad = mid;
        }
    }
    assert!(f.run(1024, good, &mut 0, &ok).is_ok());
    assert!(f.run(1024, bad, &mut 0, &ok).is_err());
    let calls = AtomicUsize::new(0);
    f.run(1024, 0, &mut 0, &|| {
        calls.fetch_add(1, Ordering::SeqCst);
        Ok(())
    })
    .unwrap();
    let last = calls.load(Ordering::SeqCst) - 1;
    calls.store(0, Ordering::SeqCst);
    assert!(
        f.run(1024, 0, &mut 0, &|| {
            if calls.fetch_add(1, Ordering::SeqCst) == last {
                Err(crate::application::error::AppError::WorkTimeout)
            } else {
                Ok(())
            }
        })
        .is_err()
    );
    assert_eq!(encoded(&a), encoded(&f.run(1024, 0, &mut 0, &ok).unwrap()));
}
