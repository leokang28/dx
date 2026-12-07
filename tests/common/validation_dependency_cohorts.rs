//! Actual metric eligibility reuses existing source, pages, calibrators and publication.
use dx::{
    application::{
        validation_calibration::ValidationCalibrationPopulation,
        validation_cohorts::ValidationEvaluationPurpose,
        validation_dependencies::ValidationDependencySource,
        validation_dependency_cohorts::{
            ValidationDependencyCohort as K, ValidationDependencyCohortCollector,
        },
        validation_dependency_graph::prepare_validation_dependency_graph,
        validation_dependency_inventory::ValidationDependencyCollector,
        validation_dependency_projection::project_validation_dependencies,
        validation_evaluation_pages::ValidationEvaluationPage,
        validation_evaluation_source::ValidationEvaluationSource,
        validation_probability_source::{
            ValidationProbabilityCollector, ValidationProbabilityPopulation,
        },
    },
    domain::{
        error::DomainError, policy::content_hash, validation_scope::ValidationComponent as C,
    },
};
use std::sync::atomic::{AtomicUsize, Ordering};

pub(super) struct Inputs<'a, 's> {
    pub source: &'a ValidationEvaluationSource<'s>,
    pub dependencies: &'a ValidationDependencySource<'s>,
    pub pages: &'a [Option<ValidationEvaluationPage>],
    pub calibrations: [&'a ValidationCalibrationPopulation; 2],
    pub probability: &'a ValidationProbabilityPopulation,
    pub reserved: usize,
}
fn cancelled() -> dx::application::error::AppError {
    DomainError::new("cancelled", "synthetic-metric-dependencies", "cancelled").into()
}

pub(super) fn assert_complete(input: Inputs<'_, '_>) {
    let Inputs {
        source,
        dependencies,
        pages,
        calibrations,
        probability,
        reserved,
    } = input;
    let pair = (C::B1, C::B0Historical);
    let before = content_hash(&(probability, pages)).unwrap();
    let manifest = super::validation_evaluation::manifest(source.view(), false);
    let mut original = ValidationDependencyCollector::new(&manifest, reserved, &|| Ok(())).unwrap();
    let projection = project_validation_dependencies(
        dependencies,
        reserved + original.retained_bytes().unwrap(),
        &|| Ok(()),
    )
    .unwrap();
    original
        .accept(source, projection, reserved, &|| Ok(()))
        .unwrap();
    let inventory = original.finish(reserved, &|| Ok(())).unwrap();
    let graph = prepare_validation_dependency_graph(&inventory, reserved, &|| Ok(())).unwrap();
    assert!(
        ValidationDependencyCohortCollector::new(&graph, (pair.0, pair.0), reserved, &|| Ok(()))
            .is_err()
    );
    assert_eq!(
        ValidationDependencyCohortCollector::new(&graph, pair, usize::MAX, &|| Ok(()))
            .err()
            .unwrap()
            .code(),
        "capacity_exceeded"
    );
    let mut selected =
        ValidationDependencyCohortCollector::new(&graph, pair, reserved, &|| Ok(())).unwrap();
    let mut repeated = ValidationDependencyCohortCollector::new(
        &graph,
        pair,
        reserved + selected.retained_bytes().unwrap(),
        &|| Ok(()),
    )
    .unwrap();
    let mut missing = ValidationDependencyCohortCollector::new(
        &graph,
        pair,
        reserved + selected.retained_bytes().unwrap() + repeated.retained_bytes().unwrap(),
        &|| Ok(()),
    )
    .unwrap();
    let mut wrong_pair = ValidationDependencyCohortCollector::new(
        &graph,
        (C::B2, C::B0Historical),
        reserved
            + selected.retained_bytes().unwrap()
            + repeated.retained_bytes().unwrap()
            + missing.retained_bytes().unwrap(),
        &|| Ok(()),
    )
    .unwrap();
    assert_eq!(selected.scenario_source_index("main").unwrap(), Some(0));
    assert!(selected.scenario_source_index("missing").is_err());
    assert!(selected.finish(reserved, &|| Ok(())).is_err()); // Including a fully actual zero source.
    assert!(
        wrong_pair
            .finish_source(probability, reserved, &|| Ok(()))
            .is_err()
    );
    let mut scorer = ValidationProbabilityCollector::new(
        source,
        calibrations[0],
        calibrations[1],
        reserved
            + selected.retained_bytes().unwrap()
            + repeated.retained_bytes().unwrap()
            + missing.retained_bytes().unwrap()
            + wrong_pair.retained_bytes().unwrap(),
        &|| Ok(()),
    )
    .unwrap();
    for page in pages {
        let page = page.as_ref().unwrap();
        let held = reserved
            + scorer.retained_bytes().unwrap()
            + missing.retained_bytes().unwrap()
            + wrong_pair.retained_bytes().unwrap();
        let scored = scorer
            .accept(
                page,
                held + selected.retained_bytes().unwrap() + repeated.retained_bytes().unwrap(),
                &|| Ok(()),
            )
            .unwrap();
        let state = selected.fingerprint().unwrap();
        assert!(
            selected
                .accept(page, &scored, usize::MAX, &|| Ok(()))
                .is_err()
        );
        assert!(wrong_pair.accept(page, &scored, held, &|| Ok(())).is_err());
        assert_eq!(selected.fingerprint().unwrap(), state);
        if page.ordinal() == 0 && pages.len() > 1 {
            assert!(
                selected
                    .accept(pages[1].as_ref().unwrap(), &scored, held, &|| Ok(()))
                    .is_err()
            );
            missing
                .accept(
                    page,
                    &scored,
                    held + selected.retained_bytes().unwrap() + repeated.retained_bytes().unwrap(),
                    &|| Ok(()),
                )
                .unwrap();
            let state = missing.fingerprint().unwrap();
            assert!(
                missing
                    .finish_source(probability, held, &|| Ok(()))
                    .is_err()
            );
            assert_eq!(missing.fingerprint().unwrap(), state);
        }
        let calls = AtomicUsize::new(0);
        selected
            .accept(
                page,
                &scored,
                held + repeated.retained_bytes().unwrap(),
                &|| {
                    calls.fetch_add(1, Ordering::SeqCst);
                    Ok(())
                },
            )
            .unwrap();
        let count = calls.load(Ordering::SeqCst);
        let state = repeated.fingerprint().unwrap();
        for stop in [0, count - 1] {
            let at = AtomicUsize::new(0);
            assert_eq!(
                repeated
                    .accept(
                        page,
                        &scored,
                        held + selected.retained_bytes().unwrap(),
                        &|| {
                            if at.fetch_add(1, Ordering::SeqCst) == stop {
                                Err(cancelled())
                            } else {
                                Ok(())
                            }
                        }
                    )
                    .unwrap_err()
                    .code(),
                "cancelled"
            );
            assert_eq!(repeated.fingerprint().unwrap(), state);
        }
        repeated
            .accept(
                page,
                &scored,
                held + selected.retained_bytes().unwrap(),
                &|| Ok(()),
            )
            .unwrap();
        assert_eq!(
            selected.fingerprint().unwrap(),
            repeated.fingerprint().unwrap()
        );
        assert!(selected.accept(page, &scored, held, &|| Ok(())).is_err());
        assert_eq!(
            selected.accepted_pages(source.content_hash()).unwrap(),
            page.ordinal() + 1
        );
    }
    let held = reserved
        + scorer.retained_bytes().unwrap()
        + missing.retained_bytes().unwrap()
        + wrong_pair.retained_bytes().unwrap();
    let full = scorer
        .finish(
            probability.scan(),
            held + selected.retained_bytes().unwrap() + repeated.retained_bytes().unwrap(),
            &|| Ok(()),
        )
        .unwrap();
    assert_eq!(full.content_hash(), probability.content_hash());
    let state = selected.fingerprint().unwrap();
    assert!(
        selected
            .finish_source(&full, usize::MAX, &|| Ok(()))
            .is_err()
    );
    assert_eq!(selected.fingerprint().unwrap(), state);
    let calls = AtomicUsize::new(0);
    selected
        .finish_source(&full, held + repeated.retained_bytes().unwrap(), &|| {
            calls.fetch_add(1, Ordering::SeqCst);
            Ok(())
        })
        .unwrap();
    let count = calls.load(Ordering::SeqCst);
    let state = repeated.fingerprint().unwrap();
    for stop in [0, count - 1] {
        let at = AtomicUsize::new(0);
        assert_eq!(
            repeated
                .finish_source(&full, held + selected.retained_bytes().unwrap(), &|| {
                    if at.fetch_add(1, Ordering::SeqCst) == stop {
                        Err(cancelled())
                    } else {
                        Ok(())
                    }
                })
                .unwrap_err()
                .code(),
            "cancelled"
        );
        assert_eq!(repeated.fingerprint().unwrap(), state);
    }
    repeated
        .finish_source(&full, held + selected.retained_bytes().unwrap(), &|| Ok(()))
        .unwrap();
    assert_eq!(
        selected.fingerprint().unwrap(),
        repeated.fingerprint().unwrap()
    );
    assert!(selected.finish_source(&full, held, &|| Ok(())).is_err());
    assert!(selected.finish(usize::MAX, &|| Ok(())).is_err());
    let calls = AtomicUsize::new(0);
    let output = selected
        .finish(held + repeated.retained_bytes().unwrap(), &|| {
            calls.fetch_add(1, Ordering::SeqCst);
            Ok(())
        })
        .unwrap();
    let final_call = calls.load(Ordering::SeqCst) - 1;
    calls.store(0, Ordering::SeqCst);
    assert_eq!(
        repeated
            .finish(
                held + selected.retained_bytes().unwrap() + output.retained_bytes(),
                &|| {
                    if calls.fetch_add(1, Ordering::SeqCst) == final_call {
                        Err(cancelled())
                    } else {
                        Ok(())
                    }
                }
            )
            .err()
            .unwrap()
            .code(),
        "cancelled"
    );
    let again = repeated
        .finish(
            held + selected.retained_bytes().unwrap() + output.retained_bytes(),
            &|| Ok(()),
        )
        .unwrap();
    assert_eq!(
        content_hash(&output).unwrap(),
        content_hash(&again).unwrap()
    );
    assert_eq!(output.graph_hash(), graph.content_hash());
    assert_eq!(output.pair(), pair);
    assert_eq!(output.source_test().len(), 1);
    assert!(output.reference_visits() > graph.scopes().reference_visits);
    let test = &probability.purposes()[&ValidationEvaluationPurpose::TestEvaluation];
    assert_eq!(
        output.main_test()[&K::CandidateResponse].physical_rows,
        test.counts.candidate.eligible_responses
    );
    assert_eq!(
        output.main_test()[&K::BaselineEvent].physical_rows,
        test.counts.baseline.eligible_events
    );
    assert_eq!(
        output.main_test()[&K::CandidateProbability].physical_rows,
        test.candidate_coverage.eligible_probabilities
    );
    assert_eq!(output.main_test(), &output.source_test()[0]);
    assert_eq!(
        output.main_test()[&K::CandidateProbability].representative_rows,
        0
    ); // Actual original fixture has no available calibration.
    let wire = serde_json::to_value(&output).unwrap();
    assert_eq!(
        wire["sources"][0]["population_hash"],
        probability.content_hash()
    );
    assert!(output.selected(1, 0, K::CandidateResponse).is_err());
    assert!(
        output
            .selected(
                0,
                source.view().original.counts.registered,
                K::CandidateResponse
            )
            .is_err()
    );
    drop(full);
    assert_bootstrap(
        &graph,
        &output,
        held + selected.retained_bytes().unwrap()
            + repeated.retained_bytes().unwrap()
            + again.retained_bytes(),
    );
    assert_eq!(content_hash(&(probability, pages)).unwrap(), before);
}

// Consume the existing complete database-backed parents without rebuilding the research fixture.
fn assert_bootstrap(
    graph: &dx::application::validation_dependency_graph::ValidationCompleteDependencyGraph<'_, '_>,
    cohorts: &dx::application::validation_dependency_cohorts::ValidationDependencyCohortPopulation,
    reserved: usize,
) {
    use dx::{
        application::validation_bootstrap::{
            ValidationBootstrapFrameAvailability as A,
            prepare_validation_bootstrap_frame as prepare,
        },
        domain::{
            research_request::ResearchTrack,
            validation_bootstrap::{ValidationBootstrapDrawStatus as S, draw_bootstrap_replicate},
            validation_hypotheses::ValidationHypothesisScope as H,
        },
    };
    let before = content_hash(&(graph, cohorts)).unwrap();
    for cohort in [K::CandidateResponse, K::CandidateProbability] {
        let main = H::MainTests {};
        let calls = AtomicUsize::new(0);
        let frame = prepare(graph, cohorts, &main, cohort, reserved, &|| {
            calls.fetch_add(1, Ordering::SeqCst);
            Ok(())
        })
        .unwrap();
        assert_eq!(frame.availability(), A::Complete);
        let groups = frame.groups().unwrap();
        let counts = &cohorts.main_test()[&cohort];
        assert_eq!(groups.selected_rows(), counts.representative_rows);
        assert_eq!(groups.groups().len(), counts.groups.len());
        for selected in &counts.groups {
            let id = &graph.graph().groups[selected.group_index].group_id;
            assert_eq!(
                groups
                    .groups()
                    .iter()
                    .find(|g| &g.group_id == id)
                    .unwrap()
                    .selected_rows,
                selected.rows
            );
        }
        let held = reserved + frame.retained_bytes();
        assert!(prepare(graph, cohorts, &main, cohort, usize::MAX, &|| Ok(())).is_err());
        for stop in [0, calls.load(Ordering::SeqCst) - 1] {
            let at = AtomicUsize::new(0);
            assert_eq!(
                prepare(graph, cohorts, &main, cohort, held, &|| {
                    if at.fetch_add(1, Ordering::SeqCst) == stop {
                        Err(cancelled())
                    } else {
                        Ok(())
                    }
                })
                .err()
                .unwrap()
                .code(),
                "cancelled"
            );
        }
        let again = prepare(graph, cohorts, &main, cohort, held, &|| Ok(())).unwrap();
        assert_eq!(frame.content_hash(), again.content_hash());
        let source = prepare(
            graph,
            cohorts,
            &H::ScenarioTest {
                scenario_id: "main".into(),
            },
            cohort,
            held + again.retained_bytes(),
            &|| Ok(()),
        )
        .unwrap();
        // One actual source: same rows, while aggregate and scenario retain distinct scope identity.
        assert_eq!(groups.groups(), source.groups().unwrap().groups());
        assert_ne!(groups.scope_hash(), source.groups().unwrap().scope_hash());
        if cohort == K::CandidateProbability {
            assert!(groups.groups().is_empty()); // Original calibration remains unavailable.
        }
        let held = held
            + again.retained_bytes()
            + source.retained_bytes()
            + graph.retained_bytes()
            + cohorts.retained_bytes();
        for ordinal in [0, 31, 32, 1023] {
            let left = draw_bootstrap_replicate(
                groups,
                7,
                ordinal,
                frame.reference_visits(),
                held,
                &|| Ok::<_, DomainError>(()),
            )
            .unwrap();
            let right = draw_bootstrap_replicate(
                again.groups().unwrap(),
                7,
                ordinal,
                again.reference_visits(),
                held + left.retained_bytes(),
                &|| Ok::<_, DomainError>(()),
            )
            .unwrap();
            assert_eq!(left.content_hash(), right.content_hash());
            assert_eq!(
                left.weights().iter().map(|w| *w as usize).sum::<usize>(),
                groups.groups().len()
            );
            if groups.groups().is_empty() {
                assert_eq!(left.status(), S::NoEligibleGroups);
                assert_eq!(left.weighted_rows(), 0);
            }
        }
    }
    let common = prepare(
        graph,
        cohorts,
        &H::MainTests {},
        K::CommonProbability,
        reserved,
        &|| Ok(()),
    )
    .unwrap();
    assert_eq!(
        common.availability(),
        if graph.inventory().manifest().track == ResearchTrack::Detector {
            A::NotApplicable
        } else {
            A::Complete
        }
    );
    assert!(
        prepare(
            graph,
            cohorts,
            &H::ScenarioTest {
                scenario_id: "missing".into()
            },
            K::CandidateProbability,
            reserved + common.retained_bytes(),
            &|| Ok(())
        )
        .is_err()
    );
    assert_eq!(content_hash(&(graph, cohorts)).unwrap(), before);
}
