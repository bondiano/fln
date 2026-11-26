//! Arbitrary-precision signed integer values for FLN `BigInt` literals (`42n`, `-10n`).

use std::cmp::Ordering;
use std::error::Error;
use std::fmt;
use std::str::FromStr;

use fln_literals::{bigint_digits, bigint_to_decimal};

/// Error returned when parsing a [`BigInt`] from text fails.
#[derive(Debug, Clone, PartialEq, Eq)]
#[must_use]
pub struct BigIntError {
    message: String,
}

impl BigIntError {
    fn new(message: impl Into<String>) -> Self {
        Self {
            message: message.into(),
        }
    }
}

impl fmt::Display for BigIntError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.message)
    }
}

impl Error for BigIntError {}

/// A canonical arbitrary-precision signed integer stored in base 10.
///
/// Zero is always stored as `"0"` (never `"-0"`), and leading zeros are
/// stripped, so structural [`Eq`] and [`Hash`] agree with numeric [`Ord`].
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct BigInt {
    /// Canonical base-10 string: `"0"`, `"[1-9][0-9]*"`, or `"-[1-9][0-9]*"`.
    decimal: String,
}

impl BigInt {
    /// Parses a signed `BigInt` from decimal, `0x`, `0o`, or `0b` digits, with
    /// optional leading `-`, `_` separators, and optional trailing `n`.
    ///
    /// # Errors
    ///
    /// Returns [`BigIntError`] if `input` is empty or contains invalid digits.
    pub fn parse(input: &str) -> Result<Self, BigIntError> {
        let (negative, rest) = match input.strip_prefix('-') {
            Some(tail) => (true, tail),
            None => (false, input),
        };
        let cleaned = bigint_digits(rest);
        let Some(magnitude) = bigint_to_decimal(&cleaned) else {
            return Err(BigIntError::new(format!(
                "invalid BigInt literal: {input:?}"
            )));
        };
        Ok(Self::from_sign_and_decimal(negative, magnitude))
    }

    pub(crate) fn from_sign_and_decimal(negative: bool, magnitude: String) -> Self {
        if !negative || magnitude == "0" {
            Self { decimal: magnitude }
        } else {
            let mut decimal = String::with_capacity(1 + magnitude.len());
            decimal.push('-');
            decimal.push_str(&magnitude);
            Self { decimal }
        }
    }

    /// Returns the canonical base-10 representation (without the trailing `n`).
    pub fn as_str(&self) -> &str {
        &self.decimal
    }

    /// Returns `true` if this integer is strictly negative.
    pub fn is_negative(&self) -> bool {
        self.decimal.starts_with('-')
    }

    /// Returns `true` if this integer equals zero.
    pub fn is_zero(&self) -> bool {
        self.decimal == "0"
    }

    /// Returns the arithmetic negation of this integer.
    #[must_use]
    pub fn negate(self) -> Self {
        if self.is_zero() {
            return self;
        }
        if let Some(pos) = self.decimal.strip_prefix('-') {
            Self {
                decimal: pos.to_owned(),
            }
        } else {
            let mut neg = String::with_capacity(1 + self.decimal.len());
            neg.push('-');
            neg.push_str(&self.decimal);
            Self { decimal: neg }
        }
    }

    /// Converts this `BigInt` into `i128` if it fits within `i128::MIN..=i128::MAX`.
    pub fn to_i128(&self) -> Option<i128> {
        self.decimal.parse().ok()
    }

    /// Converts this `BigInt` into `i64` if it fits within `i64::MIN..=i64::MAX`.
    pub fn to_i64(&self) -> Option<i64> {
        self.decimal.parse().ok()
    }

    /// Converts this `BigInt` into `u64` if it fits within `0..=u64::MAX`.
    pub fn to_u64(&self) -> Option<u64> {
        self.decimal.parse().ok()
    }

    fn magnitude(&self) -> &str {
        self.decimal.strip_prefix('-').unwrap_or(&self.decimal)
    }
}

impl FromStr for BigInt {
    type Err = BigIntError;

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        Self::parse(s)
    }
}

impl PartialOrd for BigInt {
    fn partial_cmp(&self, other: &Self) -> Option<Ordering> {
        Some(self.cmp(other))
    }
}

impl Ord for BigInt {
    fn cmp(&self, other: &Self) -> Ordering {
        match (self.is_negative(), other.is_negative()) {
            (true, false) => Ordering::Less,
            (false, true) => Ordering::Greater,
            (false, false) => compare_magnitude(self.magnitude(), other.magnitude()),
            (true, true) => compare_magnitude(other.magnitude(), self.magnitude()),
        }
    }
}

fn compare_magnitude(a: &str, b: &str) -> Ordering {
    a.len().cmp(&b.len()).then_with(|| a.cmp(b))
}

impl fmt::Display for BigInt {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.decimal)
    }
}

macro_rules! impl_from_primitive_int {
    ($($ty:ty),+ $(,)?) => {
        $(
            impl From<$ty> for BigInt {
                fn from(value: $ty) -> Self {
                    Self {
                        decimal: value.to_string(),
                    }
                }
            }
        )+
    };
}

impl_from_primitive_int!(i8, i16, i32, i64, i128, u8, u16, u32, u64, u128);

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn canonicalization_and_numeric_order() {
        let neg_zero = BigInt::parse("-0n").expect("neg zero");
        assert_eq!(neg_zero, BigInt::from(0_i32));
        assert!(!neg_zero.is_negative());

        let hex = BigInt::parse("0xFF_FFn").expect("hex");
        assert_eq!(hex.as_str(), "65535");

        let a = BigInt::from(-100_i64);
        let b = BigInt::from(-20_i64);
        let c = BigInt::from(2_i64);
        let d = BigInt::from(10_i64);
        assert!(a < b);
        assert!(b < c);
        assert!(c < d);
    }
}
