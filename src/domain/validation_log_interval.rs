//! Outward Q28 intervals and the finite atanh sum with an explicit positive tail bound.
use super::{MAX_ENDPOINT, MAX_TERMS, SCALE, arithmetic, wide::product_quotient};
use crate::domain::error::Result;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct Interval {
    pub lower: i128,
    pub upper: i128,
}
impl Interval {
    pub fn new(lower: i128, upper: i128) -> Result<Self> {
        if lower < -MAX_ENDPOINT || lower > upper || upper > MAX_ENDPOINT {
            return Err(arithmetic());
        }
        Ok(Self { lower, upper })
    }
    pub fn ratio(numerator: i128, denominator: i128) -> Result<Self> {
        if numerator < 0 || denominator <= 0 {
            return Err(arithmetic());
        }
        let (lower, upper) =
            product_quotient(numerator as u128, SCALE as u128, denominator as u128)?;
        Self::new(
            i128::try_from(lower).map_err(|_| arithmetic())?,
            i128::try_from(upper).map_err(|_| arithmetic())?,
        )
    }
    pub fn product(self, other: Self) -> Result<Self> {
        if self.lower < 0 || other.lower < 0 {
            return Err(arithmetic());
        }
        let (lower, _) = product_quotient(self.lower as u128, other.lower as u128, SCALE as u128)?;
        let (_, upper) = product_quotient(self.upper as u128, other.upper as u128, SCALE as u128)?;
        Self::new(
            i128::try_from(lower).map_err(|_| arithmetic())?,
            i128::try_from(upper).map_err(|_| arithmetic())?,
        )
    }
    pub fn add(self, other: Self) -> Result<Self> {
        Self::new(
            self.lower.checked_add(other.lower).ok_or_else(arithmetic)?,
            self.upper.checked_add(other.upper).ok_or_else(arithmetic)?,
        )
    }
    pub fn subtract(self, other: Self) -> Result<Self> {
        Self::new(
            self.lower.checked_sub(other.upper).ok_or_else(arithmetic)?,
            self.upper.checked_sub(other.lower).ok_or_else(arithmetic)?,
        )
    }
    pub fn scale(self, multiplier: u32) -> Result<Self> {
        Self::new(
            self.lower
                .checked_mul(i128::from(multiplier))
                .ok_or_else(arithmetic)?,
            self.upper
                .checked_mul(i128::from(multiplier))
                .ok_or_else(arithmetic)?,
        )
    }
    fn divide_integer(self, denominator: usize) -> Result<Self> {
        if self.lower < 0 || denominator == 0 || denominator > 2 * MAX_TERMS + 1 {
            return Err(arithmetic());
        }
        let (lower, _) = product_quotient(self.lower as u128, 1, denominator as u128)?;
        let (_, upper) = product_quotient(self.upper as u128, 1, denominator as u128)?;
        Self::new(
            i128::try_from(lower).map_err(|_| arithmetic())?,
            i128::try_from(upper).map_err(|_| arithmetic())?,
        )
    }
}

pub(super) struct Series {
    square: Interval,
    power: Interval,
    sum: Interval,
    pub terms: usize,
}
impl Series {
    /// m is exact and in[1,2]; m=2 is used only for the shared ln2 interval.
    pub fn new(m: i128) -> Result<Self> {
        if !(SCALE..=2 * SCALE).contains(&m) {
            return Err(arithmetic());
        }
        let z = Interval::ratio(m - SCALE, m + SCALE)?;
        Ok(Self {
            square: z.product(z)?,
            power: z,
            sum: Interval::new(0, 0)?,
            terms: 0,
        })
    }
    pub fn next(&mut self) -> Result<Interval> {
        if self.terms >= MAX_TERMS {
            return Err(arithmetic());
        }
        let odd = 2 * self.terms + 1;
        let sum = self.sum.add(self.power.divide_integer(odd)?)?;
        let power = self.power.product(self.square)?;
        let terms = self.terms + 1;
        // After N terms: tail <=2*z_upper^(2N+1)/((2N+1)*(1-z_upper^2)).
        // power.upper encloses that power; square.upper encloses z_upper^2 too.
        let denominator = (SCALE - self.square.upper)
            .checked_mul((2 * terms + 1) as i128)
            .ok_or_else(arithmetic)?;
        let tail = Interval::ratio(
            power.upper.checked_mul(2).ok_or_else(arithmetic)?,
            denominator,
        )?
        .upper;
        let doubled = sum.scale(2)?;
        let result = Interval::new(
            doubled.lower,
            doubled.upper.checked_add(tail).ok_or_else(arithmetic)?,
        )?;
        self.sum = sum;
        self.power = power;
        self.terms = terms;
        Ok(result)
    }
}
