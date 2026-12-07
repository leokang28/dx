//! Approximate analytics are isolated from source prices and exact money.
use super::error::{DomainError, Result};
use rust_decimal::{Decimal, RoundingStrategy};
pub fn store(v: f64) -> Result<String> {
    if !v.is_finite() {
        return Err(DomainError::new(
            "nonfinite_analytic",
            "statistic",
            "finite analytic scalar required",
        ));
    }
    let d = Decimal::from_f64_retain(v).ok_or_else(|| {
        DomainError::new(
            "numeric_overflow",
            "statistic",
            "analytic scalar outside decimal storage",
        )
    })?;
    Ok(
        d.round_dp_with_strategy(12, RoundingStrategy::MidpointNearestEven)
            .normalize()
            .to_string(),
    )
}
pub fn number(s: &str) -> Result<f64> {
    let v = s
        .parse::<f64>()
        .map_err(|_| DomainError::invalid("statistic", "invalid analytic scalar"))?;
    if !v.is_finite() {
        return Err(DomainError::invalid("statistic", "nonfinite statistic"));
    }
    Ok(v)
}
pub fn quantize(v: f64) -> Result<f64> {
    number(&store(v)?)
}
pub fn sum(values: impl IntoIterator<Item = f64>) -> f64 {
    let mut total = 0.;
    let mut correction = 0.;
    for x in values {
        let y = x - correction;
        let t = total + y;
        correction = (t - total) - y;
        total = t;
    }
    total
}
pub fn median(values: &[f64]) -> Result<f64> {
    if values.is_empty() || values.iter().any(|v| !v.is_finite()) {
        return Err(DomainError::invalid(
            "median",
            "nonempty finite values required",
        ));
    }
    let mut v = values.to_vec();
    v.sort_by(f64::total_cmp);
    let n = v.len() / 2;
    Ok(if v.len().is_multiple_of(2) {
        v[n - 1] / 2. + v[n] / 2.
    } else {
        v[n]
    })
}
/// Modified Gram-Schmidt QR for the registered intercept + one market factor.
pub fn qr_market(rows: &[(f64, f64)]) -> Result<(f64, f64)> {
    if rows.len() < 3 || rows.iter().any(|(x, y)| !x.is_finite() || !y.is_finite()) {
        return Err(DomainError::invalid(
            "fit",
            "at least three finite observations required",
        ));
    }
    let root = (rows.len() as f64).sqrt();
    let r01 = sum(rows.iter().map(|r| r.0)) / root;
    let q1 = rows.iter().map(|r| r.0 - r01 / root).collect::<Vec<_>>();
    let norm = sum(q1.iter().map(|x| x * x)).sqrt();
    let xnorm = sum(rows.iter().map(|r| r.0 * r.0)).sqrt();
    if norm <= 1e-12 * xnorm.max(1.) {
        return Err(DomainError::new(
            "singular_design",
            "fit",
            "market column is rank deficient",
        ));
    }
    let y0 = sum(rows.iter().map(|r| r.1)) / root;
    let y1 = sum(rows.iter().zip(&q1).map(|(r, q)| r.1 * q / norm));
    let slope = y1 / norm;
    let intercept = (y0 - r01 * slope) / root;
    if !slope.is_finite() || !intercept.is_finite() {
        return Err(DomainError::new(
            "nonfinite_analytic",
            "fit",
            "QR result is not finite",
        ));
    }
    Ok((intercept, slope))
}
pub fn classification(value: f64, threshold: f64, epsilon: f64) -> Result<&'static str> {
    let value = quantize(value)?;
    if (value - threshold).abs() <= epsilon {
        Ok("boundary_ambiguous")
    } else if value > threshold {
        Ok("anomaly")
    } else {
        Ok("normal")
    }
}
pub fn correlation(values: &[(f64, f64)]) -> Result<Option<f64>> {
    correlation_raw(values)?.map(quantize).transpose()
}
/// Same ordered reference calculation, before monotone storage rounding.
pub fn correlation_raw(values: &[(f64, f64)]) -> Result<Option<f64>> {
    if values.len() < 3 {
        return Ok(None);
    }
    let n = values.len() as f64;
    let x = sum(values.iter().map(|p| p.0)) / n;
    let y = sum(values.iter().map(|p| p.1)) / n;
    let xx = sum(values.iter().map(|p| (p.0 - x).powi(2)));
    let yy = sum(values.iter().map(|p| (p.1 - y).powi(2)));
    if xx <= 1e-24 || yy <= 1e-24 {
        return Ok(None);
    }
    let xy = sum(values.iter().map(|p| (p.0 - x) * (p.1 - y)));
    let r = xy / (xx.sqrt() * yy.sqrt());
    if !r.is_finite() || r.abs() > 1. + 1e-10 {
        return Err(DomainError::new(
            "nonfinite_analytic",
            "correlation",
            "invalid correlation",
        ));
    }
    Ok(Some(r.clamp(-1., 1.)))
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn qr_recovers_coefficients_and_refuses_singular_factor() {
        let rows = (-30..30)
            .map(|i| {
                let x = i as f64 / 1000.;
                (x, 0.002 + 1.7 * x)
            })
            .collect::<Vec<_>>();
        let (a, b) = qr_market(&rows).unwrap();
        assert!((a - 0.002).abs() < 1e-12);
        assert!((b - 1.7).abs() < 1e-12);
        assert_eq!(
            qr_market(&[(1., 2.); 60]).unwrap_err().code,
            "singular_design"
        );
    }
    #[test]
    fn boundary_and_constant_series_do_not_create_infinite_evidence() {
        assert_eq!(
            classification(3. + 1e-12, 3., 1e-10).unwrap(),
            "boundary_ambiguous"
        );
        assert_eq!(correlation(&[(1., 2.); 20]).unwrap(), None);
        assert!(store(f64::INFINITY).is_err());
        assert_eq!(store(0.125).unwrap(), "0.125");
    }
}
