//! Synthetic schedule boundaries; actual immutable page binding is exercised with PostgreSQL.
use super::*;
use std::{cell::Cell, collections::BTreeSet};

fn pages(count: usize) -> Vec<ComparisonInputPage> {
    (0..count)
        .step_by(128)
        .enumerate()
        .map(|(ordinal, first_sample)| ComparisonInputPage {
            ordinal,
            first_sample,
            samples: (count - first_sample).min(128),
            content_hash: content_hash(&("synthetic-work-page", ordinal)).unwrap(),
        })
        .collect()
}
fn plan(count: usize) -> Vec<ComparisonWorkUnit> {
    schedule(
        &"a".repeat(64),
        count,
        &pages(count),
        &ComparisonRules::baseline(),
        ComparisonRules::baseline().maximum_frozen_bytes,
        &|| Ok(()),
    )
    .unwrap()
}

#[test]
fn comparison_work_plan_covers_complete_rows_once_per_phase_at_all_boundaries() {
    for (count, expected_stats, expected_predictions, expected_total) in [
        (0, 0, 0, 8),
        (1, 1, 1, 10),
        (128, 1, 1, 10),
        (129, 1, 2, 11),
        (256, 1, 2, 11),
        (257, 2, 3, 13),
        (65535, 256, 512, 776),
        (65536, 256, 512, 776),
    ] {
        let pages = pages(count);
        let units = plan(count);
        assert_eq!(units.len(), expected_total);
        let mut statistics_rows = vec![];
        let mut prediction_rows = vec![];
        let mut model_order = vec![];
        let mut stats = 0;
        let mut predictions = 0;
        let mut ids = BTreeSet::new();
        for (ordinal, unit) in units.iter().enumerate() {
            assert_eq!(unit.ordinal, ordinal);
            assert!(ids.insert(&unit.content_hash));
            match &unit.work {
                ComparisonWorkKind::Statistics {
                    batch,
                    input_pages,
                    models,
                } => {
                    assert_eq!(*batch, stats);
                    stats += 1;
                    assert_eq!(models, &ResearchBaseline::ALL[1..]);
                    assert!((1..=2).contains(&input_pages.len()));
                    let mut batch_rows = 0;
                    for &index in input_pages {
                        let page = &pages[index];
                        batch_rows += page.samples;
                        statistics_rows.extend(page.first_sample..page.first_sample + page.samples);
                    }
                    assert!(batch_rows <= 256);
                }
                ComparisonWorkKind::Model {
                    baseline,
                    statistics,
                } => {
                    assert_eq!(stats, expected_stats);
                    assert_eq!(predictions, 0);
                    model_order.push(*baseline);
                    assert_eq!(
                        statistics,
                        &if *baseline == ResearchBaseline::B0 {
                            ComparisonStatisticsDependency::NotApplicable
                        } else {
                            ComparisonStatisticsDependency::CompleteBatches {
                                batches: expected_stats,
                            }
                        }
                    );
                }
                ComparisonWorkKind::Prediction { input_page, models } => {
                    assert_eq!(model_order, ResearchBaseline::ALL);
                    assert_eq!(models, &ResearchBaseline::ALL);
                    assert_eq!(*input_page, predictions);
                    predictions += 1;
                    let page = &pages[*input_page];
                    assert!(page.samples <= 128);
                    prediction_rows.extend(page.first_sample..page.first_sample + page.samples);
                }
                ComparisonWorkKind::Summary => assert_eq!(ordinal + 1, expected_total),
            }
        }
        assert_eq!(stats, expected_stats);
        assert_eq!(predictions, expected_predictions);
        assert_eq!(model_order, ResearchBaseline::ALL);
        assert_eq!(statistics_rows, (0..count).collect::<Vec<_>>());
        assert_eq!(prediction_rows, statistics_rows);
    }
}

#[test]
fn comparison_work_plan_rejects_overflow_wrong_pages_and_policy_changes() {
    let rules = ComparisonRules::baseline();
    for count in [65537, usize::MAX] {
        assert_eq!(
            schedule(&"a".repeat(64), count, &[], &rules, usize::MAX, &|| Ok(()))
                .unwrap_err()
                .code(),
            "capacity_exceeded"
        );
    }
    for change in 0..7 {
        let mut pages = pages(257);
        match change {
            0 => {
                pages.pop();
            }
            1 => pages.swap(0, 1),
            2 => pages[2].samples = 0,
            3 => pages[2].samples = 2,
            4 => pages[1].first_sample = 127,
            5 => pages[1].ordinal = 0,
            _ => pages[1].content_hash = "synthetic-invalid-root".into(),
        }
        assert_eq!(
            schedule(&"a".repeat(64), 257, &pages, &rules, usize::MAX, &|| Ok(()))
                .unwrap_err()
                .code(),
            "context_conflict"
        );
    }
    let mut altered = rules;
    altered.statistics_batch_size = 512;
    assert!(
        schedule(&"a".repeat(64), 1, &pages(1), &altered, usize::MAX, &|| Ok(
            ()
        ))
        .is_err()
    );
}

#[test]
fn comparison_work_plan_exact_budget_cancellation_and_identity_are_deterministic() {
    let rules = ComparisonRules::baseline();
    let expected = plan(257);
    let bytes = size(&expected, usize::MAX).unwrap();
    let execute =
        |identity: &str, maximum| schedule(identity, 257, &pages(257), &rules, maximum, &|| Ok(()));
    assert_eq!(execute(&"a".repeat(64), bytes).unwrap(), expected);
    assert_eq!(
        execute(&"a".repeat(64), bytes - 1).unwrap_err().code(),
        "capacity_exceeded"
    );
    assert_eq!(
        execute(&"a".repeat(64), 1).unwrap_err().code(),
        "capacity_exceeded"
    );
    let foreign = execute(&"b".repeat(64), bytes).unwrap();
    assert!(
        foreign
            .iter()
            .zip(&expected)
            .all(|(a, b)| a.content_hash != b.content_hash && a.work == b.work)
    );
    for stop in [0, 1, 3, 12] {
        let calls = Cell::new(0);
        let result = schedule(&"a".repeat(64), 257, &pages(257), &rules, bytes, &|| {
            let n = calls.get();
            calls.set(n + 1);
            if n == stop {
                Err(super::super::error::AppError::WorkTimeout)
            } else {
                Ok(())
            }
        });
        assert_eq!(result.unwrap_err().code(), "work_timeout");
        assert_eq!(calls.get(), stop + 1);
    }
    assert_eq!(
        shared_allowance(rules.maximum_frozen_bytes - bytes - 3, &rules).unwrap(),
        bytes
    );
    assert!(shared_allowance(rules.maximum_frozen_bytes - 2, &rules).is_err());
    assert!(shared_allowance(usize::MAX, &rules).is_err());
}
