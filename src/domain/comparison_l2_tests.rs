//! Synthetic exact moments and independent hand solutions; no statistical validity claim.
use super::*;
use crate::domain::policy::content_hash;
use std::collections::BTreeSet;

fn d(value: &str) -> Decimal {
    number(value).unwrap()
}
fn blank(p: usize, n: usize) -> ComparisonMoments {
    ComparisonMoments {
        eligible_samples: n,
        sample_count: n,
        positive_samples: None,
        combined_groups: (0..n.min(3))
            .map(|i| content_hash(&("synthetic-l2-group", i)).unwrap())
            .collect(),
        sum_x: vec!["0".into(); p],
        sum_y: "0".into(),
        sum_xx: vec![vec!["0".into(); p]; p],
        sum_xy: vec!["0".into(); p],
        sum_yy: "0".into(),
    }
}
fn linear() -> ComparisonMoments {
    // x=[-1/2,1/2], y=[1,3]. Cov(x,y)=1/2 and Var(x)=1/4.
    let mut m = blank(1, 2);
    m.sum_y = "4".into();
    m.sum_xx[0][0] = "0.5".into();
    m.sum_xy[0] = "1".into();
    m.sum_yy = "10".into();
    m
}
fn solve(m: &ComparisonMoments, penalty: &str) -> Result<ComparisonL2Solution> {
    solve_training_l2(m, penalty, &ComparisonRules::baseline())
}
fn close(actual: &str, exact: &str) {
    assert!(
        difference(d(actual), d(exact)).unwrap().abs() <= d("0.000000001"),
        "{actual} vs {exact}"
    );
}

#[test]
fn comparison_l2_hand_coefficients_match_mean_square_penalty_grid() {
    let m = linear();
    let before = m.clone();
    for (lambda, a, beta) in [
        ("0.001", "0.251", "1.99203187251"),
        ("0.01", "0.26", "1.923076923077"),
        ("0.1", "0.35", "1.428571428571"),
    ] {
        let result = solve(&m, lambda).unwrap();
        assert_eq!(result.coefficients(), [beta]);
        assert_eq!(result.intercept(), "2");
        assert_eq!(result.equation().matrix, vec![vec![a.to_string()]]);
        assert_eq!(result.equation().right_hand_side, ["0.5"]);
        assert_eq!(result.residual().limit, "0.000000015");
        assert!(d(&result.residual().infinity_norm) <= d(&result.residual().limit));
        assert_eq!(result.pivot_rows(), [0]);
    }
    assert_eq!(m, before);
}

#[test]
fn comparison_l2_intercept_is_unpenalized_and_uses_registered_product_rounding() {
    // Shift x to [0,1]. Slope is unchanged; b = 2 - Q12(beta/2).
    let mut m = linear();
    m.sum_x[0] = "1".into();
    m.sum_xx[0][0] = "1".into();
    m.sum_xy[0] = "3".into();
    let actual = solve(&m, "0.1").unwrap();
    assert_eq!(actual.coefficients(), ["1.428571428571"]);
    assert_eq!(actual.intercept(), "1.285714285714");
    assert_eq!(actual.mean_x, ["0.5"]);
    assert_eq!(actual.mean_y, "2");
    assert_eq!(actual.equation().matrix, vec![vec!["0.35".to_string()]]);
}

#[test]
fn comparison_l2_doubling_observations_does_not_change_mean_loss_penalty() {
    let m = linear();
    let a = solve(&m, "0.1").unwrap();
    let mut twice = m;
    twice.sample_count *= 2;
    twice.eligible_samples *= 2;
    for raw in twice
        .sum_x
        .iter_mut()
        .chain(&mut twice.sum_xy)
        .chain(twice.sum_xx.iter_mut().flatten())
        .chain([&mut twice.sum_y, &mut twice.sum_yy])
    {
        *raw = canonical(product(d(raw), Decimal::TWO).unwrap());
    }
    let b = solve(&twice, "0.1").unwrap();
    assert_eq!(a.coefficients(), b.coefficients());
    assert_eq!(a.intercept(), b.intercept());
    assert_eq!(a.parameter_hash(), b.parameter_hash());
    assert_ne!(a.content_hash(), b.content_hash());
}

#[test]
fn comparison_l2_collinear_columns_keep_regularized_unique_solution() {
    let mut m = blank(2, 2);
    m.sum_y = "4".into();
    m.sum_yy = "10".into();
    m.sum_xx = vec![vec!["0.5".into(); 2]; 2];
    m.sum_xy = vec!["1".into(); 2];
    let actual = solve(&m, "0.1").unwrap();
    // (.35+.25)*beta=.5, so each beta=5/6 rather than a dropped or arbitrary column.
    assert_eq!(actual.coefficients().len(), 2);
    for b in actual.coefficients() {
        close(b, "0.833333333333");
    }
    assert_eq!(actual.intercept(), "2");
    assert_eq!(actual, solve(&m, "0.1").unwrap());
}

#[test]
fn comparison_l2_constant_columns_produce_proven_zero_coefficients_not_fallbacks() {
    for constant in [false, true] {
        let mut m = blank(2, 2);
        m.sum_y = "4".into();
        m.sum_yy = "10".into();
        if constant {
            m.sum_x = vec!["0.5".into(); 2];
            m.sum_xx = vec![vec!["0.125".into(); 2]; 2];
            m.sum_xy = vec!["1".into(); 2];
        }
        let actual = solve(&m, "0.001").unwrap();
        assert_eq!(actual.coefficients(), ["0", "0"]);
        assert_eq!(actual.intercept(), "2");
        assert_eq!(
            actual.equation().matrix,
            vec![
                vec!["0.001".to_string(), "0".to_string()],
                vec!["0".to_string(), "0.001".to_string()]
            ]
        );
        assert_eq!(actual.residual().values, ["0", "0"]);
    }
}

#[test]
fn comparison_l2_signed_response_and_subprecision_original_labels_are_preserved() {
    let mut m = linear();
    m.sum_y = "-4".into();
    m.sum_xy[0] = "-1".into();
    let actual = solve(&m, "0.1").unwrap();
    assert_eq!(actual.coefficients(), ["-1.428571428571"]);
    assert_eq!(actual.intercept(), "-2");
    let mut tiny = blank(1, 2);
    tiny.sum_y = "0.0000000000002".into();
    let before = tiny.clone();
    let actual = solve(&tiny, "0.1").unwrap();
    assert_eq!(actual.mean_y, "0");
    assert_eq!(actual.intercept(), "0");
    assert_eq!(tiny, before);
    // Mean rounding is one explicit model operation, not a mutation of the raw statistic.
    assert_eq!(tiny.sum_y, "0.0000000000002");
}

#[test]
fn comparison_l2_pivot_ties_choose_original_equation_row_after_prior_swap() {
    let matrix = vec![
        vec![d("1"), d("2"), d("0")],
        vec![d("1"), d("0"), d("1")],
        vec![d("2"), d("2"), d("0")],
    ];
    let rhs = vec![d("5"), d("4"), d("6")];
    let (beta, order) = eliminate(&matrix, &rhs).unwrap();
    assert_eq!(canonical_vector(&beta), ["1", "2", "3"]);
    assert_eq!(order, [2, 0, 1]); // Second pivot ties ±1; original row 0 wins over current row 1.
    assert_eq!(
        residual(&matrix, &rhs, &beta, &ComparisonRules::baseline())
            .unwrap()
            .infinity_norm,
        "0"
    );
}

#[test]
fn comparison_l2_zero_pivot_returns_explicit_singular_failure() {
    let matrix = vec![vec![d("1"), d("1")]; 2];
    let rhs = vec![d("2"); 2];
    let error = eliminate(&matrix, &rhs).unwrap_err();
    assert_eq!(
        (error.code.as_str(), error.field.as_str()),
        ("numerical_failure", "comparison_l2_singular")
    );
    // Corrupt but shape-valid synthetic sufficient moments also cannot yield default coefficients.
    let mut m = blank(1, 1);
    m.sum_x[0] = "0.1".into();
    assert_eq!(
        solve(&m, "0.01").unwrap_err().field,
        "comparison_l2_singular"
    );
}

#[test]
fn comparison_l2_residual_uses_original_matrix_and_inclusive_absolute_relative_bound() {
    let rules = ComparisonRules::baseline();
    let matrix = vec![vec![d("1")]];
    for (rhs, bound, accepted, rejected) in [
        ("0", "0.00000001", "0.00000001", "0.000000010001"),
        ("1", "0.00000002", "1.00000002", "1.000000020001"),
        (
            "10000000",
            "0.10000001",
            "10000000.10000001",
            "10000000.100000010001",
        ),
    ] {
        let r = residual(&matrix, &[d(rhs)], &[d(accepted)], &rules).unwrap();
        assert_eq!(r.limit, bound);
        assert_eq!(r.infinity_norm, bound);
        let e = residual(&matrix, &[d(rhs)], &[d(rejected)], &rules).unwrap_err();
        assert_eq!(
            (e.code.as_str(), e.field.as_str()),
            ("numerical_failure", "comparison_l2_residual")
        );
    }
    let original = equation(&linear(), d("0.1")).unwrap();
    assert!(residual(&original.matrix, &original.rhs, &[d("0.5")], &rules).is_err());
}

#[test]
fn comparison_l2_checked_overflow_and_precision_loss_are_not_hidden_by_quantization() {
    let mut m = blank(1, 1);
    m.sum_x[0] = Decimal::MAX.to_string();
    assert_eq!(solve(&m, "0.1").unwrap_err().code, "numerical_failure");
    assert_eq!(
        multiply(d("0.0000000000000000000000000001"), d("0.1"))
            .unwrap_err()
            .code,
        "numerical_failure"
    );
    let matrix = vec![vec![d("0.1")]];
    assert_eq!(
        eliminate(&matrix, &[Decimal::MAX]).unwrap_err().code,
        "numerical_failure"
    );
}

#[test]
fn comparison_l2_rejects_bad_shapes_asymmetry_counts_and_noncanonical_moments() {
    for variant in 0..8 {
        let mut m = blank(2, 2);
        match variant {
            0 => {
                m.sum_xx.pop();
            }
            1 => {
                m.sum_xy.pop();
            }
            2 => m.sum_xx[0][1] = "1".into(),
            3 => m.eligible_samples = 1,
            4 => m.sum_y = "NaN".into(),
            5 => m.sum_y = "0.0".into(),
            6 => m.combined_groups = BTreeSet::new(),
            _ => m.positive_samples = Some(3),
        }
        assert!(solve(&m, "0.1").is_err(), "{variant}");
    }
}

#[test]
fn comparison_l2_capacity_empty_training_and_unregistered_policy_are_explicit() {
    for penalty in ["0", "-0.1", "0.10", "0.2", "NaN"] {
        assert_eq!(
            solve(&linear(), penalty).unwrap_err().field,
            "comparison_l2_penalty"
        );
    }
    assert_eq!(
        solve(&blank(1, 0), "0.1").unwrap_err().code,
        "insufficient_data"
    );
    assert_eq!(
        solve(&blank(0, 1), "0.1").unwrap_err().field,
        "comparison_l2_training"
    );
    assert_eq!(
        solve(&blank(49, 2), "0.1").unwrap_err().code,
        "capacity_exceeded"
    );
    assert_eq!(
        solve(&blank(1, 65537), "0.1").unwrap_err().code,
        "capacity_exceeded"
    );
    let mut rules = ComparisonRules::baseline();
    rules.residual_absolute_tolerance = "1".into();
    assert!(solve_training_l2(&linear(), "0.1", &rules).is_err());
}

#[test]
fn comparison_l2_maximum_48_columns_preserve_order_and_bounded_output() {
    // 48 balanced orthogonal columns from a 64-row ±1/2 design; y=3+2*x_0.
    let mut m = blank(48, 64);
    m.sum_y = "192".into();
    m.sum_yy = "640".into();
    m.sum_xy[0] = "32".into();
    for i in 0..48 {
        m.sum_xx[i][i] = "16".into();
    }
    let actual = solve(&m, "0.1").unwrap();
    assert_eq!(actual.coefficients().len(), 48);
    assert_eq!(actual.coefficients()[0], "1.428571428571");
    assert!(actual.coefficients()[1..].iter().all(|b| b == "0"));
    assert_eq!(actual.pivot_rows(), (0..48).collect::<Vec<_>>());
    assert_eq!(actual.intercept(), "3");
    assert!(
        serde_json::to_vec(&actual).unwrap().len()
            < ComparisonRules::baseline().maximum_sample_bytes
    );
}

#[test]
fn comparison_l2_training_audit_and_numeric_parameter_identity_are_separate() {
    let mut m = linear();
    let before = solve(&m, "0.1").unwrap();
    m.combined_groups = (0..2)
        .map(|i| content_hash(&("synthetic-changed-audit", i)).unwrap())
        .collect();
    let after = solve(&m, "0.1").unwrap();
    assert_eq!(before.parameter_hash(), after.parameter_hash());
    assert_ne!(before.content_hash(), after.content_hash());
    let repeat = solve(&m, "0.1").unwrap();
    assert_eq!(
        serde_json::to_vec(&after).unwrap(),
        serde_json::to_vec(&repeat).unwrap()
    );
    m.sum_xy[0] = "2".into();
    assert_ne!(
        solve(&m, "0.1").unwrap().parameter_hash(),
        after.parameter_hash()
    );
}

#[test]
fn comparison_l2_actual_statistics_path_never_uses_tune_calibration_or_test_labels() {
    use crate::domain::{
        comparison_scaling::tests::{inputs, value},
        comparison_statistics::tests::{label, run, stage},
        research_capabilities::ResearchBaseline,
        research_partitions::ResearchStage,
    };
    let mut cases = inputs(&["-2", "6", "4", "100", "200"]);
    for (c, y) in cases.iter_mut().zip(["1", "3", "2", "999", "888"]) {
        label(c, y);
    }
    stage(&mut cases[2], ResearchStage::Tune);
    stage(&mut cases[3], ResearchStage::Calibration);
    stage(&mut cases[4], ResearchStage::Test);
    let statistics = run(&cases, ResearchBaseline::B1).unwrap();
    let before = solve(statistics.training(), "0.1").unwrap();
    for c in &mut cases[2..] {
        value(c, 0, "-9");
        label(c, "-999");
    }
    let changed = run(&cases, ResearchBaseline::B1).unwrap();
    assert_ne!(statistics.tuning(), changed.tuning());
    assert_ne!(statistics.content_hash(), changed.content_hash());
    assert_eq!(solve(changed.training(), "0.1").unwrap(), before);
    assert_eq!(before.coefficients(), ["1.428571428571", "0", "0", "0"]);
    assert_eq!(before.intercept(), "2");
}
