use super::error::{DomainError, Result};
use rust_decimal::Decimal;
use serde::{Deserialize, Serialize};

/// Exact, string-only boundary. Scale is preserved; never parse through f64.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(try_from = "String", into = "String")]
pub struct Exact(Decimal);

impl Exact {
    pub fn parse(input: &str) -> Result<Self> {
        let fail = || {
            DomainError::new(
                "invalid_decimal",
                "value",
                "expected plain decimal, <=28 significant digits and <=10 fractional digits",
            )
        };
        let unsigned = input.strip_prefix('-').unwrap_or(input);
        let (integer, fraction) = unsigned.split_once('.').unwrap_or((unsigned, ""));
        if integer.is_empty()
            || (integer.len() > 1 && integer.starts_with('0'))
            || !integer.bytes().all(|b| b.is_ascii_digit())
            || !fraction.bytes().all(|b| b.is_ascii_digit())
            || (unsigned.contains('.') && fraction.is_empty())
            || fraction.len() > 10
        {
            return Err(fail());
        }
        let digits = format!("{integer}{fraction}");
        if digits.trim_start_matches('0').len().max(1) > 28 {
            return Err(fail());
        }
        let mut value = Decimal::from_str_exact(input).map_err(|_| fail())?;
        if value.is_zero() && value.is_sign_negative() {
            value.set_sign_positive(true);
        }
        Ok(Self(value))
    }

    pub fn nonnegative(&self, field: &str) -> Result<()> {
        if self.0 < Decimal::ZERO {
            return Err(DomainError::new(
                "invalid_decimal",
                field,
                "must be nonnegative",
            ));
        }
        Ok(())
    }
}

impl TryFrom<String> for Exact {
    type Error = DomainError;
    fn try_from(value: String) -> Result<Self> {
        Self::parse(&value)
    }
}
impl From<Exact> for String {
    fn from(value: Exact) -> Self {
        value.0.to_string()
    }
}
impl std::fmt::Display for Exact {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        self.0.fmt(f)
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum VolumeUnit {
    Share,
    Lot,
    Contract,
    IndexUnit,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct MoneyUnit {
    pub currency: String,
    /// Number of currency units per amount unit, e.g. 1 or 10000; explicit and exact.
    pub multiplier: Exact,
}

impl MoneyUnit {
    pub fn validate(&self) -> Result<()> {
        if self.currency.len() != 3 || !self.currency.bytes().all(|b| b.is_ascii_uppercase()) {
            return Err(DomainError::invalid(
                "currency",
                "expected explicit three-letter currency",
            ));
        }
        if self.multiplier.0 <= Decimal::ZERO {
            return Err(DomainError::invalid(
                "amount_unit",
                "multiplier must be positive",
            ));
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn exact_boundaries_and_scale_round_trip() {
        for value in [
            "0",
            "0.1",
            "1.2300",
            "0.0000000001",
            "999999999999999999.1234567890",
            "9999999999999999999999999999",
            "-123.45",
        ] {
            let parsed = Exact::parse(value).unwrap();
            assert_eq!(parsed.to_string(), value);
            assert_eq!(
                serde_json::from_str::<Exact>(&serde_json::to_string(&parsed).unwrap()).unwrap(),
                parsed
            );
        }
        for bad in [
            "",
            "NaN",
            "Infinity",
            "1e2",
            "01",
            ".1",
            "1.",
            "+1",
            " 1",
            "1.00000000001",
            "10000000000000000000000000000",
        ] {
            assert!(Exact::parse(bad).is_err(), "{bad}");
        }
        assert!(serde_json::from_str::<Exact>("0.1").is_err());
        assert!(Exact::parse("-0.1").unwrap().nonnegative("volume").is_err());
        assert!(Exact::parse("0").unwrap().nonnegative("volume").is_ok());
        assert_eq!(Exact::parse("-0").unwrap().to_string(), "0");
        assert_eq!(Exact::parse("-0.00").unwrap().to_string(), "0.00");
        assert_eq!(Exact::parse("-0").unwrap(), Exact::parse("0").unwrap());
    }
    #[test]
    fn units_are_explicit_and_positive() {
        assert!(serde_json::from_str::<MoneyUnit>(r#"{"currency":"CNY"}"#).is_err());
        for (currency, multiplier) in [("", "1"), ("cny", "1"), ("CNY", "0"), ("CNY", "-1")] {
            assert!(
                MoneyUnit {
                    currency: currency.into(),
                    multiplier: Exact::parse(multiplier).unwrap()
                }
                .validate()
                .is_err()
            );
        }
    }
}
