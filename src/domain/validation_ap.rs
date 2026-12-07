//! Bounded certification of the complete AP sum; display rates never enter this calculation.
use crate::domain::{
    error::{DomainError, Result},
    state_numeric::store,
};
use rust_decimal::Decimal;
use serde::Serialize;

const SCALE: u128 = 10u128.pow(24);
const OUTPUT: u128 = 10u128.pow(12);

#[derive(Debug, PartialEq, Eq, Serialize)]
pub struct ValidationAveragePrecision {
    pub value: Option<String>,
    pub error: Option<DomainError>,
    pub interval_scale: u32,
    pub lower_coefficient: String,
    pub upper_coefficient: String,
    pub exact_numerator: Option<String>,
    pub exact_denominator: Option<String>,
}

fn arithmetic() -> DomainError {
    DomainError::new(
        "numerical_failure",
        "validation_ap",
        "AP arithmetic or final rounding cannot be certified",
    )
}
fn gcd(mut a: u128, mut b: u128) -> u128 {
    while b != 0 {
        (a, b) = (b, a % b);
    }
    a
}
fn rounded(n: u128, d: u128) -> u128 {
    let (q, r) = (n / d, n % d);
    q + u128::from(r * 2 > d || r * 2 == d && q % 2 == 1)
}

pub(in crate::domain) struct ApSum {
    lower: u128,
    upper: u128,
    exact: Option<(u128, u128)>,
}
impl ApSum {
    pub(in crate::domain) fn new() -> Self {
        Self {
            lower: 0,
            upper: 0,
            exact: Some((0, 1)),
        }
    }
    pub(in crate::domain) fn add(&mut self, numerator: u128, denominator: u128) -> Result<()> {
        if denominator == 0 || numerator > denominator || denominator > (262_144u128).pow(2) {
            return Err(arithmetic());
        }
        let scaled = numerator.checked_mul(SCALE).ok_or_else(arithmetic)?;
        let floor = scaled / denominator;
        self.lower = self.lower.checked_add(floor).ok_or_else(arithmetic)?;
        self.upper = self
            .upper
            .checked_add(floor + u128::from(scaled % denominator != 0))
            .ok_or_else(arithmetic)?;
        if let Some((n, d)) = self.exact {
            let common = gcd(d, denominator);
            let left = denominator / common;
            let right = d / common;
            let numerator = n
                .checked_mul(left)
                .and_then(|a| numerator.checked_mul(right).and_then(|b| a.checked_add(b)))
                .ok_or_else(arithmetic)?;
            let denominator = d.checked_mul(left).ok_or_else(arithmetic)?;
            let reduction = gcd(numerator, denominator);
            self.exact = (denominator / reduction <= u128::from(u64::MAX))
                .then_some((numerator / reduction, denominator / reduction));
        }
        Ok(())
    }
    /// Weighted row counts are at most N*G, N,G<=262144. Keep the original branch unchanged.
    pub(in crate::domain) fn add_weighted(
        &mut self,
        numerator: u128,
        denominator: u128,
    ) -> Result<()> {
        if denominator <= (262_144u128).pow(2) {
            return self.add(numerator, denominator);
        }
        if numerator > denominator || denominator > (262_144u128).pow(4) {
            return Err(arithmetic());
        }
        // Multiplying a 72-bit numerator by10^24 need not fit u128. Long division does:
        // remainder<2^72, each remainder*10<2^76, and the final coefficient<=10^24.
        let (mut floor, mut remainder) = (numerator / denominator, numerator % denominator);
        for _ in 0..24 {
            remainder = remainder.checked_mul(10).ok_or_else(arithmetic)?;
            floor = floor
                .checked_mul(10)
                .and_then(|n| n.checked_add(remainder / denominator))
                .ok_or_else(arithmetic)?;
            remainder %= denominator;
        }
        let lower = self.lower.checked_add(floor).ok_or_else(arithmetic)?;
        let upper = self
            .upper
            .checked_add(floor + u128::from(remainder != 0))
            .ok_or_else(arithmetic)?;
        let exact = self.exact.and_then(|(n, d)| {
            let reduction = gcd(numerator, denominator);
            let (numerator, denominator) = (numerator / reduction, denominator / reduction);
            let common = gcd(d, denominator);
            let (left, right) = (denominator / common, d / common);
            let n = n
                .checked_mul(left)?
                .checked_add(numerator.checked_mul(right)?)?;
            let d = d.checked_mul(left)?;
            let reduction = gcd(n, d);
            (d / reduction <= u128::from(u64::MAX)).then_some((n / reduction, d / reduction))
        });
        // Losing the optional bounded exact fraction does not discard the certified interval.
        self.lower = lower;
        self.upper = upper;
        self.exact = exact;
        Ok(())
    }

    pub(in crate::domain) fn finish(self) -> Result<ValidationAveragePrecision> {
        if self.lower > SCALE {
            return Err(arithmetic());
        }
        let upper = self.upper.min(SCALE); // AP is a positive recall-weighted mean in[0,1].
        let lower_rounded = rounded(self.lower, OUTPUT);
        let upper_rounded = rounded(upper, OUTPUT);
        let value = match self.exact {
            Some((n, d)) => {
                if n > d {
                    return Err(arithmetic());
                }
                Some(rounded(n.checked_mul(OUTPUT).ok_or_else(arithmetic)?, d))
            }
            None if lower_rounded == upper_rounded => Some(lower_rounded),
            None => None,
        };
        Ok(ValidationAveragePrecision {
            value: value.map(|v| store(Decimal::from_i128_with_scale(v as i128, 12))),
            error: value.is_none().then(arithmetic),
            interval_scale: 24,
            lower_coefficient: self.lower.to_string(),
            upper_coefficient: upper.to_string(),
            exact_numerator: self.exact.map(|(n, _)| n.to_string()),
            exact_denominator: self.exact.map(|(_, d)| d.to_string()),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn interval_crossing_never_guesses_and_exact_half_uses_even_rounding() {
        let half = 12_687_241_380u128 * OUTPUT + OUTPUT / 2;
        let missing = ApSum {
            lower: half - 1,
            upper: half + 1,
            exact: None,
        }
        .finish()
        .unwrap();
        assert!(missing.value.is_none());
        assert_eq!(missing.error.unwrap().code, "numerical_failure");
        let exact = ApSum {
            lower: half - 1,
            upper: half + 1,
            exact: Some((25_374_482_761, 2_000_000_000_000)),
        }
        .finish()
        .unwrap();
        assert_eq!(exact.value.as_deref(), Some("0.01268724138"));
        let odd_half = ApSum {
            lower: half + OUTPUT - 1,
            upper: half + OUTPUT + 1,
            exact: Some((25_374_482_763, 2_000_000_000_000)),
        }
        .finish()
        .unwrap();
        assert_eq!(odd_half.value.as_deref(), Some("0.012687241382"));
    }
    #[test]
    fn bounded_exact_branch_reduces_first_then_falls_back_without_changing_the_interval() {
        let mut sum = ApSum::new();
        for d in [65_521, 65_519, 65_513, 65_507, 65_503] {
            sum.add(1, d).unwrap();
        }
        assert!(sum.exact.is_none());
        let value = sum.finish().unwrap();
        assert!(value.value.is_some() && value.error.is_none());
        let mut exact = ApSum::new();
        exact.add(1, 3).unwrap();
        exact.add(1, 6).unwrap();
        assert_eq!(exact.exact, Some((1, 2)));
        assert_eq!(exact.finish().unwrap().value.as_deref(), Some("0.5"));
        assert!(ApSum::new().add(1, 0).is_err());
        assert!(ApSum::new().add(2, 1).is_err());
        assert!(ApSum::new().add(1, u128::MAX).is_err());
    }

    #[test]
    fn weighted_wide_fraction_reference_and_uncertifiable_half_keep_exact_bounds() {
        let fixture: serde_json::Value = serde_json::from_str(include_str!(
            "../../tests/fixtures/validation_weighted_ap_reference.json"
        ))
        .unwrap();
        assert_eq!(fixture["synthetic"], true);
        for case in fixture["cases"].as_array().unwrap() {
            let mut sum = ApSum::new();
            for term in case["terms"].as_array().unwrap() {
                let n = term[0].as_str().unwrap().parse().unwrap();
                let d = term[1].as_str().unwrap().parse().unwrap();
                sum.add_weighted(n, d).unwrap();
            }
            let actual = sum.finish().unwrap();
            assert_eq!(actual.lower_coefficient, case["lower"].as_str().unwrap());
            assert_eq!(actual.upper_coefficient, case["upper"].as_str().unwrap());
            if case["certifiable"] == true {
                assert_eq!(actual.value.as_deref(), case["q12"].as_str(), "{case}");
                assert!(actual.error.is_none());
            } else {
                assert!(actual.value.is_none());
                assert_eq!(actual.error.unwrap().code, "numerical_failure");
            }
            if let Some(n) = actual.exact_numerator {
                assert_eq!(n, case["numerator"].as_str().unwrap());
                assert_eq!(
                    actual.exact_denominator.as_deref(),
                    case["denominator"].as_str()
                );
            }
        }
    }

    #[test]
    fn weighted_extension_keeps_original_bound_and_original_certificates_unchanged() {
        for terms in [
            vec![(1, 3), (2, 9), (1, 4)],
            vec![(1, 3), (1, 6)],
            vec![(1, 65521), (1, 65519), (1, 65513), (1, 65507), (1, 65503)],
            vec![(49, 3125 * 234375), (3118, 245760)],
        ] {
            let (mut original, mut weighted) = (ApSum::new(), ApSum::new());
            for (n, d) in terms {
                original.add(n, d).unwrap();
                weighted.add_weighted(n, d).unwrap();
            }
            assert_eq!(original.finish().unwrap(), weighted.finish().unwrap());
        }
        assert!(ApSum::new().add(1, (262144u128).pow(2) + 1).is_err());
        let mut sum = ApSum::new();
        sum.add_weighted(1, 3).unwrap();
        let before = (sum.lower, sum.upper, sum.exact);
        for (n, d) in [(1, 0), (2, 1), (1, (262144u128).pow(4) + 1), (u128::MAX, 1)] {
            assert!(sum.add_weighted(n, d).is_err());
            assert_eq!((sum.lower, sum.upper, sum.exact), before);
        }
    }
}
