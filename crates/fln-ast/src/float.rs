//! Ordered floating-point wrapper for FLN values.

use alloc::format;
use core::cmp::Ordering;
use core::error::Error;
use core::fmt;
use core::hash::{Hash, Hasher};
use core::ops::Neg;

/// Error returned by [`Float::try_new`] when given `NaN`, `+inf`, or `-inf`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
#[must_use]
pub struct NonFiniteFloatError {
    kind: NonFiniteKind,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
enum NonFiniteKind {
    Nan,
    PosInfinity,
    NegInfinity,
}

impl fmt::Display for NonFiniteFloatError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self.kind {
            NonFiniteKind::Nan => f.write_str("NaN is not a valid finite FLN/Flick float literal"),
            NonFiniteKind::PosInfinity => {
                f.write_str("inf is not a valid finite FLN/Flick float literal")
            }
            NonFiniteKind::NegInfinity => {
                f.write_str("-inf is not a valid finite FLN/Flick float literal")
            }
        }
    }
}

impl Error for NonFiniteFloatError {}

/// An `f64` wrapper implementing total [`Eq`], [`Ord`], and [`Hash`].
///
/// Equality, ordering, and hashing canonicalize `-0.0` to `+0.0` and treat all
/// `NaN` bit patterns as equal and greater than positive infinity, while
/// preserving the original `f64` value for formatting and retrieval.
#[derive(Debug, Clone, Copy)]
#[repr(transparent)]
pub struct Float(f64);

impl Float {
    /// Wraps a raw `f64`.
    pub const fn new(value: f64) -> Self {
        Self(value)
    }

    /// Wraps `value` if it is finite (a valid Flick/FLN numeric literal).
    ///
    /// # Errors
    ///
    /// Returns [`NonFiniteFloatError`] for `NaN`, `+inf`, and `-inf`.
    pub fn try_new(value: f64) -> Result<Self, NonFiniteFloatError> {
        if value.is_finite() {
            Ok(Self(value))
        } else if value.is_nan() {
            Err(NonFiniteFloatError {
                kind: NonFiniteKind::Nan,
            })
        } else if value.is_sign_positive() {
            Err(NonFiniteFloatError {
                kind: NonFiniteKind::PosInfinity,
            })
        } else {
            Err(NonFiniteFloatError {
                kind: NonFiniteKind::NegInfinity,
            })
        }
    }

    /// Returns `true` if the underlying `f64` is neither `NaN` nor infinite.
    pub const fn is_finite(self) -> bool {
        self.0.is_finite()
    }

    /// Returns the underlying `f64`.
    pub const fn into_inner(self) -> f64 {
        self.0
    }

    fn canonical_f64(self) -> f64 {
        if self.0 == 0.0 {
            0.0
        } else if self.0.is_nan() {
            f64::NAN
        } else {
            self.0
        }
    }

    fn canonical_bits(self) -> u64 {
        self.canonical_f64().to_bits()
    }
}

impl Default for Float {
    fn default() -> Self {
        Self(0.0)
    }
}

impl Neg for Float {
    type Output = Self;

    fn neg(self) -> Self::Output {
        Self(-self.0)
    }
}

impl From<f32> for Float {
    fn from(value: f32) -> Self {
        Self(f64::from(value))
    }
}

impl From<f64> for Float {
    fn from(value: f64) -> Self {
        Self(value)
    }
}

impl From<Float> for f64 {
    fn from(value: Float) -> Self {
        value.0
    }
}

impl PartialEq for Float {
    fn eq(&self, other: &Self) -> bool {
        self.cmp(other) == Ordering::Equal
    }
}

impl Eq for Float {}

impl PartialOrd for Float {
    fn partial_cmp(&self, other: &Self) -> Option<Ordering> {
        Some(self.cmp(other))
    }
}

impl Ord for Float {
    fn cmp(&self, other: &Self) -> Ordering {
        self.canonical_f64().total_cmp(&other.canonical_f64())
    }
}

impl Hash for Float {
    fn hash<H: Hasher>(&self, state: &mut H) {
        self.canonical_bits().hash(state);
    }
}

impl fmt::Display for Float {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        if self.0.is_finite() {
            let rendered = format!("{:?}", self.0);
            if rendered.contains(['.', 'e', 'E']) {
                f.write_str(&rendered)
            } else {
                write!(f, "{rendered}.0")
            }
        } else {
            write!(f, "{}", self.0)
        }
    }
}
