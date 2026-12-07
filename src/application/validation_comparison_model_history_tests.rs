use super::*;
use crate::domain::{
    comparison_l2::solve_training_l2, comparison_rules::ComparisonRules,
    comparison_statistics::ComparisonMoments, policy::content_hash,
};

#[test]
fn published_candidate_evidence_preserves_fitted_unavailable_and_full_numeric_failure() {
    let error = DomainError::new("numerical_failure", "synthetic_fit", "original failure");
    let moments = ComparisonMoments {
        eligible_samples: 2,
        sample_count: 2,
        positive_samples: None,
        combined_groups: [content_hash(&"synthetic-group").unwrap()].into(),
        sum_x: vec!["0".into()],
        sum_y: "4".into(),
        sum_xx: vec![vec!["0.5".into()]],
        sum_xy: vec!["1".into()],
        sum_yy: "10".into(),
    };
    let solution = solve_training_l2(&moments, "0.1", &ComparisonRules::baseline()).unwrap();
    let root = solution.parameter_hash().to_owned();
    let rows = vec![
        ComparisonCandidateFit {
            penalty: "0.1".into(),
            status: ComparisonCandidateFitStatus::Fitted,
            solution: Some(solution),
            error: None,
        },
        ComparisonCandidateFit {
            penalty: "0".into(),
            status: ComparisonCandidateFitStatus::TrainingUnavailable,
            solution: None,
            error: None,
        },
        ComparisonCandidateFit {
            penalty: "0.1250000000000000000000000001".into(),
            status: ComparisonCandidateFitStatus::NumericalFailure,
            solution: None,
            error: Some(error.clone()),
        },
    ];
    let result = fits(&rows);
    assert_eq!(result.len(), 3);
    assert_eq!(result[0].status, ComparisonCandidateFitStatus::Fitted);
    assert_eq!(result[0].parameter_hash.as_deref(), Some(root.as_str()));
    assert_eq!(
        result[1].status,
        ComparisonCandidateFitStatus::TrainingUnavailable
    );
    assert!(result[1].error.is_none() && result[1].parameter_hash.is_none());
    assert_eq!(result[2].penalty, rows[2].penalty);
    assert_eq!(
        result[2].status,
        ComparisonCandidateFitStatus::NumericalFailure
    );
    assert_eq!(result[2].error, Some(error));
    assert!(result[2].parameter_hash.is_none());
}

#[test]
fn seven_model_bits_select_only_the_original_purpose_and_keep_physical_rows() {
    let purposes = [
        Some(ResearchStage::Train),
        Some(ResearchStage::Tune),
        Some(ResearchStage::Calibration),
        Some(ResearchStage::Test),
        None,
    ];
    let mut rows = Vec::new();
    for purpose in purposes {
        for bit in 0..7 {
            rows.push((purpose, format!("synthetic-{purpose:?}-{bit}"), 1u8 << bit));
        }
    }
    rows.push((
        Some(ResearchStage::Train),
        "zero-response-still-eligible".into(),
        0x7f,
    ));
    rows.push((Some(ResearchStage::Train), "unknown-not-eligible".into(), 0));
    rows.push((
        Some(ResearchStage::Train),
        "same-canonical-distinct-physical".into(),
        0x7f,
    ));
    for (bit, baseline) in ResearchBaseline::ALL.into_iter().enumerate() {
        for stage in [ResearchStage::Train, ResearchStage::Tune] {
            let mut visits = 0;
            let actual = collect_ids(
                rows.iter().map(|(s, id, m)| (*s, id.as_str(), *m)),
                baseline,
                stage,
                &mut visits,
                &|| Ok(()),
            )
            .unwrap();
            let mut expected = vec![format!("synthetic-{:?}-{bit}", Some(stage))];
            if stage == ResearchStage::Train {
                expected.extend([
                    "zero-response-still-eligible".into(),
                    "same-canonical-distinct-physical".into(),
                ]);
            }
            expected.sort();
            assert_eq!(actual, expected);
            assert_eq!(visits, rows.len());
        }
    }
}
#[test]
fn eligibility_scan_inherits_exact_visits_cancels_and_rejects_unknown_model_bits() {
    use std::sync::atomic::{AtomicUsize, Ordering};
    let r = ValidationRules::baseline();
    let rows = [
        (Some(ResearchStage::Train), "original", 1),
        (Some(ResearchStage::Test), "test", 1),
    ];
    let mut v = r.maximum_visits - 2;
    assert_eq!(
        collect_ids(
            rows,
            ResearchBaseline::B0,
            ResearchStage::Train,
            &mut v,
            &|| Ok(())
        )
        .unwrap(),
        ["original"]
    );
    assert_eq!(v, r.maximum_visits);
    let mut v = r.maximum_visits - 1;
    assert_eq!(
        collect_ids(
            rows,
            ResearchBaseline::B0,
            ResearchStage::Train,
            &mut v,
            &|| Ok(())
        )
        .unwrap_err()
        .code(),
        "capacity_exceeded"
    );
    for stop in 0..=2 {
        let calls = AtomicUsize::new(0);
        let mut v = 0;
        let check = || {
            if calls.fetch_add(1, Ordering::SeqCst) == stop {
                Err(crate::application::error::AppError::WorkTimeout)
            } else {
                Ok(())
            }
        };
        assert_eq!(
            collect_ids(
                rows,
                ResearchBaseline::B0,
                ResearchStage::Train,
                &mut v,
                &check
            )
            .unwrap_err()
            .code(),
            "work_timeout"
        );
    }
    let mut v = 0;
    assert!(
        collect_ids(
            [(None, "outside", 0x80)],
            ResearchBaseline::B0,
            ResearchStage::Train,
            &mut v,
            &|| Ok(())
        )
        .is_err()
    );
    assert!(
        collect_ids(
            [],
            ResearchBaseline::B0,
            ResearchStage::Train,
            &mut v,
            &|| Ok(())
        )
        .unwrap()
        .is_empty()
    );
}
