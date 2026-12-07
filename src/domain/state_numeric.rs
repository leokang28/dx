//! State ratios round at division to 12 decimal places, ties to even. Prices/products/sums stay exact.
use super::{
    error::{DomainError, Result},
    role_evidence,
};
use rust_decimal::{Decimal, RoundingStrategy};
pub(super) fn number(s: &str) -> Result<Decimal> {
    let unsigned = s.strip_prefix('-').unwrap_or(s);
    let (whole, fraction) = unsigned.split_once('.').unwrap_or((unsigned, ""));
    if whole.is_empty()
        || (whole.len() > 1 && whole.starts_with('0'))
        || !whole.bytes().all(|c| c.is_ascii_digit())
        || !fraction.bytes().all(|c| c.is_ascii_digit())
        || (unsigned.contains('.') && fraction.is_empty())
        || fraction.len() > 28
        || format!("{whole}{fraction}").trim_start_matches('0').len() > 29
    {
        return Err(DomainError::invalid(
            "state_decimal",
            "plain decimal within 96-bit coefficient and 28 fractional places required",
        ));
    }
    Decimal::from_str_exact(s).map_err(|_| arithmetic())
}
pub(super) fn arithmetic() -> DomainError {
    DomainError::new(
        "numeric_overflow",
        "state_decimal",
        "state arithmetic exceeds registered precision",
    )
}
pub(super) fn sum(values: impl IntoIterator<Item = Decimal>) -> Result<Decimal> {
    role_evidence::sum(values)
}
pub(super) fn difference(a: Decimal, b: Decimal) -> Result<Decimal> {
    sum([a, -b])
}

fn digits(n: u128) -> Vec<u8> {
    n.to_string().bytes().map(|b| b - b'0').collect()
}

/// Construct only after cancelling decimal trailing zeros. No intermediate
/// Decimal operation may round a value into the representable range.
fn exact_decimal(mut digits: Vec<u8>, mut scale: u32, negative: bool) -> Result<Decimal> {
    let Some(first) = digits.iter().position(|&digit| digit != 0) else {
        return Ok(Decimal::ZERO);
    };
    digits.drain(..first);
    while scale > 0 && digits.last() == Some(&0) {
        digits.pop();
        scale -= 1;
    }
    if scale > 28 || digits.len() > 29 {
        return Err(arithmetic());
    }
    let mut text = String::with_capacity(32);
    if negative {
        text.push('-');
    }
    if digits.len() <= scale as usize {
        text.push_str("0.");
        for _ in digits.len()..scale as usize {
            text.push('0');
        }
        text.extend(digits.iter().map(|&digit| char::from(b'0' + digit)));
    } else {
        let integer_digits = digits.len() - scale as usize;
        for (index, digit) in digits.into_iter().enumerate() {
            if scale > 0 && index == integer_digits {
                text.push('.');
            }
            text.push(char::from(b'0' + digit));
        }
    }
    Decimal::from_str_exact(&text).map_err(|_| arithmetic())
}

/// A Decimal coefficient has at most 29 digits, so this needs at most 58 slots.
fn multiply_digits(a: u128, b: u128) -> Vec<u8> {
    let a = digits(a);
    let b = digits(b);
    let mut result = vec![0u32; a.len() + b.len()];
    for (i, left) in a.iter().rev().enumerate() {
        for (j, right) in b.iter().rev().enumerate() {
            result[i + j] += u32::from(*left) * u32::from(*right);
        }
    }
    for i in 0..result.len() - 1 {
        result[i + 1] += result[i] / 10;
        result[i] %= 10;
    }
    result.into_iter().rev().map(|digit| digit as u8).collect()
}

pub(super) fn product(a: Decimal, b: Decimal) -> Result<Decimal> {
    let left = a.mantissa();
    let right = b.mantissa();
    let coefficient = match left.checked_mul(right) {
        Some(n) => digits(n.unsigned_abs()),
        None => multiply_digits(left.unsigned_abs(), right.unsigned_abs()),
    };
    let scale = a.scale() + b.scale();
    exact_decimal(coefficient, scale, (left < 0) != (right < 0))
}

fn increment(digits: &mut Vec<u8>) {
    for digit in digits.iter_mut().rev() {
        if *digit < 9 {
            *digit += 1;
            return;
        }
        *digit = 0;
    }
    digits.insert(0, 1);
}

pub(super) fn divide(a: Decimal, b: Decimal) -> Result<Decimal> {
    let numerator = a.mantissa().unsigned_abs();
    let denominator = b.mantissa().unsigned_abs();
    if denominator == 0 {
        return Err(arithmetic());
    }
    let exponent = 12 + b.scale() as i32 - a.scale() as i32;
    let quotient = numerator / denominator;
    let mut remainder = numerator % denominator;
    let coefficient = if exponent >= 0 {
        // Long division avoids materializing numerator * 10^exponent (up to
        // 69 digits). The remainder stays below a u96 denominator at every step.
        let mut coefficient = digits(quotient);
        for _ in 0..exponent {
            remainder *= 10;
            coefficient.push((remainder / denominator) as u8);
            remainder %= denominator;
        }
        let twice_remainder = remainder * 2;
        if twice_remainder > denominator
            || twice_remainder == denominator
                && coefficient.last().is_some_and(|digit| digit % 2 == 1)
        {
            increment(&mut coefficient);
        }
        coefficient
    } else {
        // Divide the integer quotient by 10^(-exponent), keeping the original
        // rational remainder to distinguish an exact tie from just above it.
        let divisor = 10u128.pow((-exponent) as u32);
        let retained = quotient / divisor;
        let discarded = quotient % divisor;
        let halfway = divisor / 2;
        let round_up =
            discarded > halfway || discarded == halfway && (remainder != 0 || retained % 2 == 1);
        digits(retained + u128::from(round_up))
    };
    exact_decimal(coefficient, 12, (a.mantissa() < 0) != (b.mantissa() < 0))
}
pub(super) fn mean(values: &[Decimal]) -> Result<Decimal> {
    divide(sum(values.iter().copied())?, Decimal::from(values.len()))
}
pub(super) fn store(v: Decimal) -> String {
    v.round_dp_with_strategy(12, RoundingStrategy::MidpointNearestEven)
        .normalize()
        .to_string()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn decimal(value: &str) -> Decimal {
        Decimal::from_str_exact(value).unwrap()
    }

    fn assert_overflow(result: Result<Decimal>) {
        let error = result.unwrap_err();
        assert_eq!(
            (error.code.as_str(), error.field.as_str()),
            ("numeric_overflow", "state_decimal")
        );
    }

    #[test]
    fn exact_product_cancels_trailing_zeros_before_checking_scale() {
        let minimum = decimal("0.0000000000000000000000000001");
        let twice_minimum = decimal("0.0000000000000000000000000002");
        assert_eq!(product(twice_minimum, decimal("0.5")).unwrap(), minimum);
        assert_eq!(product(-twice_minimum, decimal("0.5")).unwrap(), -minimum);
        assert_eq!(product(minimum, Decimal::ONE).unwrap(), minimum);
        assert_eq!(product(minimum, Decimal::ZERO).unwrap(), Decimal::ZERO);
        assert_overflow(product(minimum, decimal("0.1")));
    }

    #[test]
    fn wide_integer_product_can_be_exact_after_decimal_cancellation() {
        // (2^95 / 10^28) * 5^28 = 2^67. The uncancelled product exceeds i128.
        let left = decimal("3.9614081257132168796771975168");
        let right = decimal("37252902984619140625");
        let expected = decimal("147573952589676412928");
        assert_eq!(product(left, right).unwrap(), expected);
        assert_eq!(product(right, left).unwrap(), expected);
        assert_eq!(product(-left, right).unwrap(), -expected);
        assert_eq!(product(-left, -right).unwrap(), expected);
        assert_eq!(product(Decimal::MAX, Decimal::ONE).unwrap(), Decimal::MAX);
        assert_overflow(product(Decimal::MAX, decimal("2")));
        assert_overflow(product(Decimal::MAX, Decimal::MAX));
    }

    #[test]
    fn division_rounds_the_exact_rational_once_at_twelve_places() {
        let just_above_twice_half = decimal("0.0000000000010000000000000001");
        let unit = decimal("0.000000000001");
        assert_eq!(divide(just_above_twice_half, decimal("2")).unwrap(), unit);
        assert_eq!(divide(-just_above_twice_half, decimal("2")).unwrap(), -unit);
        assert_eq!(divide(just_above_twice_half, decimal("-2")).unwrap(), -unit);
        assert_eq!(
            divide(decimal("0.0000000000009999999999999999"), decimal("2")).unwrap(),
            Decimal::ZERO
        );
    }

    #[test]
    fn signed_ties_choose_even_in_both_scale_directions() {
        for (numerator, denominator, expected) in [
            ("0.000000000001", "2", "0"),
            ("0.000000000003", "2", "0.000000000002"),
            ("0.000000000005", "2", "0.000000000002"),
            ("0.0000000000025", "5", "0"),
            ("0.0000000000075", "5", "0.000000000002"),
            ("0.0000000000125", "5", "0.000000000002"),
            ("1", "2000000000000", "0"),
            ("3", "2000000000000", "0.000000000002"),
            ("5", "2000000000000", "0.000000000002"),
            ("1999999999999", "2000000000000", "1"),
        ] {
            let numerator = decimal(numerator);
            let denominator = decimal(denominator);
            let expected = decimal(expected);
            assert_eq!(divide(numerator, denominator).unwrap(), expected);
            assert_eq!(divide(-numerator, denominator).unwrap(), -expected);
            assert_eq!(divide(numerator, -denominator).unwrap(), -expected);
            assert_eq!(divide(-numerator, -denominator).unwrap(), expected);
        }
    }

    #[test]
    fn division_handles_minimum_scale_large_results_and_real_overflow() {
        let minimum = decimal("0.0000000000000000000000000001");
        assert_eq!(divide(minimum, minimum).unwrap(), Decimal::ONE);
        assert_eq!(divide(minimum, Decimal::ONE).unwrap(), Decimal::ZERO);
        assert_eq!(divide(Decimal::MAX, Decimal::ONE).unwrap(), Decimal::MAX);
        assert_eq!(divide(-Decimal::MAX, Decimal::ONE).unwrap(), -Decimal::MAX);
        assert_eq!(divide(Decimal::ZERO, minimum).unwrap(), Decimal::ZERO);
        assert_eq!(
            divide(decimal("1"), decimal("6")).unwrap(),
            decimal("0.166666666667")
        );
        assert_overflow(divide(Decimal::MAX, decimal("0.1")));
        assert_overflow(divide(Decimal::MAX, minimum));
        assert_overflow(divide(Decimal::ONE, Decimal::ZERO));
        assert_overflow(divide(Decimal::ZERO, Decimal::ZERO));
    }

    #[test]
    fn canonical_boundary_reads_every_representable_output_without_float_conversion() {
        assert_eq!(number(&store(Decimal::MAX)).unwrap(), Decimal::MAX);
        for invalid in [
            "NaN",
            "1e2",
            "+1",
            "01",
            ".1",
            "1.",
            "0.00000000000000000000000000001",
        ] {
            assert!(number(invalid).is_err(), "{invalid}");
        }
        assert!(number("79228162514264337593543950336").is_err());
    }
}
