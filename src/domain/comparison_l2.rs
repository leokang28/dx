//! Deterministic numerical kernel for mean-square L2. Model eligibility is a separate gate.
use super::{
    comparison_features::feature_conflict,
    comparison_rules::ComparisonRules,
    comparison_statistics::ComparisonMoments,
    error::{DomainError, Result},
    policy::content_hash,
    state_inputs::bounded_encoding,
    state_numeric::{difference, divide, number, product, store, sum},
};
use rust_decimal::Decimal;
use serde::Serialize;

pub const COMPARISON_L2_VERSION: &str = "m4-baseline-l2-solver-v1";

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct ComparisonNormalEquation {
    pub matrix: Vec<Vec<String>>,
    pub right_hand_side: Vec<String>,
    pub content_hash: String,
}
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct ComparisonResidual {
    pub values: Vec<String>,
    pub infinity_norm: String,
    pub rhs_infinity_norm: String,
    pub limit: String,
}

/// Only the checked solver constructs this object. It is not a selected or validated model.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct ComparisonL2Solution {
    version: String,
    rules_hash: String,
    penalty: String,
    training_moments_hash: String,
    sample_count: usize,
    dimensions: usize,
    mean_x: Vec<String>,
    mean_y: String,
    equation: ComparisonNormalEquation,
    pivot_rows: Vec<usize>,
    coefficients: Vec<String>,
    intercept: String,
    residual: ComparisonResidual,
    parameter_hash: String,
    content_hash: String,
}
impl ComparisonL2Solution {
    pub fn penalty(&self) -> &str {
        &self.penalty
    }
    pub fn coefficients(&self) -> &[String] {
        &self.coefficients
    }
    pub fn intercept(&self) -> &str {
        &self.intercept
    }
    pub fn equation(&self) -> &ComparisonNormalEquation {
        &self.equation
    }
    pub fn residual(&self) -> &ComparisonResidual {
        &self.residual
    }
    pub fn pivot_rows(&self) -> &[usize] {
        &self.pivot_rows
    }
    pub fn parameter_hash(&self) -> &str {
        &self.parameter_hash
    }
    pub fn content_hash(&self) -> &str {
        &self.content_hash
    }
}

fn failure(field: &str, reason: &str) -> DomainError {
    DomainError::new("numerical_failure", field, reason)
}
fn numeric<T>(result: Result<T>) -> Result<T> {
    result.map_err(|e| failure("comparison_l2_arithmetic", &e.reason))
}
fn multiply(a: Decimal, b: Decimal) -> Result<Decimal> {
    numeric(number(&store(numeric(product(a, b))?)))
}
fn canonical(value: Decimal) -> String {
    value.normalize().to_string()
}
fn canonical_vector(values: &[Decimal]) -> Vec<String> {
    values.iter().copied().map(canonical).collect()
}

struct Equation {
    mean_x: Vec<Decimal>,
    mean_y: Decimal,
    matrix: Vec<Vec<Decimal>>,
    rhs: Vec<Decimal>,
}
fn equation(training: &ComparisonMoments, penalty: Decimal) -> Result<Equation> {
    let n = Decimal::from(training.sample_count);
    let mean_x = training
        .sum_x
        .iter()
        .map(|x| numeric(divide(number(x)?, n)))
        .collect::<Result<Vec<_>>>()?;
    let mean_y = numeric(divide(number(&training.sum_y)?, n))?;
    let p = mean_x.len();
    let mut matrix = vec![vec![Decimal::ZERO; p]; p];
    let mut rhs = vec![Decimal::ZERO; p];
    for i in 0..p {
        rhs[i] = numeric(difference(
            numeric(divide(number(&training.sum_xy[i])?, n))?,
            multiply(mean_x[i], mean_y)?,
        ))?;
        for j in i..p {
            let covariance = numeric(difference(
                numeric(divide(number(&training.sum_xx[i][j])?, n))?,
                multiply(mean_x[i], mean_x[j])?,
            ))?;
            let a = if i == j {
                numeric(sum([covariance, penalty]))?
            } else {
                covariance
            };
            matrix[i][j] = a;
            matrix[j][i] = a;
        }
    }
    Ok(Equation {
        mean_x,
        mean_y,
        matrix,
        rhs,
    })
}

/// Fixed columns, partial row pivoting; ties use the original equation row index.
fn eliminate(matrix: &[Vec<Decimal>], rhs: &[Decimal]) -> Result<(Vec<Decimal>, Vec<usize>)> {
    let p = rhs.len();
    let mut upper = matrix.to_vec();
    let mut right = rhs.to_vec();
    let mut order: Vec<_> = (0..p).collect();
    for k in 0..p {
        let mut chosen = k;
        for i in k + 1..p {
            let a = upper[i][k].abs();
            let b = upper[chosen][k].abs();
            if a > b || a == b && order[i] < order[chosen] {
                chosen = i;
            }
        }
        if upper[chosen][k].is_zero() {
            return Err(failure(
                "comparison_l2_singular",
                "zero pivot in the registered numerical system",
            ));
        }
        upper.swap(k, chosen);
        right.swap(k, chosen);
        order.swap(k, chosen);
        let pivot_rhs = right[k];
        let (head, remaining) = upper.split_at_mut(k + 1);
        let pivot = &head[k];
        for (offset, row) in remaining.iter_mut().enumerate() {
            let i = k + 1 + offset;
            let factor = numeric(divide(row[k], pivot[k]))?;
            for (value, &pivot_value) in row.iter_mut().zip(pivot).skip(k + 1) {
                *value = numeric(difference(*value, multiply(factor, pivot_value)?))?;
            }
            right[i] = numeric(difference(right[i], multiply(factor, pivot_rhs)?))?;
            row[k] = Decimal::ZERO;
        }
    }
    let mut beta = vec![Decimal::ZERO; p];
    for i in (0..p).rev() {
        let terms = (i + 1..p)
            .map(|j| multiply(upper[i][j], beta[j]))
            .collect::<Result<Vec<_>>>()?;
        beta[i] = numeric(divide(
            numeric(difference(right[i], numeric(sum(terms))?))?,
            upper[i][i],
        ))?;
    }
    Ok((beta, order))
}

fn residual(
    matrix: &[Vec<Decimal>],
    rhs: &[Decimal],
    beta: &[Decimal],
    rules: &ComparisonRules,
) -> Result<ComparisonResidual> {
    let mut values = Vec::with_capacity(rhs.len());
    for (row, &target) in matrix.iter().zip(rhs) {
        let products = row
            .iter()
            .zip(beta)
            .map(|(&a, &b)| multiply(a, b))
            .collect::<Result<Vec<_>>>()?;
        values.push(numeric(difference(numeric(sum(products))?, target))?);
    }
    let norm = values
        .iter()
        .map(|v| v.abs())
        .max()
        .unwrap_or(Decimal::ZERO);
    let rhs_norm = rhs.iter().map(|v| v.abs()).max().unwrap_or(Decimal::ZERO);
    let limit = numeric(sum([
        number(&rules.residual_absolute_tolerance)?,
        multiply(number(&rules.residual_relative_tolerance)?, rhs_norm)?,
    ]))?;
    if norm > limit {
        return Err(failure(
            "comparison_l2_residual",
            "original equation residual exceeds the registered infinity-norm bound",
        ));
    }
    Ok(ComparisonResidual {
        values: canonical_vector(&values),
        infinity_norm: canonical(norm),
        rhs_infinity_norm: canonical(rhs_norm),
        limit: canonical(limit),
    })
}

/// Consume only the verified Train moments. Minimum sample/group counts, class support,
/// capability and parameter selection are checked by the model pipeline, not inferred here.
pub fn solve_training_l2(
    training: &ComparisonMoments,
    penalty: &str,
    rules: &ComparisonRules,
) -> Result<ComparisonL2Solution> {
    rules.validate()?;
    if !rules.penalties.iter().any(|p| p == penalty) {
        return Err(feature_conflict("comparison_l2_penalty"));
    }
    let p = training.sum_x.len();
    if p > rules.maximum_features || training.sample_count > rules.maximum_samples {
        return Err(DomainError::new(
            "capacity_exceeded",
            "comparison_l2_dimensions",
            "registered learner dimension or training count exceeded",
        ));
    }
    bounded_encoding(training, rules.maximum_frozen_bytes)?;
    if training.sample_count == 0 {
        return Err(DomainError::new(
            "insufficient_data",
            "comparison_l2_training",
            "numerical solve requires nonempty used training moments",
        ));
    }
    if p == 0 || training.eligible_samples != training.sample_count {
        return Err(feature_conflict("comparison_l2_training"));
    }
    training.validate_dimensions(p, training.sample_count)?;
    let original = equation(training, number(penalty)?)?;
    let (beta, pivot_rows) = eliminate(&original.matrix, &original.rhs)?;
    let residual = residual(&original.matrix, &original.rhs, &beta, rules)?;
    let products = original
        .mean_x
        .iter()
        .zip(&beta)
        .map(|(&a, &b)| multiply(a, b))
        .collect::<Result<Vec<_>>>()?;
    let intercept = numeric(difference(original.mean_y, numeric(sum(products))?))?;
    let matrix: Vec<_> = original
        .matrix
        .iter()
        .map(|r| canonical_vector(r))
        .collect();
    let right_hand_side = canonical_vector(&original.rhs);
    let matrix_hash = content_hash(&(COMPARISON_L2_VERSION, &matrix, &right_hand_side))?;
    let mut result = ComparisonL2Solution {
        version: COMPARISON_L2_VERSION.into(),
        rules_hash: rules.content_hash()?,
        penalty: penalty.into(),
        training_moments_hash: content_hash(&(COMPARISON_L2_VERSION, training))?,
        sample_count: training.sample_count,
        dimensions: p,
        mean_x: canonical_vector(&original.mean_x),
        mean_y: canonical(original.mean_y),
        equation: ComparisonNormalEquation {
            matrix,
            right_hand_side,
            content_hash: matrix_hash,
        },
        pivot_rows,
        coefficients: canonical_vector(&beta),
        intercept: canonical(intercept),
        residual,
        parameter_hash: String::new(),
        content_hash: String::new(),
    };
    result.parameter_hash = content_hash(&(
        COMPARISON_L2_VERSION,
        &result.rules_hash,
        &result.penalty,
        &result.equation.content_hash,
        &result.coefficients,
        &result.intercept,
    ))?;
    result.content_hash = content_hash(&(COMPARISON_L2_VERSION, &result))?;
    bounded_encoding(&result, rules.maximum_sample_bytes)?;
    Ok(result)
}

#[cfg(test)]
#[path = "comparison_l2_tests.rs"]
mod tests;
