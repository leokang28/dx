use super::*;
use crate::domain::validation_scope::ValidationComponent;

fn units(counts: &[usize]) -> Vec<ValidationStatisticsWorkUnit> {
    let mut work = vec![ValidationStatisticsWork::FailedSource { source_index: 0 }];
    for (day_ordinal, candidates) in counts.iter().copied().enumerate() {
        work.push(ValidationStatisticsWork::OriginalDay {
            source_index: 1,
            day_ordinal,
            candidates,
        });
    }
    let total: usize = counts.iter().sum();
    for page_ordinal in 0..total.div_ceil(128) {
        work.push(ValidationStatisticsWork::EvaluationPage {
            source_index: 1,
            page_ordinal,
            first_sample: page_ordinal * 128,
            samples: (total - page_ordinal * 128).min(128),
        });
    }
    for component in ValidationComponent::ALL {
        work.push(ValidationStatisticsWork::SourceRawDiagnostics {
            source_index: 1,
            component,
        });
        work.push(ValidationStatisticsWork::Calibration {
            source_index: 1,
            component,
        });
    }
    work.push(ValidationStatisticsWork::SourceComplete { source_index: 1 });
    work.push(ValidationStatisticsWork::FailedSource { source_index: 2 });
    work.into_iter()
        .enumerate()
        .map(|(ordinal, work)| ValidationStatisticsWorkUnit {
            ordinal,
            work,
            products: vec![0],
            content_hash: format!("{ordinal:064x}"),
        })
        .collect()
}
fn reference(u: &ValidationStatisticsWorkUnit) -> state::Reference {
    state::Reference {
        ordinal: u.ordinal,
        unit_hash: u.content_hash.clone(),
        result_hash: format!("{:064x}", 100 + u.ordinal),
        page_audit_hash: matches!(u.work, ValidationStatisticsWork::EvaluationPage { .. })
            .then(|| format!("{:064x}", 200 + u.ordinal)),
    }
}
fn empty() -> state::State {
    state::State {
        references: vec![],
        published_input_hash: None,
    }
}

#[test]
fn complete_original_source_layout_keeps_zero_days_full_pages_and_all_eight_components() {
    for counts in [&[0, 0][..], &[0, 127, 5][..]] {
        let units = units(counts);
        let layout = state::layout(&units, 1, &|| Ok(())).unwrap();
        assert_eq!(layout.start, 1);
        assert_eq!(layout.days, counts.len());
        assert_eq!(layout.samples, counts.iter().sum::<usize>());
        assert_eq!(layout.pages, layout.samples.div_ceil(128));
        assert_eq!(layout.end - layout.start, layout.days + layout.pages + 16);
        for other in [0, 2, 3] {
            assert!(state::layout(&units, other, &|| Ok(())).is_err());
        }
    }
}

#[test]
fn a_final_unit_does_not_hide_missing_wrong_or_reordered_original_dependencies() {
    for case in 0..8 {
        let mut units = units(&[0, 127, 5]);
        match case {
            0 => units[2].ordinal = 0,
            1 => {
                units[2].work = ValidationStatisticsWork::OriginalDay {
                    source_index: 1,
                    day_ordinal: 0,
                    candidates: 127,
                }
            }
            2 => {
                units[2].work = ValidationStatisticsWork::OriginalDay {
                    source_index: 1,
                    day_ordinal: 1,
                    candidates: 126,
                }
            }
            3 => {
                units[4].work = ValidationStatisticsWork::EvaluationPage {
                    source_index: 1,
                    page_ordinal: 0,
                    first_sample: 0,
                    samples: 127,
                }
            }
            4 => units[5].work = ValidationStatisticsWork::FailedSource { source_index: 1 },
            5 => {
                units[6].work = ValidationStatisticsWork::Calibration {
                    source_index: 1,
                    component: ValidationComponent::B0Historical,
                }
            }
            6 => {
                units[7].work = ValidationStatisticsWork::Calibration {
                    source_index: 1,
                    component: ValidationComponent::B1,
                }
            }
            7 => {
                units[3].work = ValidationStatisticsWork::OriginalDay {
                    source_index: 2,
                    day_ordinal: 0,
                    candidates: 5,
                }
            }
            _ => unreachable!(),
        }
        assert!(state::layout(&units, 1, &|| Ok(())).is_err(), "case {case}");
    }
    assert!(state::layout(&units(&[]), 1, &|| Ok(())).is_err());
}

#[test]
fn source_completion_requires_every_dependency_and_never_replaces_input_receipt_with_audit_root() {
    let units = units(&[132]);
    let layout = state::layout(&units, 1, &|| Ok(())).unwrap();
    let mut state = empty();
    for unit in &units[layout.start..layout.end] {
        assert!(state.complete(&layout, &|| Ok(())).is_err());
        let record = reference(unit);
        if record.page_audit_hash.is_some() {
            assert_ne!(
                record.page_audit_hash.as_deref(),
                Some(record.result_hash.as_str())
            );
        }
        state
            .check_reference(&layout, unit, &record, &|| Ok(()))
            .unwrap();
        state.references.push(record);
    }
    assert!(state.complete(&layout, &|| Ok(())).is_err());
    state.published_input_hash = Some("published".into());
    state.complete(&layout, &|| Ok(())).unwrap();
    assert!(
        state
            .check_reference(
                &layout,
                &units[layout.start],
                &reference(&units[layout.start]),
                &|| Ok(())
            )
            .is_err()
    );
}

#[test]
fn raw_and_calibration_publications_must_reference_the_exact_preceding_input_pages() {
    use super::super::validation_source_preparation::ValidationPublishedPageReference;
    let units = units(&[132]);
    let layout = state::layout(&units, 1, &|| Ok(())).unwrap();
    let mut state = empty();
    for unit in &units[layout.start..layout.start + layout.days + layout.pages] {
        state.references.push(reference(unit));
    }
    let pages: Vec<_> = (0..layout.pages)
        .map(|page| {
            let original = &state.references[layout.days + page];
            ValidationPublishedPageReference {
                page_ordinal: page,
                unit_ordinal: original.ordinal,
                unit_hash: original.unit_hash.clone(),
                content_hash: original.result_hash.clone(),
                generation: 1,
                recorded_at: "2026-12-01T08:00:00Z".parse().unwrap(),
            }
        })
        .collect();
    state.pages_match(&layout, &pages, &|| Ok(())).unwrap();
    assert!(state.pages_match(&layout, &pages[..1], &|| Ok(())).is_err());
    let mut pages = pages;
    pages[0].content_hash = state.references[layout.days]
        .page_audit_hash
        .clone()
        .unwrap();
    assert!(state.pages_match(&layout, &pages, &|| Ok(())).is_err());
    state.published_input_hash = Some("original-full-publication".into());
    state.check_input_hash("original-full-publication").unwrap();
    assert!(
        state
            .check_input_hash("different-scan-clock-or-body")
            .is_err()
    );
}

#[test]
fn rejected_or_cancelled_dependency_keeps_the_accepted_prefix_for_retry() {
    let units = units(&[0]);
    let layout = state::layout(&units, 1, &|| Ok(())).unwrap();
    let mut state = empty();
    let first = &units[layout.start];
    let second = &units[layout.start + 1];
    assert!(
        state
            .check_reference(&layout, second, &reference(second), &|| Ok(()))
            .is_err()
    );
    let mut changed = reference(first);
    changed.unit_hash = "foreign".into();
    assert!(
        state
            .check_reference(&layout, first, &changed, &|| Ok(()))
            .is_err()
    );
    let calls = AtomicUsize::new(0);
    assert_eq!(
        state
            .check_reference(&layout, first, &reference(first), &|| {
                if calls.fetch_add(1, Ordering::SeqCst) == 1 {
                    Err(AppError::WorkTimeout)
                } else {
                    Ok(())
                }
            })
            .unwrap_err()
            .code(),
        "work_timeout"
    );
    assert!(state.references.is_empty());
    state
        .check_reference(&layout, first, &reference(first), &|| Ok(()))
        .unwrap();
    state.references.push(reference(first));
    assert_eq!(state.references.len(), 1);
    assert!(
        state
            .check_reference(&layout, first, &reference(first), &|| Ok(()))
            .is_err()
    );
    assert_eq!(state.references.len(), 1);
}

#[test]
fn complete_source_meter_preserves_external_reads_its_own_work_and_original_deadline() {
    let mut meter = Meter {
        source_bytes: 100,
        visits: AtomicUsize::new(10),
        deadline: Instant::now() + Duration::from_secs(1),
    };
    let prior = meter.usage();
    meter.tick(&|| Ok(())).unwrap();
    assert!(meter.import(prior, prior).is_err());
    assert_eq!(meter.usage().reference_visits, 11);
    let actual = ValidationStatisticsUsage {
        source_bytes: 200,
        reference_visits: 30,
        ..meter.usage()
    };
    meter.import(actual, actual).unwrap();
    meter.tick(&|| Ok(())).unwrap();
    assert_eq!(meter.usage().source_bytes, 200);
    assert_eq!(meter.usage().reference_visits, 31);
    let mut reset = meter.usage();
    reset.source_bytes = 199;
    assert!(meter.import(reset, prior).is_err());
    meter.visits.store(
        ValidationRules::baseline().maximum_visits,
        Ordering::Relaxed,
    );
    assert_eq!(
        meter.tick(&|| Ok(())).unwrap_err().code(),
        "capacity_exceeded"
    );
    meter.deadline = Instant::now() - Duration::from_secs(1);
    assert_eq!(meter.tick(&|| Ok(())).unwrap_err().code(), "work_timeout");
}
