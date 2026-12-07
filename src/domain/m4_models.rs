//! Lightweight M4 Deterministic Finite `f64` Models (B0..B6):
//! Train-only Median/MAD + Winsorized scaling with explicit missingness indicators,
//! L2 Logistic Regression (damped Newton/IRLS + Cholesky), L2 Ridge Regression (Cholesky),
//! and Tune-only regularization selection. Strictly forbids NaN/Inf.
use super::{
    error::{DomainError, Result},
    m4_splits::AssignedSample,
};
use serde::{Deserialize, Serialize};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ModelKind {
    Constant,
    L2Logistic,
    L2Ridge,
}

impl ModelKind {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Constant => "constant",
            Self::L2Logistic => "l2_logistic",
            Self::L2Ridge => "l2_ridge",
        }
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct FeatureScale {
    pub name: String,
    pub median: f64,
    pub scale: f64,
    pub winsor_clip: f64,
    pub observed_train_count: usize,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct RobustScaler {
    pub features: Vec<FeatureScale>,
}

fn median_sorted(sorted: &[f64]) -> f64 {
    let n = sorted.len();
    if n == 0 {
        return 0.0;
    }
    if n % 2 == 1 {
        sorted[n / 2]
    } else {
        0.5 * (sorted[n / 2 - 1] + sorted[n / 2])
    }
}

impl RobustScaler {
    /// Fit robust Median/MAD scaler strictly on Train rows.
    /// Each raw feature produces TWO model columns:
    ///   1. winsorized z-score `(x - median) / scale` (0.0 when missing),
    ///   2. explicit binary missingness indicator (`1.0` when missing, `0.0` when observed).
    pub fn fit(train: &[&AssignedSample], feature_names: &[String]) -> Result<Self> {
        let mut features = Vec::with_capacity(feature_names.len());
        for name in feature_names {
            let mut vals: Vec<f64> = train
                .iter()
                .filter_map(|s| s.features.get(name).copied().flatten())
                .filter(|v| v.is_finite())
                .collect();
            vals.sort_by(f64::total_cmp);
            let observed = vals.len();
            let med = median_sorted(&vals);
            let mut abs_dev: Vec<f64> = vals.iter().map(|v| (v - med).abs()).collect();
            abs_dev.sort_by(f64::total_cmp);
            let mad = 1.4826 * median_sorted(&abs_dev);
            let scale = if mad > 1e-6 {
                mad
            } else if observed >= 2 {
                let mean = vals.iter().sum::<f64>() / observed as f64;
                let var = vals.iter().map(|v| (v - mean).powi(2)).sum::<f64>() / observed as f64;
                var.sqrt().max(1e-6)
            } else {
                1.0
            };
            if !med.is_finite() || !scale.is_finite() {
                return Err(DomainError::new(
                    "invariant_violation",
                    "scaler",
                    "non-finite scaler parameter",
                ));
            }
            features.push(FeatureScale {
                name: name.clone(),
                median: med,
                scale,
                winsor_clip: 5.0,
                observed_train_count: observed,
            });
        }
        Ok(Self { features })
    }

    pub fn design_dim(&self) -> usize {
        // intercept + 2 columns per feature (standardized value + missingness indicator)
        1 + 2 * self.features.len()
    }

    pub fn transform_row(&self, sample: &AssignedSample) -> Vec<f64> {
        let mut x = Vec::with_capacity(self.design_dim());
        x.push(1.0);
        for f in &self.features {
            match sample.features.get(&f.name).copied().flatten() {
                Some(v) if v.is_finite() => {
                    let z = ((v - f.median) / f.scale).clamp(-f.winsor_clip, f.winsor_clip);
                    x.push(z);
                    x.push(0.0);
                }
                _ => {
                    x.push(0.0);
                    x.push(1.0);
                }
            }
        }
        x
    }

    pub fn column_names(&self) -> Vec<String> {
        let mut names = Vec::with_capacity(self.design_dim());
        names.push("intercept".into());
        for f in &self.features {
            names.push(f.name.clone());
            names.push(format!("missing::{}", f.name));
        }
        names
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct FittedLinearModel {
    pub kind: ModelKind,
    pub lambda: Option<f64>,
    pub column_names: Vec<String>,
    pub weights: Vec<f64>,
}

fn sigmoid(z: f64) -> f64 {
    let zc = z.clamp(-30.0, 30.0);
    1.0 / (1.0 + (-zc).exp())
}

/// Solve symmetric positive-definite system `A * x = b` via Cholesky `L L^T = A`.
fn solve_spd_cholesky(a: &[Vec<f64>], b: &[f64]) -> Result<Vec<f64>> {
    let p = b.len();
    let mut l = vec![vec![0.0f64; p]; p];
    for i in 0..p {
        for j in 0..=i {
            let dot: f64 = l[i][..j].iter().zip(&l[j][..j]).map(|(a, b)| a * b).sum();
            let sum = a[i][j] - dot;
            if i == j {
                if !sum.is_finite() || sum <= 1e-12 {
                    return Err(DomainError::new(
                        "invariant_violation",
                        "cholesky",
                        "matrix not positive definite",
                    ));
                }
                l[i][j] = sum.sqrt();
            } else {
                l[i][j] = sum / l[j][j];
            }
        }
    }
    // Forward substitution: L y = b
    let mut y = vec![0.0f64; p];
    for i in 0..p {
        let mut sum = b[i];
        for k in 0..i {
            sum -= l[i][k] * y[k];
        }
        y[i] = sum / l[i][i];
    }
    // Backward substitution: L^T x = y
    let mut x = vec![0.0f64; p];
    for i in (0..p).rev() {
        let mut sum = y[i];
        for k in (i + 1)..p {
            sum -= l[k][i] * x[k];
        }
        x[i] = sum / l[i][i];
        if !x[i].is_finite() {
            return Err(DomainError::new(
                "invariant_violation",
                "cholesky",
                "non-finite linear solve output",
            ));
        }
    }
    Ok(x)
}

pub fn fit_constant(y: &[f64]) -> Result<FittedLinearModel> {
    if y.is_empty() {
        return Err(DomainError::invalid("train", "empty target slice"));
    }
    let mean = y.iter().sum::<f64>() / y.len() as f64;
    if !mean.is_finite() {
        return Err(DomainError::new(
            "invariant_violation",
            "constant_model",
            "non-finite mean",
        ));
    }
    Ok(FittedLinearModel {
        kind: ModelKind::Constant,
        lambda: None,
        column_names: vec!["intercept".into()],
        weights: vec![mean],
    })
}

pub fn fit_l2_ridge(
    x: &[Vec<f64>],
    y: &[f64],
    lambda: f64,
    column_names: Vec<String>,
) -> Result<FittedLinearModel> {
    if x.is_empty() || x.len() != y.len() || !lambda.is_finite() || lambda <= 0.0 {
        return Err(DomainError::invalid("ridge", "invalid training inputs"));
    }
    let p = x[0].len();
    let n = x.len() as f64;
    let mut xtx = vec![vec![0.0f64; p]; p];
    let mut xty = vec![0.0f64; p];
    for (row, &yi) in x.iter().zip(y) {
        for j in 0..p {
            let rj = row[j];
            xty[j] += rj * yi;
            for k in j..p {
                xtx[j][k] += rj * row[k];
            }
        }
    }
    for (j, row_j) in xtx.iter_mut().enumerate() {
        row_j[j] += if j == 0 { 1e-8 } else { lambda + 1e-8 };
    }
    for j in 0..p {
        let (upper, lower) = xtx.split_at_mut(j);
        for (k, row_k) in upper.iter().enumerate() {
            lower[0][k] = row_k[j];
        }
    }
    let _ = n;
    let weights = solve_spd_cholesky(&xtx, &xty)?;
    Ok(FittedLinearModel {
        kind: ModelKind::L2Ridge,
        lambda: Some(lambda),
        column_names,
        weights,
    })
}

pub fn fit_l2_logistic(
    x: &[Vec<f64>],
    y: &[f64],
    lambda: f64,
    column_names: Vec<String>,
) -> Result<FittedLinearModel> {
    if x.is_empty() || x.len() != y.len() || !lambda.is_finite() || lambda <= 0.0 {
        return Err(DomainError::invalid("logistic", "invalid training inputs"));
    }
    let p = x[0].len();
    let mean_y = (y.iter().sum::<f64>() / y.len() as f64).clamp(1e-4, 1.0 - 1e-4);
    let mut w = vec![0.0f64; p];
    w[0] = (mean_y / (1.0 - mean_y)).ln();

    let obj = |weights: &[f64]| -> f64 {
        let mut loss = 0.0;
        for (row, &yi) in x.iter().zip(y) {
            let z: f64 = row.iter().zip(weights).map(|(a, b)| a * b).sum();
            let pr = sigmoid(z).clamp(1e-12, 1.0 - 1e-12);
            loss -= yi * pr.ln() + (1.0 - yi) * (1.0 - pr).ln();
        }
        let reg: f64 = weights.iter().skip(1).map(|wi| wi * wi).sum();
        loss + 0.5 * lambda * reg
    };

    for _iter in 0..50 {
        let mut grad = vec![0.0f64; p];
        let mut hess = vec![vec![0.0f64; p]; p];
        for (row, &yi) in x.iter().zip(y) {
            let z: f64 = row.iter().zip(&w).map(|(a, b)| a * b).sum();
            let pr = sigmoid(z);
            let diff = pr - yi;
            let wt = (pr * (1.0 - pr)).max(1e-6);
            for j in 0..p {
                let rj = row[j];
                grad[j] += rj * diff;
                let wj = wt * rj;
                for k in j..p {
                    hess[j][k] += wj * row[k];
                }
            }
        }
        for j in 0..p {
            if j > 0 {
                grad[j] += lambda * w[j];
                hess[j][j] += lambda;
            }
            hess[j][j] += 1e-6;
            let (upper, lower) = hess.split_at_mut(j);
            for (k, row_k) in upper.iter().enumerate() {
                lower[0][k] = row_k[j];
            }
        }
        let step = solve_spd_cholesky(&hess, &grad)?;
        let cur_obj = obj(&w);
        let mut alpha = 1.0;
        let mut accepted = false;
        for _ in 0..12 {
            let cand: Vec<f64> = w
                .iter()
                .zip(&step)
                .map(|(wi, si)| wi - alpha * si)
                .collect();
            let cand_obj = obj(&cand);
            if cand_obj.is_finite() && cand_obj <= cur_obj + 1e-10 {
                let max_delta = w
                    .iter()
                    .zip(&cand)
                    .map(|(a, b)| (a - b).abs())
                    .fold(0.0f64, f64::max);
                w = cand;
                accepted = true;
                if max_delta < 1e-7 {
                    return Ok(FittedLinearModel {
                        kind: ModelKind::L2Logistic,
                        lambda: Some(lambda),
                        column_names,
                        weights: w,
                    });
                }
                break;
            }
            alpha *= 0.5;
        }
        if !accepted {
            break;
        }
    }
    if w.iter().any(|v| !v.is_finite()) {
        return Err(DomainError::new(
            "invariant_violation",
            "logistic",
            "non-finite logistic weights",
        ));
    }
    Ok(FittedLinearModel {
        kind: ModelKind::L2Logistic,
        lambda: Some(lambda),
        column_names,
        weights: w,
    })
}

impl FittedLinearModel {
    pub fn predict_one(&self, x: &[f64]) -> Result<f64> {
        let out = match self.kind {
            ModelKind::Constant => self.weights[0],
            ModelKind::L2Ridge => x.iter().zip(&self.weights).map(|(a, b)| a * b).sum(),
            ModelKind::L2Logistic => {
                let z: f64 = x.iter().zip(&self.weights).map(|(a, b)| a * b).sum();
                sigmoid(z)
            }
        };
        if !out.is_finite() {
            return Err(DomainError::new(
                "invariant_violation",
                "predict",
                "non-finite model prediction",
            ));
        }
        Ok(out)
    }

    pub fn predict_all(&self, xs: &[Vec<f64>]) -> Result<Vec<f64>> {
        xs.iter().map(|r| self.predict_one(r)).collect()
    }
}

pub fn binary_log_loss(y: &[f64], p: &[f64]) -> f64 {
    if y.is_empty() {
        return f64::INFINITY;
    }
    let sum: f64 = y
        .iter()
        .zip(p)
        .map(|(&yi, &pi)| {
            let pc = pi.clamp(1e-12, 1.0 - 1e-12);
            -(yi * pc.ln() + (1.0 - yi) * (1.0 - pc).ln())
        })
        .sum();
    sum / y.len() as f64
}

pub fn regression_mse(y: &[f64], pred: &[f64]) -> f64 {
    if y.is_empty() {
        return f64::INFINITY;
    }
    let sum: f64 = y.iter().zip(pred).map(|(&yi, &pi)| (yi - pi).powi(2)).sum();
    sum / y.len() as f64
}

/// Select `λ` strictly on Tune split (deterministic tie-break prefers larger `λ`).
pub fn tune_l2_logistic(
    x_train: &[Vec<f64>],
    y_train: &[f64],
    x_tune: &[Vec<f64>],
    y_tune: &[f64],
    lambdas: &[f64],
    column_names: &[String],
) -> Result<FittedLinearModel> {
    let mut best: Option<(f64, f64, FittedLinearModel)> = None;
    for &lam in lambdas {
        let model = fit_l2_logistic(x_train, y_train, lam, column_names.to_vec())?;
        let preds = model.predict_all(x_tune)?;
        let loss = binary_log_loss(y_tune, &preds);
        let better = match &best {
            None => true,
            Some((best_loss, best_lam, _)) => {
                loss < *best_loss - 1e-12 || ((loss - *best_loss).abs() <= 1e-12 && lam > *best_lam)
            }
        };
        if better {
            best = Some((loss, lam, model));
        }
    }
    best.map(|(_, _, m)| m)
        .ok_or_else(|| DomainError::invalid("lambda_grid", "empty lambda grid"))
}

pub fn tune_l2_ridge(
    x_train: &[Vec<f64>],
    y_train: &[f64],
    x_tune: &[Vec<f64>],
    y_tune: &[f64],
    lambdas: &[f64],
    column_names: &[String],
) -> Result<FittedLinearModel> {
    let mut best: Option<(f64, f64, FittedLinearModel)> = None;
    for &lam in lambdas {
        let model = fit_l2_ridge(x_train, y_train, lam, column_names.to_vec())?;
        let preds = model.predict_all(x_tune)?;
        let loss = regression_mse(y_tune, &preds);
        let better = match &best {
            None => true,
            Some((best_loss, best_lam, _)) => {
                loss < *best_loss - 1e-12 || ((loss - *best_loss).abs() <= 1e-12 && lam > *best_lam)
            }
        };
        if better {
            best = Some((loss, lam, model));
        }
    }
    best.map(|(_, _, m)| m)
        .ok_or_else(|| DomainError::invalid("lambda_grid", "empty lambda grid"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn l2_logistic_and_ridge_recover_planted_signal_with_finite_weights() {
        let x: Vec<Vec<f64>> = (0..100)
            .map(|i| {
                let v = (i as f64 - 50.0) / 15.0;
                vec![1.0, v, 0.0]
            })
            .collect();
        let y_bin: Vec<f64> = x
            .iter()
            .map(|r| if r[1] > 0.0 { 1.0 } else { 0.0 })
            .collect();
        let m_log =
            fit_l2_logistic(&x, &y_bin, 0.1, vec!["i".into(), "x".into(), "m".into()]).unwrap();
        assert!(m_log.weights[1] > 1.0);
        assert!(m_log.predict_one(&[1.0, 2.0, 0.0]).unwrap() > 0.85);
        assert!(m_log.predict_one(&[1.0, -2.0, 0.0]).unwrap() < 0.15);

        let y_reg: Vec<f64> = x.iter().map(|r| 2.0 + 3.0 * r[1]).collect();
        let m_ridge =
            fit_l2_ridge(&x, &y_reg, 0.01, vec!["i".into(), "x".into(), "m".into()]).unwrap();
        assert!((m_ridge.weights[0] - 2.0).abs() < 0.05);
        assert!((m_ridge.weights[1] - 3.0).abs() < 0.05);
    }
}
