//! Synthetic historical snapshots and design points; never evidence of a live historical source.
use super::b2_tests::{b2, shared_market};
use super::tests::{
    context, examples, predict, prepared_for, priced_examples_with_members, successful,
};
use super::*;
use crate::domain::{
    comparison_cohorts::tests::{Case, case},
    comparison_concept_features::{
        ComparisonConceptInput, ComparisonConceptMembership, ComparisonConceptSnapshot,
        ComparisonConceptSnapshotKind, concept_features,
    },
    comparison_features::{ComparisonFeatureCell, ComparisonFeatureValue},
    comparison_scaling::tests::{identify, value},
    comparison_statistics::tests::{dependencies, stage},
    research_capabilities::ResearchFeatureFamily,
    research_partitions::ResearchStage,
    research_request::ResearchTrack,
    time::TimeEvidence,
};
use chrono::Duration;

pub(super) fn b3(cases: &[Case], track: ResearchTrack) -> Result<ComparisonLinearCandidates> {
    let c = &cases[0];
    let (scaler, stats) = prepared_for(cases, ResearchBaseline::B3, track, &dependencies(cases))?;
    fit_b3_candidates(
        &c.capabilities,
        context(c, &scaler, cases.len(), &ComparisonRules::baseline()),
        &stats,
    )
}
#[derive(Clone, Copy)]
enum SnapshotCase {
    Historical,
    Current,
    FutureEffective,
    Expired,
    Absent,
    UnknownMember,
    MissingMember,
    Empty,
}

fn concept_input(
    c: &Case,
    kind: SnapshotCase,
) -> (
    ComparisonConceptInput,
    BTreeMap<String, ComparisonSourceReference>,
) {
    let trigger = c.context.trigger_at;
    let members: Vec<_> = (1..=4).map(|i| format!("TEST.{i:06}.SZ")).collect();
    let mut memberships: Vec<_> = members
        .iter()
        .zip([vec!["A", "B"], vec!["A"], vec!["C"], vec![]])
        .map(|(id, concepts)| ComparisonConceptMembership {
            security_id: id.clone(),
            concept_ids: Some(concepts.into_iter().map(String::from).collect()),
        })
        .collect();
    match kind {
        SnapshotCase::UnknownMember => memberships[3].concept_ids = None,
        SnapshotCase::MissingMember => {
            memberships.pop();
        }
        SnapshotCase::Empty => {
            for m in &mut memberships {
                m.concept_ids = Some(vec![]);
            }
        }
        _ => {}
    }
    let snapshot_kind = if matches!(kind, SnapshotCase::Current) {
        ComparisonConceptSnapshotKind::Current
    } else {
        ComparisonConceptSnapshotKind::Historical
    };
    let from = if matches!(kind, SnapshotCase::FutureEffective) {
        trigger + Duration::seconds(1)
    } else {
        trigger - Duration::days(30)
    };
    let until = matches!(kind, SnapshotCase::Expired).then_some(trigger);
    let reference = ComparisonSourceReference {
        family: ResearchFeatureFamily::HistoricalConcept,
        source_key: "synthetic-b3-historical-mapping".into(),
        root_hash: content_hash(&("synthetic-concept-original-members", &members)).unwrap(),
        content_hash: content_hash(&(snapshot_kind, from, until, &memberships)).unwrap(),
        source_as_of: trigger - Duration::days(10),
        known_at: TimeEvidence::Trusted {
            at: trigger - Duration::days(10),
            evidence: "synthetic".into(),
        },
        received_at: trigger - Duration::days(10),
        provenance: c.context.provenance,
    };
    let id = reference.fingerprint().unwrap();
    let mut sources = c.sources.clone();
    sources.insert(id.clone(), reference);
    let snapshot = (!matches!(kind, SnapshotCase::Absent)).then_some(ComparisonConceptSnapshot {
        kind: snapshot_kind,
        effective_from: from,
        effective_until: until,
        memberships,
        source: id,
    });
    (
        ComparisonConceptInput {
            context: c.context.clone(),
            members,
            snapshot,
        },
        sources,
    )
}
fn attach_concepts(cases: &mut [Case], kind: SnapshotCase) -> Vec<ComparisonFeatureCell> {
    let (input, sources) = concept_input(&cases[0], kind);
    let original = serde_json::to_vec(&input).unwrap();
    let cells = concept_features(&input, &sources, &ComparisonRules::baseline()).unwrap();
    assert_eq!(original, serde_json::to_vec(&input).unwrap());
    for c in cases {
        c.cells[7..11].clone_from_slice(&cells);
        c.sources = sources.clone();
    }
    cells
}

#[test]
fn comparison_b3_fit_complete_eleven_column_path_uses_same_original_member_denominator() {
    let mut cases = priced_examples_with_members(36, 4);
    shared_market(&mut cases, 100);
    let concepts = attach_concepts(&mut cases, SnapshotCase::Historical);
    assert_eq!(
        concepts
            .iter()
            .map(|c| match &c.value {
                ComparisonFeatureValue::Observed { value } => value.as_str(),
                _ => panic!("full concepts"),
            })
            .collect::<Vec<_>>(),
        ["0.75", "0.5", "1", "3"]
    );
    assert!(cases.iter().all(|c| {
        c.cells[..4]
            .iter()
            .chain(&c.cells[7..11])
            .all(|v| v.coverage.covered == 4 && v.coverage.expected == Some(4))
    }));
    for (c, s) in cases[32..35].iter_mut().zip([
        ResearchStage::Tune,
        ResearchStage::Calibration,
        ResearchStage::Test,
    ]) {
        stage(c, s);
    }
    cases[35].unknown();
    identify(&mut cases[35], 35);
    let base = b2(&cases, ResearchTrack::Detector).unwrap();
    let model = b3(&cases, ResearchTrack::Detector).unwrap();
    successful(&model);
    assert_eq!(model.training().used_samples, 32);
    assert_eq!(
        model.original_capability(),
        &cases[0].capabilities.baselines[&ResearchBaseline::B3]
    );
    assert_eq!(
        model.original_capability().actual_name,
        "B1+market_proxy+historical_concept"
    );
    assert_eq!(
        model.original_capability().status,
        ResearchCapabilityStatus::Degraded
    );
    assert!(
        model
            .original_capability()
            .missing_families
            .contains(&ResearchFeatureFamily::HistoricalIndustry)
    );
    assert!(
        model
            .original_capability()
            .missing_families
            .contains(&ResearchFeatureFamily::HistoricalStyle)
    );
    assert_eq!(&model.scaler().columns()[..7], base.scaler().columns());
    assert_eq!(
        model.scaler().columns()[7..]
            .iter()
            .map(|c| c.key.as_str())
            .collect::<Vec<_>>(),
        [
            "concept_member_fraction",
            "concept_largest_fraction",
            "concept_mean_memberships",
            "concept_distinct_count"
        ]
    );
    for (a, b) in base.candidates().iter().zip(model.candidates()) {
        let a = a.solution.as_ref().unwrap();
        let b = b.solution.as_ref().unwrap();
        assert_eq!(a.coefficients(), &b.coefficients()[..7]);
        assert_eq!(&b.coefficients()[7..], ["0", "0", "0", "0"]);
        assert_eq!(a.intercept(), b.intercept());
    }
    for (i, c) in cases.iter().enumerate() {
        let prediction = predict(&model, c).unwrap();
        assert_eq!(prediction.scores, predict(&base, c).unwrap().scores);
        assert_eq!(prediction.in_sample, i < 32 || i == 35);
        assert_eq!(prediction.label_use_eligible, i != 35);
    }
    assert_eq!(model, b3(&cases, ResearchTrack::Detector).unwrap());
}

#[test]
fn comparison_b3_fit_current_future_expired_absent_and_partial_snapshots_remain_missing() {
    let mut original = priced_examples_with_members(32, 4);
    shared_market(&mut original, 100);
    attach_concepts(&mut original, SnapshotCase::Historical);
    let fitted = b3(&original, ResearchTrack::Detector).unwrap();
    for kind in [
        SnapshotCase::Current,
        SnapshotCase::FutureEffective,
        SnapshotCase::Expired,
        SnapshotCase::Absent,
        SnapshotCase::UnknownMember,
        SnapshotCase::MissingMember,
    ] {
        let mut cases = original.clone();
        let cells = attach_concepts(&mut cases, kind);
        let expected_covered = if matches!(
            kind,
            SnapshotCase::UnknownMember | SnapshotCase::MissingMember
        ) {
            3
        } else {
            0
        };
        assert!(cells.iter().all(
            |c| matches!(c.value, ComparisonFeatureValue::Missing { .. })
                && c.coverage.covered == expected_covered
                && c.coverage.expected == Some(4)
        ));
        let model = b3(&cases, ResearchTrack::Detector).unwrap();
        assert_eq!(model.registered_samples, 32);
        assert_eq!(model.scaler().columns().len(), 11);
        assert_eq!(model.training().used_samples, 0);
        assert!(
            model
                .training()
                .exclusions
                .contains(&ComparisonTrainingExclusion::NoTrainingData)
        );
        assert!(
            !model
                .training()
                .exclusions
                .contains(&ComparisonTrainingExclusion::Unsupported)
        );
        assert!(
            model
                .candidates()
                .iter()
                .all(|c| c.status == ComparisonCandidateFitStatus::TrainingUnavailable)
        );
        assert!(
            predict(&fitted, &cases[0])
                .unwrap()
                .scores
                .iter()
                .all(|s| s.status == ComparisonCandidateScoreStatus::InputExcluded)
        );
    }
}

#[test]
fn comparison_b3_fit_complete_empty_mapping_is_usable_zero_and_keeps_all_members() {
    let mut cases = priced_examples_with_members(32, 4);
    shared_market(&mut cases, 100);
    let cells = attach_concepts(&mut cases, SnapshotCase::Empty);
    assert!(cells.iter().all(
        |c| matches!(c.value, ComparisonFeatureValue::KnownAbsence { .. })
            && c.coverage.covered == 4
            && c.coverage.expected == Some(4)
    ));
    let model = b3(&cases, ResearchTrack::Detector).unwrap();
    successful(&model);
    assert_eq!(model.training().used_samples, 32);
    assert!(
        model.scaler().columns()[7..]
            .iter()
            .all(|c| c.bounds.as_ref().unwrap().constant
                && c.bounds.as_ref().unwrap().minimum == "0")
    );
    assert_eq!(
        predict(&model, &cases[0]).unwrap().scores,
        predict(&b2(&cases, ResearchTrack::Detector).unwrap(), &cases[0])
            .unwrap()
            .scores
    );
}

#[test]
fn comparison_b3_fit_each_historical_column_is_used_without_dropping_the_base_seven() {
    // Independent synthetic numeric design points, not a claimed historical mapping source.
    for column in 7..11 {
        let mut cases = examples(32);
        for (i, c) in cases.iter_mut().enumerate() {
            value(c, 0, "0");
            value(c, column, if i % 2 == 1 { "1" } else { "0" });
        }
        let model = b3(&cases, ResearchTrack::Detector).unwrap();
        successful(&model);
        let solution = model.candidates()[0].solution.as_ref().unwrap();
        assert_eq!(solution.coefficients().len(), 11);
        for (i, coefficient) in solution.coefficients().iter().enumerate() {
            assert_eq!(coefficient, if i == column { "1.99203187251" } else { "0" });
        }
        assert_eq!(
            predict(&model, &cases[1]).unwrap().scores[0]
                .value
                .as_deref(),
            Some("2.996015936255")
        );
    }
}

#[test]
fn comparison_b3_fit_numeric_concepts_cannot_upgrade_original_missing_source() {
    let mut cases = examples(32);
    let unavailable = case(&[ResearchFeatureFamily::HistoricalConcept]);
    for c in &mut cases {
        c.capabilities = unavailable.capabilities.clone();
        c.schema = unavailable.schema.clone();
    }
    // All four observed numeric placeholders deliberately remain present; capability is independent.
    assert!(
        cases[0].cells[7..11]
            .iter()
            .all(|c| matches!(c.value, ComparisonFeatureValue::Observed { .. }))
    );
    let model = b3(&cases, ResearchTrack::Common).unwrap();
    assert_eq!(
        model.original_capability(),
        &unavailable.capabilities.baselines[&ResearchBaseline::B3]
    );
    assert_eq!(
        model.original_capability().status,
        ResearchCapabilityStatus::Unsupported
    );
    assert!(
        model
            .training()
            .exclusions
            .contains(&ComparisonTrainingExclusion::Unsupported)
    );
    assert_eq!(model.scaler().columns().len(), 11);
    assert_eq!(model.registered_samples, 32);
    assert!(
        model
            .candidates()
            .iter()
            .all(|c| c.status == ComparisonCandidateFitStatus::TrainingUnavailable)
    );
    for c in &mut cases {
        c.missing("concept_member_fraction");
    }
    successful(&b2(&cases, ResearchTrack::Common).unwrap());
    let supported = examples(32);
    for c in &mut cases {
        c.capabilities = supported[0].capabilities.clone();
        c.schema = supported[0].schema.clone();
    }
    assert_eq!(
        b2(&cases, ResearchTrack::Common)
            .unwrap()
            .training()
            .used_samples,
        0
    );
    successful(&b2(&cases, ResearchTrack::Detector).unwrap());
}

#[test]
fn comparison_b3_fit_concept_changes_affect_b3_without_changing_b2_or_future_training() {
    let mut cases = examples(35);
    for (c, s) in cases[32..].iter_mut().zip([
        ResearchStage::Tune,
        ResearchStage::Calibration,
        ResearchStage::Test,
    ]) {
        stage(c, s);
    }
    let b2_before = b2(&cases, ResearchTrack::Detector).unwrap();
    let before = b3(&cases, ResearchTrack::Detector).unwrap();
    for (i, c) in cases[..32].iter_mut().enumerate() {
        value(c, 7, if i % 2 == 1 { "1" } else { "0" });
    }
    let changed = b3(&cases, ResearchTrack::Detector).unwrap();
    assert_ne!(before.parameter_hash(), changed.parameter_hash());
    assert_eq!(
        b2_before.parameter_hash(),
        b2(&cases, ResearchTrack::Detector)
            .unwrap()
            .parameter_hash()
    );
    let mut invalid = cases.clone();
    value(&mut invalid[34], 7, "100");
    assert_eq!(
        b3(&invalid, ResearchTrack::Detector).unwrap_err().field,
        "comparison_feature_unit"
    );
    for c in &mut cases[32..] {
        value(c, 7, "0.25");
    }
    let future_changed = b3(&cases, ResearchTrack::Detector).unwrap();
    assert_eq!(changed.parameter_hash(), future_changed.parameter_hash());
    assert_eq!(changed.candidates(), future_changed.candidates());
    assert_ne!(changed.content_hash(), future_changed.content_hash());
}

#[test]
fn comparison_b3_fit_known_disclosure_and_late_receipt_remain_separate_time_boundaries() {
    let mut cases = priced_examples_with_members(32, 4);
    shared_market(&mut cases, 100);
    attach_concepts(&mut cases, SnapshotCase::Historical);
    let model = b3(&cases, ResearchTrack::Detector).unwrap();
    let (mut input, mut sources) = concept_input(&cases[0], SnapshotCase::Historical);
    let old = input.snapshot.as_ref().unwrap().source.clone();
    let mut reference = sources[&old].clone();
    reference.received_at = cases[0].context.trigger_at + Duration::days(10);
    let late = reference.fingerprint().unwrap();
    sources.insert(late.clone(), reference.clone());
    input.snapshot.as_mut().unwrap().source = late;
    let cells = concept_features(&input, &sources, &ComparisonRules::baseline()).unwrap();
    let mut late_query = cases[0].clone();
    late_query.sources = sources.clone();
    late_query.cells[7..11].clone_from_slice(&cells);
    assert_eq!(
        predict(&model, &late_query).unwrap().scores,
        predict(&model, &cases[0]).unwrap().scores
    );
    assert!(reference.received_at > cases[0].context.trigger_at);
    reference.known_at = TimeEvidence::Trusted {
        at: cases[0].context.trigger_at + Duration::seconds(1),
        evidence: "synthetic future disclosure".into(),
    };
    let new = reference.fingerprint().unwrap();
    sources.insert(new.clone(), reference);
    input.snapshot.as_mut().unwrap().source = new.clone();
    assert!(concept_features(&input, &sources, &ComparisonRules::baseline()).is_err());
    let mut query = cases[0].clone();
    query.sources = sources;
    for c in &mut query.cells[7..11] {
        c.sources = vec![new.clone()];
    }
    assert!(predict(&model, &query).is_err());
}

#[test]
fn comparison_b3_fit_rejects_b2_statistics_and_keeps_b2_required_families() {
    let cases = examples(32);
    let (scaler, stats) = prepared_for(
        &cases,
        ResearchBaseline::B2,
        ResearchTrack::Detector,
        &dependencies(&cases),
    )
    .unwrap();
    assert!(
        fit_b3_candidates(
            &cases[0].capabilities,
            context(&cases[0], &scaler, 32, &ComparisonRules::baseline()),
            &stats
        )
        .is_err()
    );
    for family in [
        ResearchFeatureFamily::PriceHistory,
        ResearchFeatureFamily::TurnoverHistory,
        ResearchFeatureFamily::MarketProxy,
    ] {
        let unavailable = case(&[family]);
        let mut rows = cases.clone();
        for c in &mut rows {
            c.capabilities = unavailable.capabilities.clone();
            c.schema = unavailable.schema.clone();
        }
        let model = b3(&rows, ResearchTrack::Detector).unwrap();
        assert_eq!(
            model.original_capability().status,
            ResearchCapabilityStatus::Unsupported
        );
        assert!(
            model
                .training()
                .exclusions
                .contains(&ComparisonTrainingExclusion::Unsupported)
        );
        assert!(model.candidates().iter().all(|c| c.solution.is_none()));
        assert_eq!(model.scaler().columns().len(), 11);
    }
}
