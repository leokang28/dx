//! Prepared columns for bounded residual windows. Pairwise missingness stays pairwise.
use super::{
    error::{DomainError, Result},
    market_numeric as n,
};

pub struct CorrelationSeries {
    values: Vec<Option<f64>>,
    mask: u64,
    complete: Option<Complete>,
}
struct Complete {
    centered: Vec<f64>,
    norm: f64,
    constant: bool,
}
impl CorrelationSeries {
    pub fn new(values: Vec<Option<f64>>) -> Result<Self> {
        if values.len() > 60 || values.iter().flatten().any(|v| !v.is_finite()) {
            return Err(DomainError::invalid(
                "correlation_window",
                "at most 60 finite residual slots required",
            ));
        }
        let mask = values
            .iter()
            .enumerate()
            .fold(0, |mask, (i, v)| mask | (u64::from(v.is_some()) << i));
        let complete = if values.len() >= 3 && mask.count_ones() as usize == values.len() {
            let mean = n::sum(values.iter().map(|v| v.unwrap())) / values.len() as f64;
            let centered = values.iter().map(|v| v.unwrap() - mean).collect::<Vec<_>>();
            let variance = n::sum(centered.iter().map(|v| v.powi(2)));
            Some(Complete {
                centered,
                norm: variance.sqrt(),
                constant: variance <= 1e-24,
            })
        } else {
            None
        };
        Ok(Self {
            values,
            mask,
            complete,
        })
    }
    pub fn overlap(&self, other: &Self) -> usize {
        (self.mask & other.mask).count_ones() as usize
    }
    pub fn raw(&self, other: &Self) -> Result<Option<f64>> {
        if self.values.len() != other.values.len() {
            return Err(DomainError::invalid(
                "correlation_window",
                "aligned residual windows required",
            ));
        }
        if let (Some(a), Some(b)) = (&self.complete, &other.complete) {
            if a.constant || b.constant {
                return Ok(None);
            }
            let xy = n::sum(a.centered.iter().zip(&b.centered).map(|(x, y)| x * y));
            let r = xy / (a.norm * b.norm);
            if !r.is_finite() || r.abs() > 1. + 1e-10 {
                return Err(DomainError::new(
                    "nonfinite_analytic",
                    "correlation",
                    "invalid correlation",
                ));
            }
            return Ok(Some(r.clamp(-1., 1.)));
        }
        let mut pairs = [(0., 0.); 60];
        let mut count = 0;
        for (x, y) in self.values.iter().zip(&other.values) {
            if let (Some(x), Some(y)) = (x, y) {
                pairs[count] = (*x, *y);
                count += 1;
            }
        }
        n::correlation_raw(&pairs[..count])
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn prepared_columns_match_reference_for_missing_constant_and_near_degenerate_values() {
        let mut seed = 71u64;
        let mut next = || {
            seed = seed.wrapping_mul(6364136223846793005).wrapping_add(1);
            (seed >> 32) as f64 / u32::MAX as f64
        };
        for count in [0, 2, 3, 15, 20, 60] {
            for case in 0..160 {
                let a = (0..count)
                    .map(|i| {
                        if case % 4 == 0 && i % 7 == 0 {
                            None
                        } else {
                            Some(if case % 11 == 0 { 1. } else { next() / 100. })
                        }
                    })
                    .collect::<Vec<_>>();
                let b = (0..count)
                    .map(|i| {
                        if case % 5 == 0 && i % 3 == 0 {
                            None
                        } else {
                            Some(if case % 13 == 0 {
                                1. + next() * 1e-14
                            } else {
                                next() / 100.
                            })
                        }
                    })
                    .collect::<Vec<_>>();
                let pairs = a
                    .iter()
                    .zip(&b)
                    .filter_map(|(x, y)| Some(((*x)?, (*y)?)))
                    .collect::<Vec<_>>();
                let left = CorrelationSeries::new(a).unwrap();
                let right = CorrelationSeries::new(b).unwrap();
                assert_eq!(left.overlap(&right), pairs.len());
                assert_eq!(
                    left.raw(&right)
                        .unwrap()
                        .map(n::quantize)
                        .transpose()
                        .unwrap(),
                    n::correlation(&pairs).unwrap()
                );
            }
        }
        assert!(CorrelationSeries::new(vec![Some(f64::NAN)]).is_err());
        assert!(CorrelationSeries::new(vec![Some(1.); 61]).is_err());
    }
    #[test]
    fn maximum_can_be_quantized_after_comparison_without_changing_the_statistic() {
        for values in [
            vec![-1., -0.6, -0.00001],
            vec![0.6000000000004, 0.6000000000005, 0.6000000000006],
            vec![0.9999999999996, 1., 0.],
        ] {
            let before = values
                .iter()
                .map(|v| n::quantize(*v).unwrap())
                .fold(0., f64::max);
            let after = n::quantize(values.into_iter().fold(0., f64::max)).unwrap();
            assert_eq!(before, after);
        }
    }
}
