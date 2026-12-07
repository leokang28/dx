//! Original computed rows exercise qualification; hand-selected masks exercise fixed representatives.
use super::*;
use crate::{
    application::{
        validation_calibration::tests::{fixture, original_fit},
        validation_cohorts::{
            ValidationEvaluationPurpose as Purpose,
            tests::{detector, no_event},
        },
        validation_probability::tests::collect,
        validation_row::ValidationEvaluationRow,
    },
    domain::{
        error::DomainError,
        research_partitions::ResearchStage,
        validation_dependency_graph::{
            DependencyGraphSource, connect_dependency_graph,
            tests::{facts, hash},
        },
        validation_dependency_projection::{
            ValidationDependencyFacts, ValidationDependencyObservation,
            ValidationOriginalDependencyGroup,
        },
        validation_dependency_scopes::{ValidationDependencyShare, prepare_dependency_scopes},
        validation_probability::ValidationProbabilityLoss,
    },
};
use ValidationComponent as C;
use ValidationDependencyCohort as K;
use std::sync::atomic::{AtomicUsize, Ordering};

const PAIR: Pair = (C::B1, C::B0Historical);
fn projection(rows: &[ValidationEvaluationRow]) -> ValidationDependencyFacts {
    let mut f = facts(91, &[]);
    let mut groups = BTreeMap::new();
    for row in rows {
        let r = row.original();
        let group = *groups
            .entry(r.dependency.combined_group_id.clone())
            .or_insert_with(|| {
                let id = f.groups.len();
                f.groups.push(ValidationOriginalDependencyGroup {
                    original_group_id: r.dependency.combined_group_id.clone(),
                    sample_indices: vec![],
                    ancestor_snapshot_ids: vec![],
                    securities: vec![],
                    sessions: vec![],
                });
                id
            });
        f.groups[group].sample_indices.push(r.ordinal);
        f.rows.push(ValidationDependencyObservation {
            ordinal: r.ordinal,
            sample_id: r.sample_id.clone(),
            sample_hash: r.original_sample_hash.clone(),
            snapshot_id: r.snapshot_id.clone(),
            observation_id: hash(&format!("synthetic-{}", r.ordinal)),
            session_date: r.context.trigger_at.date_naive(),
            combined_group: group,
            isolation: r.isolation.clone(),
            dependency_eligible: r.dependency.partition_eligible,
            cross_partition_overlaps: r.dependency.cross_partition_overlaps.clone(),
        });
    }
    f.original_counts.registered_samples = rows.len();
    f.original_counts.combined_groups = f.groups.len();
    f
}
fn prepared() -> (
    Vec<ValidationEvaluationRow>,
    Vec<super::super::validation_probability::ValidationProbabilityEvaluationRow>,
) {
    let rows = fixture().bound_rows();
    let a = original_fit(fixture(), ResearchTrack::Common, PAIR.0);
    let b = original_fit(fixture(), ResearchTrack::Common, PAIR.1);
    let (_, scored) = collect(&rows, ResearchTrack::Common, PAIR, [&a, &b]);
    (rows, scored)
}
fn cached() -> (
    &'static [ValidationEvaluationRow],
    &'static [super::super::validation_probability::ValidationProbabilityEvaluationRow],
) {
    type Data = (
        Vec<ValidationEvaluationRow>,
        Vec<super::super::validation_probability::ValidationProbabilityEvaluationRow>,
    );
    static INPUT: std::sync::OnceLock<Data> = std::sync::OnceLock::new();
    let (rows, scored) = INPUT.get_or_init(prepared);
    (rows, scored)
}
fn page<'a>(
    ordinal: usize,
    rows: &'a [ValidationEvaluationRow],
    scored: &'a [super::super::validation_probability::ValidationProbabilityEvaluationRow],
) -> Page<'a> {
    Page {
        source_hash: "synthetic-source",
        ordinal,
        original_hash: "synthetic-original-page",
        probability_hash: "synthetic-probability-page",
        mapping_hashes: [hash("candidate-map"), hash("baseline-map")],
        rows,
        scored,
    }
}
fn cancelled() -> super::super::error::AppError {
    DomainError::new("cancelled", "synthetic", "cancelled").into()
}

#[test]
fn actual_original_test_eligibility_keeps_distinct_candidate_baseline_and_common_counts() {
    let (rows, scored) = cached();
    let mut counts = [0usize; 9];
    let mut test = 0;
    for (row, scored) in rows.iter().zip(scored.iter()) {
        let (purpose, mask) = state::classify(row, scored, PAIR).unwrap();
        if purpose == Purpose::TestEvaluation {
            test += 1;
            for (i, key) in K::ALL.into_iter().enumerate() {
                counts[i] += usize::from(key.selected(mask));
            }
        }
    }
    assert_eq!(test, 7);
    assert_eq!(counts, [1, 2, 1, 1, 2, 1, 1, 2, 1]);
    for index in [42, 43, 44, 45, 46, 49, 50] {
        assert!(
            !K::CandidateEvent.selected(
                state::classify(&rows[index], &scored[index], PAIR)
                    .unwrap()
                    .1
            )
        );
    }
}

#[test]
fn detector_overlap_does_not_grant_common_membership() {
    let f = detector();
    let rows = f.bound_rows();
    let a = original_fit(f, ResearchTrack::Detector, PAIR.0);
    let b = original_fit(f, ResearchTrack::Detector, PAIR.1);
    let (_, scored) = collect(&rows, ResearchTrack::Detector, PAIR, [&a, &b]);
    let mut individual = 0;
    for (row, s) in rows.iter().zip(scored.iter()) {
        let mask = state::classify(row, s, PAIR).unwrap().1;
        for key in [K::CommonResponse, K::CommonEvent, K::CommonProbability] {
            assert!(!key.selected(mask));
        }
        individual += usize::from(K::CandidateResponse.selected(mask));
    }
    assert!(individual > 0);
}

#[test]
fn undefined_event_keeps_original_response_scope_and_explicit_empty_probability_scope() {
    let f = no_event();
    let rows = f.bound_rows();
    let a = original_fit(f, ResearchTrack::Common, PAIR.0);
    let b = original_fit(f, ResearchTrack::Common, PAIR.1);
    let (_, scored) = collect(&rows, ResearchTrack::Common, PAIR, [&a, &b]);
    let mut responses = 0;
    for (row, s) in rows.iter().zip(scored.iter()) {
        let mask = state::classify(row, s, PAIR).unwrap().1;
        assert_eq!(mask & !7, 0);
        responses += usize::from(K::BaselineResponse.selected(mask));
    }
    assert!(responses > 0);
}

#[test]
fn numeric_failure_or_infinite_loss_never_removes_an_original_eligible_probability() {
    let (rows, mut scored) = prepared();
    let selected = scored
        .iter()
        .position(|s| {
            s.candidate
                .evaluation
                .as_ref()
                .is_some_and(|e| e.probability.is_some())
        })
        .unwrap();
    let original = state::classify(&rows[selected], &scored[selected], PAIR).unwrap();
    assert!(K::CandidateProbability.selected(original.1));
    let e = scored[selected].candidate.evaluation.as_mut().unwrap();
    e.brier = Some(ValidationProbabilityLoss::NumericalFailure {
        error: DomainError::new(
            "numerical_failure",
            "synthetic",
            "synthetic arithmetic boundary",
        ),
    });
    e.log_loss = Some(ValidationProbabilityLoss::PositiveInfinity);
    assert_eq!(
        state::classify(&rows[selected], &scored[selected], PAIR).unwrap(),
        original
    );
}

#[test]
fn wrong_probability_row_and_claimed_eligibility_are_rejected() {
    let (rows, mut scored) = prepared();
    assert!(state::classify(&rows[0], &scored[1], PAIR).is_err());
    scored[0].candidate.original_event_eligible = !scored[0].candidate.original_event_eligible;
    assert!(state::classify(&rows[0], &scored[0], PAIR).is_err());
}

#[test]
fn complete_132_rows_preserve_five_purposes_and_cross_page_prefix() {
    let (rows, scored) = cached();
    let f = projection(rows);
    let mut source = SourceState::new("synthetic-source", 132, PAIR).unwrap();
    for (ordinal, (r, s)) in rows.chunks(128).zip(scored.chunks(128)).enumerate() {
        let pending = source
            .prepare(&f, page(ordinal, r, s), PAIR, &mut || Ok(()))
            .unwrap();
        source.commit(pending);
    }
    assert_eq!((source.pages, source.masks.len()), (2, 132));
    for (purpose, n) in [
        (Purpose::TrainDiagnostic, 34),
        (Purpose::TuneDiagnostic, 9),
        (Purpose::CalibrationFit, 81),
        (Purpose::TestEvaluation, 7),
        (Purpose::OutsideRegisteredIntervals, 1),
    ] {
        assert_eq!(source.purposes[&purpose].registered, n);
    }
    assert_eq!(
        source.purposes[&Purpose::TestEvaluation].selected,
        [1, 2, 1, 1, 2, 1, 1, 2, 1]
    );
}

#[test]
fn page_errors_and_every_cancel_boundary_preserve_prefix_and_originals() {
    let (rows, scored) = cached();
    let f = projection(rows);
    let mut source = SourceState::new("synthetic-source", 132, PAIR).unwrap();
    let before = content_hash(&source).unwrap();
    let calls = AtomicUsize::new(0);
    let pending = source
        .prepare(&f, page(0, &rows[..128], &scored[..128]), PAIR, &mut || {
            calls.fetch_add(1, Ordering::SeqCst);
            Ok(())
        })
        .unwrap();
    for stop in 0..calls.load(Ordering::SeqCst) {
        let mut at = 0;
        assert_eq!(
            source
                .prepare(&f, page(0, &rows[..128], &scored[..128]), PAIR, &mut || {
                    let n = at;
                    at += 1;
                    if n == stop { Err(cancelled()) } else { Ok(()) }
                })
                .err()
                .unwrap()
                .code(),
            "cancelled"
        );
        assert_eq!(content_hash(&source).unwrap(), before);
    }
    assert!(
        source
            .prepare(&f, page(1, &rows[..128], &scored[..128]), PAIR, &mut || Ok(
                ()
            ))
            .is_err()
    );
    let mut bad = page(0, &rows[..128], &scored[..128]);
    bad.source_hash = "wrong-source";
    assert!(source.prepare(&f, bad, PAIR, &mut || Ok(())).is_err());
    let mut wrong = f.clone();
    wrong.rows[0].sample_hash = hash("different original");
    assert!(
        source
            .prepare(
                &wrong,
                page(0, &rows[..128], &scored[..128]),
                PAIR,
                &mut || Ok(())
            )
            .is_err()
    );
    assert_eq!(content_hash(&source).unwrap(), before);
    source.commit(pending);
    let prefix = content_hash(&source).unwrap();
    assert!(
        source
            .prepare(&f, page(0, &rows[..128], &scored[..128]), PAIR, &mut || Ok(
                ()
            ))
            .is_err()
    );
    let mut bad = page(1, &rows[128..], &scored[128..]);
    bad.mapping_hashes[0] = hash("other mapping");
    assert!(source.prepare(&f, bad, PAIR, &mut || Ok(())).is_err());
    assert_eq!(content_hash(&source).unwrap(), prefix);
}

#[test]
fn eligible_later_duplicate_cannot_replace_unknown_fixed_main_representative() {
    let mut a = facts(1, &[(2, 11, &["A"])]);
    let mut s = facts(2, &[(1, 11, &["A"])]);
    let mut b = facts(3, &[(1, 11, &["A"]), (1, 25, &["D"])]);
    a.rows[0].isolation.interval.actual_label_end = None;
    a.rows[0].dependency_eligible = false;
    s.rows[0].observation_id = a.rows[0].observation_id.clone();
    b.rows[0].observation_id = a.rows[0].observation_id.clone();
    let hashes = [hash("main-1"), hash("sensitivity"), hash("main-2")];
    let facts = [&a, &s, &b];
    let inputs: Vec<_> = hashes
        .iter()
        .zip(facts)
        .map(|(source_hash, facts)| DependencyGraphSource { source_hash, facts })
        .collect();
    let graph = connect_dependency_graph(&inputs, 0, &|| Ok::<_, DomainError>(())).unwrap();
    let scopes =
        prepare_dependency_scopes(&inputs, &[0, 2], &graph, 0, &|| Ok::<_, DomainError>(()))
            .unwrap();
    let mut sources: Vec<_> = hashes
        .iter()
        .zip(facts)
        .map(|(hash, f)| SourceState::new(hash, f.rows.len(), PAIR).unwrap())
        .collect();
    sources[0].masks = vec![0, 511];
    sources[1].masks = vec![511];
    sources[2].masks = vec![511, 511];
    let before = content_hash(&(&graph, &scopes, &sources)).unwrap();
    let (main, diagnostics) =
        state::summarize(&facts, &graph, &scopes, &sources, true, &mut || Ok(())).unwrap();
    for key in K::ALL {
        assert_eq!(
            (
                main[&key].physical_rows,
                main[&key].representative_rows,
                main[&key].duplicate_rows
            ),
            (3, 2, 1)
        );
        assert_eq!(main[&key].groups.len(), 2);
        assert_eq!(
            main[&key].largest_group_share,
            Some(ValidationDependencyShare {
                numerator: 1,
                denominator: 2
            })
        );
        assert_eq!(
            diagnostics
                .iter()
                .map(|d| d[&key].representative_rows)
                .collect::<Vec<_>>(),
            [1, 1, 2]
        );
    }
    assert_eq!(graph.registered_samples, 5);
    assert_eq!(scopes.main_test.representative_rows, 3);
    assert_eq!(content_hash(&(&graph, &scopes, &sources)).unwrap(), before);
    sources[0].masks[1] = 0;
    sources[2].masks[1] = 0;
    let (main, _) =
        state::summarize(&facts, &graph, &scopes, &sources, true, &mut || Ok(())).unwrap();
    assert_eq!(main[&K::CandidateResponse].physical_rows, 1);
    assert_eq!(main[&K::CandidateResponse].representative_rows, 0);
    assert!(main[&K::CandidateResponse].groups.is_empty());
    assert_eq!(main[&K::CandidateResponse].largest_group_share, None);
}

#[test]
fn non_test_eligibility_and_empty_actual_source_do_not_invent_test_support() {
    for n in [0, 2] {
        let mut f = if n == 0 {
            facts(1, &[])
        } else {
            facts(1, &[(2, 11, &["A"])])
        };
        for row in &mut f.rows {
            row.isolation.stage = Some(ResearchStage::Calibration);
        }
        let id = hash("actual-empty-or-calibration");
        let inputs = [DependencyGraphSource {
            source_hash: &id,
            facts: &f,
        }];
        let graph = connect_dependency_graph(&inputs, 0, &|| Ok::<_, DomainError>(())).unwrap();
        let scopes =
            prepare_dependency_scopes(&inputs, &[0], &graph, 0, &|| Ok::<_, DomainError>(()))
                .unwrap();
        let mut source = SourceState::new(&id, n, PAIR).unwrap();
        source.masks = vec![219; n]; // Candidate and baseline only.
        let (main, diagnostics) =
            state::summarize(&[&f], &graph, &scopes, &[source], false, &mut || Ok(())).unwrap();
        assert_eq!(main.len(), 6);
        assert_eq!(diagnostics.len(), 1);
        for value in main.values().chain(diagnostics[0].values()) {
            assert_eq!((value.physical_rows, value.representative_rows), (0, 0));
            assert!(value.groups.is_empty());
            assert!(value.largest_group_share.is_none());
        }
        assert!(!main.contains_key(&K::CommonResponse));
    }
}

#[test]
fn subset_summary_rejects_misaligned_rows_and_uses_shared_visit_limit() {
    let f = facts(1, &[(2, 11, &["A"])]);
    let id = hash("source");
    let inputs = [DependencyGraphSource {
        source_hash: &id,
        facts: &f,
    }];
    let graph = connect_dependency_graph(&inputs, 0, &|| Ok::<_, DomainError>(())).unwrap();
    let scopes =
        prepare_dependency_scopes(&inputs, &[0], &graph, 0, &|| Ok::<_, DomainError>(())).unwrap();
    let mut s = SourceState::new(&id, 2, PAIR).unwrap();
    s.masks = vec![511; 2];
    let mut count = 0;
    let result = state::summarize(&[&f], &graph, &scopes, &[s.clone()], true, &mut || {
        count += 1;
        Ok(())
    })
    .unwrap();
    let maximum = ValidationRules::baseline().maximum_visits;
    let mut visits = maximum - count;
    let again = state::summarize(&[&f], &graph, &scopes, &[s.clone()], true, &mut || {
        tick(&mut visits, &|| Ok(()))
    })
    .unwrap();
    assert_eq!(visits, maximum);
    assert_eq!(
        content_hash(&result).unwrap(),
        content_hash(&again).unwrap()
    );
    let mut visits = maximum - count + 1;
    assert_eq!(
        state::summarize(&[&f], &graph, &scopes, &[s.clone()], true, &mut || tick(
            &mut visits,
            &|| Ok(())
        ))
        .err()
        .unwrap()
        .code(),
        "capacity_exceeded"
    );
    let before = content_hash(&s).unwrap();
    for stop in [0, count / 2, count - 1] {
        let mut at = 0;
        assert_eq!(
            state::summarize(&[&f], &graph, &scopes, &[s.clone()], true, &mut || {
                let n = at;
                at += 1;
                if n == stop { Err(cancelled()) } else { Ok(()) }
            })
            .err()
            .unwrap()
            .code(),
            "cancelled"
        );
        assert_eq!(content_hash(&s).unwrap(), before);
    }
    assert!(state::summarize(&[&f], &graph, &scopes, &[s.clone()], false, &mut || Ok(())).is_err());
    s.masks.pop();
    assert!(state::summarize(&[&f], &graph, &scopes, &[s], true, &mut || Ok(())).is_err());
}

#[test]
fn complete_nonzero_purpose_counts_are_checked_against_original_probability_totals() {
    let (rows, scored) = cached();
    let f = projection(rows);
    let mut source = SourceState::new("synthetic-source", 132, PAIR).unwrap();
    for (ordinal, (r, s)) in rows.chunks(128).zip(scored.chunks(128)).enumerate() {
        let pending = source
            .prepare(&f, page(ordinal, r, s), PAIR, &mut || Ok(()))
            .unwrap();
        source.commit(pending);
    }
    let a = original_fit(fixture(), ResearchTrack::Common, PAIR.0);
    let b = original_fit(fixture(), ResearchTrack::Common, PAIR.1);
    let (original, _) = collect(rows, ResearchTrack::Common, PAIR, [&a, &b]);
    let mut totals = original.finish(0, &|| Ok(())).unwrap();
    assert!(source.validate_counts(&totals, &mut || Ok(())).unwrap());
    let before = content_hash(&source).unwrap();
    for index in 0..9 {
        source
            .purposes
            .get_mut(&Purpose::TestEvaluation)
            .unwrap()
            .selected[index] += 1;
        assert!(source.validate_counts(&totals, &mut || Ok(())).is_err());
        source
            .purposes
            .get_mut(&Purpose::TestEvaluation)
            .unwrap()
            .selected[index] -= 1;
    }
    assert_eq!(content_hash(&source).unwrap(), before);
    let missing = totals.remove(&Purpose::OutsideRegisteredIntervals).unwrap();
    assert!(source.validate_counts(&totals, &mut || Ok(())).is_err());
    totals.insert(Purpose::OutsideRegisteredIntervals, missing);
    totals
        .get_mut(&Purpose::TestEvaluation)
        .unwrap()
        .baseline_original
        .event_defined = false;
    assert!(source.validate_counts(&totals, &mut || Ok(())).is_err());
    assert_eq!(content_hash(&source).unwrap(), before);
}

#[test]
fn unavailable_calibration_keeps_event_eligibility_without_probability_membership() {
    let (rows, _) = cached();
    let f = super::super::validation_cohorts::tests::common();
    let a = original_fit(f, ResearchTrack::Common, PAIR.0);
    let b = original_fit(f, ResearchTrack::Common, PAIR.1);
    let (_, scored) = collect(rows, ResearchTrack::Common, PAIR, [&a, &b]);
    let mut events = 0;
    for (row, scored) in rows.iter().zip(scored.iter()) {
        let (_, mask) = state::classify(row, scored, PAIR).unwrap();
        events += usize::from(K::BaselineEvent.selected(mask));
        assert!(!K::CandidateProbability.selected(mask));
        assert!(!K::BaselineProbability.selected(mask));
        assert!(!K::CommonProbability.selected(mask));
    }
    assert!(events > 0);
}
