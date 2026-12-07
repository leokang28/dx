//! A fixed 62-decimal-digit product, divided before conversion back to a machine integer.
use super::{MAX_DENOMINATOR, arithmetic};
use crate::domain::error::Result;

const DIGITS: usize = 31;
const LIMIT: u128 = 10u128.pow(DIGITS as u32);

fn digits(mut value: u128) -> ([u8; DIGITS], usize) {
    let mut result = [0; DIGITS];
    let mut count = 0;
    while value > 0 {
        result[count] = (value % 10) as u8;
        value /= 10;
        count += 1;
    }
    (result, count)
}

/// Nonnegative floor/ceiling of a*b/d. No rounded Decimal intermediate or growing bigint.
pub(super) fn product_quotient(a: u128, b: u128, denominator: u128) -> Result<(u128, u128)> {
    if a >= LIMIT || b >= LIMIT || denominator == 0 || denominator > MAX_DENOMINATOR as u128 {
        return Err(arithmetic());
    }
    let (left, left_count) = digits(a);
    let (right, right_count) = digits(b);
    let mut product = [0u32; DIGITS * 2];
    for (i, &left) in left[..left_count].iter().enumerate() {
        for (j, &right) in right[..right_count].iter().enumerate() {
            // At most 31 products of two digits plus carry, well inside u32.
            product[i + j] += u32::from(left) * u32::from(right);
        }
    }
    for index in 0..product.len() - 1 {
        product[index + 1] += product[index] / 10;
        product[index] %= 10;
    }
    if product[product.len() - 1] > 9 {
        return Err(arithmetic());
    }
    let mut quotient = 0u128;
    let mut remainder = 0u128;
    for digit in product.into_iter().rev() {
        // remainder < d <= 513*S, so 10*remainder+digit fits u128; still checked.
        let next = remainder
            .checked_mul(10)
            .and_then(|n| n.checked_add(u128::from(digit)))
            .ok_or_else(arithmetic)?;
        quotient = quotient
            .checked_mul(10)
            .and_then(|n| n.checked_add(next / denominator))
            .ok_or_else(arithmetic)?;
        remainder = next % denominator;
    }
    let upper = quotient
        .checked_add(u128::from(remainder != 0))
        .ok_or_else(arithmetic)?;
    Ok((quotient, upper))
}
