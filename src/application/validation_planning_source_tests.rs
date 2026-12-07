use super::*;
use crate::{
    application::comparison_work_plan::{ComparisonStatisticsDependency, ComparisonWorkUnit},
    domain::error::DomainError,
};
use std::sync::atomic::{AtomicUsize, Ordering};

fn ok() -> Result<()> {
    Ok(())
}
fn fixture(count: usize) -> (Vec<ComparisonInputPage>, Vec<ComparisonUnitIndex>) {
    let pages: Vec<_> = (0..count)
        .step_by(128)
        .enumerate()
        .map(|(ordinal, first_sample)| ComparisonInputPage {
            ordinal,
            first_sample,
            samples: (count - first_sample).min(128),
            content_hash: format!("{ordinal:064x}"),
        })
        .collect();
    let mut work = vec![ComparisonWorkKind::Statistics {
        batch: 0,
        input_pages: (0..pages.len()).collect(),
        models: ResearchBaseline::ALL[1..].try_into().unwrap(),
    }];
    work.extend(
        ResearchBaseline::ALL.map(|baseline| ComparisonWorkKind::Model {
            baseline,
            statistics: ComparisonStatisticsDependency::NotApplicable,
        }),
    );
    work.extend(pages.iter().map(|p| ComparisonWorkKind::Prediction {
        input_page: p.ordinal,
        models: ResearchBaseline::ALL,
    }));
    work.push(ComparisonWorkKind::Summary);
    let units = work
        .into_iter()
        .enumerate()
        .map(|(ordinal, work)| ComparisonUnitIndex {
            unit: ComparisonWorkUnit {
                ordinal,
                work,
                content_hash: format!("{ordinal:064x}"),
            },
            available_at: "2026-12-02T07:00:00.123456Z".parse().unwrap(),
            content_hash: format!("{:064x}", ordinal + 1000),
        })
        .collect();
    (pages, units)
}
fn project(p: &[ComparisonInputPage], u: &[ComparisonUnitIndex], n: usize) -> Result<Directory> {
    directory(n, p, u, &mut 0, &ok)
}

#[test]
fn complete_original_directory_preserves_zero_full_tail_and_maximum_pages() {
    for n in [0, 1, 128, 129, 65_536] {
        let (pages, units) = fixture(n);
        let before = serde_json::to_vec(&(&pages, &units)).unwrap();
        let out = project(&pages, &units, n).unwrap();
        assert_eq!(out.pages.len(), n.div_ceil(128));
        assert_eq!(out.pages.iter().map(|p| p.input.samples).sum::<usize>(), n);
        assert_eq!(out.models, units[1..8]);
        assert_eq!(out.summary, *units.last().unwrap());
        for (index, page) in out.pages.iter().enumerate() {
            assert_eq!(page.input, pages[index]);
            assert_eq!(page.prediction, units[8 + index]);
        }
        assert_eq!(serde_json::to_vec(&(&pages, &units)).unwrap(), before);
        assert_eq!(
            serde_json::to_vec(&out).unwrap(),
            serde_json::to_vec(&project(&pages, &units, n).unwrap()).unwrap()
        );
    }
}

#[test]
fn page_gaps_extra_predictions_wrong_model_set_and_partial_counts_are_rejected() {
    let (pages, units) = fixture(129);
    for (field, replacement) in [("ordinal", 0), ("first_sample", 127), ("samples", 2)] {
        let mut value = serde_json::to_value(&pages).unwrap();
        value[1][field] = replacement.into();
        let changed: Vec<ComparisonInputPage> = serde_json::from_value(value).unwrap();
        assert!(project(&changed, &units, 129).is_err(), "{field}");
    }
    assert!(project(&pages[..1], &units, 129).is_err());
    assert!(project(&pages, &units, 128).is_err());
    assert!(project(&pages, &units, 65_537).is_err());
    let mut changed = units.clone();
    changed[9].unit.work = ComparisonWorkKind::Prediction {
        input_page: 0,
        models: ResearchBaseline::ALL,
    };
    assert!(project(&pages, &changed, 129).is_err());
    let mut changed = units.clone();
    let mut models = ResearchBaseline::ALL;
    models[6] = ResearchBaseline::B5;
    changed[8].unit.work = ComparisonWorkKind::Prediction {
        input_page: 0,
        models,
    };
    assert!(project(&pages, &changed, 129).is_err());
    let mut changed = units.clone();
    changed[9].unit.work = ComparisonWorkKind::Statistics {
        batch: 1,
        input_pages: vec![1],
        models: ResearchBaseline::ALL[1..].try_into().unwrap(),
    };
    assert!(project(&pages, &changed, 129).is_err());
    let (empty, empty_units) = fixture(0);
    let mut changed = empty_units.clone();
    changed[0].unit.work = ComparisonWorkKind::Prediction {
        input_page: 0,
        models: ResearchBaseline::ALL,
    };
    assert!(project(&empty, &changed, 0).is_err());
}

#[test]
fn empty_population_still_requires_all_original_models_and_final_summary() {
    let (pages, units) = fixture(0);
    for index in 1..8 {
        let mut changed = units.clone();
        changed[index].unit.work = ComparisonWorkKind::Statistics {
            batch: 0,
            input_pages: vec![],
            models: ResearchBaseline::ALL[1..].try_into().unwrap(),
        };
        assert!(project(&pages, &changed, 0).is_err());
    }
    let mut changed = units.clone();
    changed[2].unit.work = changed[1].unit.work.clone();
    assert!(project(&pages, &changed, 0).is_err());
    assert!(project(&pages, &units[..units.len() - 1], 0).is_err());
    let mut changed = units.clone();
    changed[0].unit.work = ComparisonWorkKind::Summary;
    assert!(project(&pages, &changed, 0).is_err());
    let mut changed = units.clone();
    changed[1].unit.ordinal = 0;
    assert!(project(&pages, &changed, 0).is_err());
}

#[test]
fn original_publication_roots_and_precise_clocks_survive_projection() {
    let (pages, units) = fixture(129);
    let original = serde_json::to_vec(&project(&pages, &units, 129).unwrap()).unwrap();
    for index in [1, 7, 8, 9, 10] {
        let mut changed = units.clone();
        changed[index].content_hash = "f".repeat(64);
        changed[index].available_at += chrono::Duration::microseconds(1);
        let result = project(&pages, &changed, 129).unwrap();
        assert_ne!(serde_json::to_vec(&result).unwrap(), original);
        let retained = result
            .models
            .iter()
            .chain(result.pages.iter().map(|p| &p.prediction))
            .chain(std::iter::once(&result.summary))
            .find(|u| u.unit.ordinal == index)
            .unwrap();
        assert_eq!(retained, &changed[index]);
    }
}

#[test]
fn cumulative_visits_and_every_directory_cancellation_boundary_are_bounded() {
    let (pages, units) = fixture(129);
    let max = ValidationRules::baseline().maximum_visits;
    let mut visits = max - units.len();
    directory(129, &pages, &units, &mut visits, &ok).unwrap();
    assert_eq!(visits, max);
    assert!(directory(129, &pages, &units, &mut (max - units.len() + 1), &ok).is_err());
    let mut overflow = usize::MAX;
    assert!(directory(129, &pages, &units, &mut overflow, &ok).is_err());
    let before = serde_json::to_vec(&(&pages, &units)).unwrap();
    for stop in 0..units.len() {
        let calls = AtomicUsize::new(0);
        let check = || {
            if calls.fetch_add(1, Ordering::SeqCst) == stop {
                Err(DomainError::new("cancelled", "synthetic-planning", "cancelled").into())
            } else {
                Ok(())
            }
        };
        assert!(directory(129, &pages, &units, &mut 0, &check).is_err());
        assert_eq!(serde_json::to_vec(&(&pages, &units)).unwrap(), before);
    }
}
