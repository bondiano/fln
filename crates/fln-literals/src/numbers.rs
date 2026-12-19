//! Flick-compatible number and `BigInt` scanning, validation, and decoding.

use alloc::borrow::{Cow, ToOwned as _};
use alloc::string::{String, ToString};
use alloc::vec::Vec;
use core::error::Error;
use core::fmt;
use core::fmt::Write as _;
use core::str;

/// Little-endian base 10^9 limb radix used by [`bigint_to_decimal`].
const LIMB_BASE: u64 = 1_000_000_000;

/// Numeric base of an integer or `BigInt` literal.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Radix {
    /// Base 2 (`0b...` / `0B...`).
    Binary,
    /// Base 8 (`0o...` / `0O...`).
    Octal,
    /// Base 10.
    Decimal,
    /// Base 16 (`0x...` / `0X...`).
    Hex,
}

impl Radix {
    /// Returns the numeric base (`2`, `8`, `10`, or `16`).
    #[inline]
    pub const fn base(self) -> u32 {
        match self {
            Self::Binary => 2,
            Self::Octal => 8,
            Self::Decimal => 10,
            Self::Hex => 16,
        }
    }
}

/// Optional explicit type suffix on a Flick numeric literal.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum NumSuffix {
    /// `i8`
    Int8,
    /// `i16`
    Int16,
    /// `i32`
    Int32,
    /// `i64`
    Int64,
    /// `u8`
    UInt8,
    /// `u16`
    UInt16,
    /// `u32`
    UInt32,
    /// `u64`
    UInt64,
    /// `f32`
    Float32,
}

impl NumSuffix {
    /// Parses a suffix identifier such as `"i32"` or `"f32"`.
    #[inline]
    pub fn from_suffix(s: &str) -> Option<Self> {
        match s.as_bytes() {
            b"i8" => Some(Self::Int8),
            b"i16" => Some(Self::Int16),
            b"i32" => Some(Self::Int32),
            b"i64" => Some(Self::Int64),
            b"u8" => Some(Self::UInt8),
            b"u16" => Some(Self::UInt16),
            b"u32" => Some(Self::UInt32),
            b"u64" => Some(Self::UInt64),
            b"f32" => Some(Self::Float32),
            _ => None,
        }
    }

    /// Returns the canonical textual spelling of the suffix.
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Int8 => "i8",
            Self::Int16 => "i16",
            Self::Int32 => "i32",
            Self::Int64 => "i64",
            Self::UInt8 => "u8",
            Self::UInt16 => "u16",
            Self::UInt32 => "u32",
            Self::UInt64 => "u64",
            Self::Float32 => "f32",
        }
    }

    /// Returns `true` for floating-point suffixes (`f32`).
    pub const fn is_fractional(self) -> bool {
        matches!(self, Self::Float32)
    }

    /// Returns `true` for unsigned integer suffixes (`u8`..`u64`).
    pub const fn is_unsigned(self) -> bool {
        matches!(
            self,
            Self::UInt8 | Self::UInt16 | Self::UInt32 | Self::UInt64
        )
    }
}

/// Classification of a scanned Flick numeric literal.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum NumberKind {
    /// An integer literal without fractional part or exponent.
    Integer {
        /// Numeric base of the digits.
        radix: Radix,
        /// Optional explicit integer width suffix (`i8`..`u64`).
        suffix: Option<NumSuffix>,
    },
    /// A floating-point literal (has `.`, `e`/`E`, or `f32` suffix).
    Float {
        /// Optional `f32` suffix.
        suffix: Option<NumSuffix>,
    },
    /// An arbitrary-precision integer literal ending in `n`.
    BigInt {
        /// Numeric base of the digits.
        radix: Radix,
    },
}

/// Result of scanning a single Flick numeric literal.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct ScannedNumber {
    /// Exclusive end byte offset within the source string.
    pub end: usize,
    /// Kind, radix, and optional suffix of the scanned literal.
    pub kind: NumberKind,
}

/// Specific lexical error detected while scanning a numeric literal.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum NumberErrorKind {
    /// Input at `start` did not begin with an ASCII digit.
    MissingDigits,
    /// Literal started with `.` before a digit (e.g. `.5`).
    LeadingDot,
    /// Literal ended with `.` without fractional digits (e.g. `5.`).
    TrailingDot,
    /// Decimal literal had a leading zero (e.g. `010` or `0_1`).
    LeadingZero,
    /// Radix prefix `0x`/`0o`/`0b` had no following digits.
    MissingRadixDigits,
    /// Exponent `e`/`E` had no following digits.
    MissingExponentDigits,
    /// `_` did not sit strictly between two digits of the active radix.
    InvalidSeparator,
    /// `n` suffix used on a float or leading-zero literal.
    InvalidBigInt,
    /// Integer suffix (`i8`..`u64`) used on a float literal.
    InvalidIntSuffixOnFloat,
    /// `f32` suffix used on a non-decimal radix literal.
    NonDecimalFloat32,
    /// Unknown or invalid trailing identifier/digit suffix.
    InvalidSuffix,
}

/// Lexical error returned by [`scan_number`] or emitted by [`scan_number_recover`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
#[must_use]
pub struct NumberError {
    /// Start byte offset of the offending span.
    pub start: usize,
    /// Exclusive end byte offset of the offending span.
    pub end: usize,
    /// Exclusive end byte offset of the full scanned numeric token (for recovery).
    pub token_end: usize,
    /// Classification of the numeric error.
    pub kind: NumberErrorKind,
    /// Classification of the scanned numeric token even when malformed (for example `BigInt` for `010n`).
    pub number_kind: NumberKind,
}

impl NumberError {
    /// Returns the human-readable diagnostic message matching Flick's rules.
    pub const fn message(self) -> &'static str {
        match self.kind {
            NumberErrorKind::MissingDigits => "expected a numeric digit",
            NumberErrorKind::LeadingDot => {
                "a number cannot start with `.`; write a leading `0`, e.g. `0.5`"
            }
            NumberErrorKind::TrailingDot => {
                "a number cannot end with `.`; write a digit after it, e.g. `5.0`"
            }
            NumberErrorKind::LeadingZero => {
                "a decimal number cannot have a leading zero (legacy octal is not supported; use `0o`)"
            }
            NumberErrorKind::MissingRadixDigits => "missing digits after the radix prefix",
            NumberErrorKind::MissingExponentDigits => "missing digits in the exponent",
            NumberErrorKind::InvalidSeparator => {
                "`_` separates two digits; it cannot start, end or repeat"
            }
            NumberErrorKind::InvalidBigInt => {
                "a BigInt literal is an integer without fraction, exponent or leading zero"
            }
            NumberErrorKind::InvalidIntSuffixOnFloat => {
                "an integer literal suffix cannot be used with a fraction or exponent"
            }
            NumberErrorKind::NonDecimalFloat32 => "a `f32` literal must be written in decimal",
            NumberErrorKind::InvalidSuffix => {
                "a number cannot be directly followed by a letter or digit of another base"
            }
        }
    }
}

impl fmt::Display for NumberError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.message())
    }
}

impl Error for NumberError {}

/// Scans a single unsigned Flick numeric literal starting at byte offset
/// `start` with error recovery.
///
/// Always returns the [`ScannedNumber`] covering the full token (including
/// [`NumberKind::BigInt`] for malformed `BigInt` literals such as `010n` or
/// `1.5n`) and reports lexical violations via `on_error`.
///
/// For leading-dot forms such as `.5abc`, scans the inner number starting at
/// `start + 1` (reporting any inner error first), then reports
/// [`NumberErrorKind::LeadingDot`] over `start..end` and returns
/// [`NumberKind::Float`], matching `flick-syntax`.
#[inline]
pub fn scan_number_recover(
    src: &str,
    start: usize,
    mut on_error: impl FnMut(NumberError),
) -> ScannedNumber {
    let bytes = src.as_bytes();
    if bytes.get(start) == Some(&b'.') && bytes.get(start + 1).is_some_and(u8::is_ascii_digit) {
        return scan_leading_dot_recover(src, start, &mut on_error);
    }
    scan_number_body(src, start, &mut on_error)
}

fn scan_leading_dot_recover(
    src: &str,
    start: usize,
    on_error: &mut impl FnMut(NumberError),
) -> ScannedNumber {
    let bytes = src.as_bytes();
    let mut pos = start + 1;
    let mut problem: Option<(usize, usize, NumberErrorKind)> = None;

    scan_decimal_digits(bytes, &mut pos, &mut problem);
    if matches!(bytes.get(pos), Some(b'e' | b'E')) {
        pos += 1;
        if matches!(bytes.get(pos), Some(b'+' | b'-')) {
            pos += 1;
        }
        if !scan_decimal_digits(bytes, &mut pos, &mut problem) {
            problem.get_or_insert((start + 1, pos, NumberErrorKind::MissingExponentDigits));
        }
    }

    let kind = if bytes.get(pos).copied().is_some_and(is_ident_byte) {
        scan_suffix(src, start, &mut pos, Radix::Decimal, false, &mut problem)
    } else {
        NumberKind::Float { suffix: None }
    };

    if let Some((err_start, err_end, err_kind)) = problem {
        on_error(NumberError {
            start: err_start,
            end: err_end,
            token_end: pos,
            kind: err_kind,
            number_kind: kind,
        });
    }

    on_error(NumberError {
        start,
        end: pos,
        token_end: pos,
        kind: NumberErrorKind::LeadingDot,
        number_kind: kind,
    });

    ScannedNumber { end: pos, kind }
}

fn scan_number_body(
    src: &str,
    start: usize,
    on_error: &mut impl FnMut(NumberError),
) -> ScannedNumber {
    let bytes = src.as_bytes();
    if !bytes.get(start).is_some_and(u8::is_ascii_digit) {
        let kind = NumberKind::Integer {
            radix: Radix::Decimal,
            suffix: None,
        };
        on_error(NumberError {
            start,
            end: start,
            token_end: start,
            kind: NumberErrorKind::MissingDigits,
            number_kind: kind,
        });
        return ScannedNumber { end: start, kind };
    }

    let mut pos = start;
    let mut problem: Option<(usize, usize, NumberErrorKind)> = None;

    let radix = if bytes.get(pos) == Some(&b'0') {
        match bytes.get(pos + 1) {
            Some(b'x' | b'X') => Radix::Hex,
            Some(b'o' | b'O') => Radix::Octal,
            Some(b'b' | b'B') => Radix::Binary,
            _ => Radix::Decimal,
        }
    } else {
        Radix::Decimal
    };

    let mut integer_only = true;
    if radix == Radix::Decimal {
        let leading_zero = bytes.get(pos) == Some(&b'0')
            && bytes
                .get(pos + 1)
                .is_some_and(|&b| b.is_ascii_digit() || b == b'_');
        scan_decimal_digits(bytes, &mut pos, &mut problem);
        if leading_zero {
            problem.get_or_insert((start, pos, NumberErrorKind::LeadingZero));
        }
        if bytes.get(pos) == Some(&b'.') {
            let next = bytes.get(pos + 1);
            if next.is_some_and(u8::is_ascii_digit) {
                integer_only = false;
                pos += 1;
                scan_decimal_digits(bytes, &mut pos, &mut problem);
            } else if next != Some(&b'.') {
                pos += 1;
                problem.get_or_insert((start, pos, NumberErrorKind::TrailingDot));
            }
        }
        if matches!(bytes.get(pos), Some(b'e' | b'E')) {
            integer_only = false;
            pos += 1;
            if matches!(bytes.get(pos), Some(b'+' | b'-')) {
                pos += 1;
            }
            if !scan_decimal_digits(bytes, &mut pos, &mut problem) {
                problem.get_or_insert((start, pos, NumberErrorKind::MissingExponentDigits));
            }
        }
    } else {
        pos += 2;
        if !scan_radix_digits(bytes, &mut pos, radix, &mut problem) {
            problem.get_or_insert((start, pos, NumberErrorKind::MissingRadixDigits));
        }
    }

    let kind = if bytes.get(pos).copied().is_some_and(is_ident_byte) {
        scan_suffix(src, start, &mut pos, radix, integer_only, &mut problem)
    } else if integer_only {
        NumberKind::Integer {
            radix,
            suffix: None,
        }
    } else {
        NumberKind::Float { suffix: None }
    };

    if let Some((err_start, err_end, err_kind)) = problem {
        on_error(NumberError {
            start: err_start,
            end: err_end,
            token_end: pos,
            kind: err_kind,
            number_kind: kind,
        });
    }

    ScannedNumber { end: pos, kind }
}

/// Scans a single unsigned Flick numeric literal starting at byte offset `start`.
///
/// Follows Flick's lexical rules: decimal, `0x`, `0o`, and `0b` bases, `_`
/// digit separators, exponents, typed suffixes (`i8`..`u64`, `f32`), and
/// `BigInt` (`n`), while rejecting `.5`, `5.`, and leading decimal zeros.
/// Stops cleanly before `..` so range operators remain separate tokens.
///
/// # Errors
///
/// Returns [`NumberError`] if the token violates Flick's numeric literal rules.
pub fn scan_number(src: &str, start: usize) -> Result<ScannedNumber, NumberError> {
    let mut reported = None;
    let scanned = scan_number_recover(src, start, |err| {
        if err.kind == NumberErrorKind::LeadingDot || reported.is_none() {
            reported = Some(err);
        }
    });
    match reported {
        Some(err) => Err(err),
        None => Ok(scanned),
    }
}

fn scan_suffix(
    src: &str,
    start: usize,
    pos: &mut usize,
    radix: Radix,
    integer_only: bool,
    problem: &mut Option<(usize, usize, NumberErrorKind)>,
) -> NumberKind {
    let bytes = src.as_bytes();
    let suffix_start = *pos;
    while bytes.get(*pos).copied().is_some_and(is_ident_byte) {
        *pos += 1;
    }
    let suffix_str = &src[suffix_start..*pos];
    if suffix_str == "n" {
        let legacy = radix == Radix::Decimal && bytes[start] == b'0' && *pos - start > 2;
        if (!integer_only || legacy)
            && (problem.is_none() || matches!(problem, Some((_, _, NumberErrorKind::LeadingZero))))
        {
            *problem = Some((start, *pos, NumberErrorKind::InvalidBigInt));
        }
        return NumberKind::BigInt { radix };
    }
    if let Some(suffix) = NumSuffix::from_suffix(suffix_str) {
        if suffix == NumSuffix::Float32 {
            if radix != Radix::Decimal {
                problem.get_or_insert((start, *pos, NumberErrorKind::NonDecimalFloat32));
            }
            return NumberKind::Float {
                suffix: Some(suffix),
            };
        }
        if !integer_only {
            problem.get_or_insert((start, *pos, NumberErrorKind::InvalidIntSuffixOnFloat));
        }
        return NumberKind::Integer {
            radix,
            suffix: Some(suffix),
        };
    }
    problem.get_or_insert((suffix_start, *pos, NumberErrorKind::InvalidSuffix));
    if integer_only {
        NumberKind::Integer {
            radix,
            suffix: None,
        }
    } else {
        NumberKind::Float { suffix: None }
    }
}

fn scan_decimal_digits(
    bytes: &[u8],
    pos: &mut usize,
    problem: &mut Option<(usize, usize, NumberErrorKind)>,
) -> bool {
    let start = *pos;
    let mut i = start;
    let len = bytes.len();
    while i < len && bytes[i].is_ascii_digit() {
        i += 1;
    }
    if i >= len || bytes[i] != b'_' {
        *pos = i;
        return i > start;
    }
    scan_digits_slow(bytes, pos, i, Radix::Decimal, problem)
}

#[inline]
const fn is_radix_digit(b: u8, radix: Radix) -> bool {
    match radix {
        Radix::Binary => matches!(b, b'0' | b'1'),
        Radix::Octal => matches!(b, b'0'..=b'7'),
        Radix::Decimal => b.is_ascii_digit(),
        Radix::Hex => b.is_ascii_hexdigit(),
    }
}

#[inline]
fn is_base_digit(b: u8, base: u32) -> bool {
    match base {
        2 => matches!(b, b'0' | b'1'),
        8 => matches!(b, b'0'..=b'7'),
        10 => b.is_ascii_digit(),
        16 => b.is_ascii_hexdigit(),
        _ => char::from(b).is_digit(base),
    }
}

fn scan_radix_digits(
    bytes: &[u8],
    pos: &mut usize,
    radix: Radix,
    problem: &mut Option<(usize, usize, NumberErrorKind)>,
) -> bool {
    let start = *pos;
    let mut i = start;
    let len = bytes.len();
    while i < len && is_radix_digit(bytes[i], radix) {
        i += 1;
    }
    if i >= len || bytes[i] != b'_' {
        *pos = i;
        return i > start;
    }
    scan_digits_slow(bytes, pos, i, radix, problem)
}

fn scan_digits_slow(
    bytes: &[u8],
    pos: &mut usize,
    mut i: usize,
    radix: Radix,
    problem: &mut Option<(usize, usize, NumberErrorKind)>,
) -> bool {
    let len = bytes.len();
    let mut has_digit = i > *pos;
    let mut prev_digit = has_digit;
    while i < len {
        let b = bytes[i];
        if is_radix_digit(b, radix) {
            has_digit = true;
            prev_digit = true;
            i += 1;
        } else if b == b'_' {
            let next_digit = i + 1 < len && is_radix_digit(bytes[i + 1], radix);
            if !prev_digit || !next_digit {
                problem.get_or_insert((i, i + 1, NumberErrorKind::InvalidSeparator));
            }
            prev_digit = false;
            i += 1;
        } else {
            break;
        }
    }
    *pos = i;
    has_digit
}

#[inline]
const fn is_ident_byte(b: u8) -> bool {
    b.is_ascii_alphanumeric() || b == b'_'
}

/// Detects a radix prefix (`0x`, `0o`, `0b`, case-insensitive) and returns `(base, rest)`.
#[inline]
pub fn radix(digits: &str) -> Option<(u32, &str)> {
    let bytes = digits.as_bytes();
    if bytes.len() < 2 || bytes[0] != b'0' {
        return None;
    }
    let base = match bytes[1] {
        b'x' | b'X' => 16,
        b'o' | b'O' => 8,
        b'b' | b'B' => 2,
        _ => return None,
    };
    Some((base, &digits[2..]))
}

/// Splits an optional Flick numeric suffix (`i8`..`u64`, `f32`) from a numeric literal token.
///
/// Hexadecimal literals ending in `f32` (such as `0x1f32`) are NOT treated as
/// having an `f32` suffix, matching Flick's lexer rules.
#[inline]
pub fn split_number_suffix(text: &str) -> (&str, Option<NumSuffix>) {
    let bytes = text.as_bytes();
    let len = bytes.len();
    if len < 2 {
        return (text, None);
    }
    match bytes[len - 1] {
        b'8' => match bytes[len - 2] {
            b'i' => (&text[..len - 2], Some(NumSuffix::Int8)),
            b'u' => (&text[..len - 2], Some(NumSuffix::UInt8)),
            _ => (text, None),
        },
        b'2' if len >= 3 && bytes[len - 2] == b'3' => match bytes[len - 3] {
            b'i' => (&text[..len - 3], Some(NumSuffix::Int32)),
            b'u' => (&text[..len - 3], Some(NumSuffix::UInt32)),
            b'f' if !matches!(radix(text), Some((16, _))) => {
                (&text[..len - 3], Some(NumSuffix::Float32))
            }
            _ => (text, None),
        },
        b'4' if len >= 3 && bytes[len - 2] == b'6' => match bytes[len - 3] {
            b'i' => (&text[..len - 3], Some(NumSuffix::Int64)),
            b'u' => (&text[..len - 3], Some(NumSuffix::UInt64)),
            _ => (text, None),
        },
        b'6' if len >= 3 && bytes[len - 2] == b'1' => match bytes[len - 3] {
            b'i' => (&text[..len - 3], Some(NumSuffix::Int16)),
            b'u' => (&text[..len - 3], Some(NumSuffix::UInt16)),
            _ => (text, None),
        },
        _ => (text, None),
    }
}

/// Stack buffer size for stripping `_` separators without heap allocation.
const CLEAN_STACK_BUF: usize = 64;

fn clean_digits<'a>(stem: &'a str, buf: &'a mut [u8; CLEAN_STACK_BUF]) -> Cow<'a, str> {
    let bytes = stem.as_bytes();
    if !bytes.contains(&b'_') {
        return Cow::Borrowed(stem);
    }
    if bytes.len() <= CLEAN_STACK_BUF {
        let mut len = 0_usize;
        for &b in bytes {
            if b != b'_' {
                buf[len] = b;
                len += 1;
            }
        }
        if let Ok(cleaned) = str::from_utf8(&buf[..len]) {
            return Cow::Borrowed(cleaned);
        }
    }
    Cow::Owned(stem.chars().filter(|&c| c != '_').collect())
}

#[inline]
fn is_clean_radix_digits(digits: &str, base: u32) -> bool {
    !digits.is_empty() && digits.bytes().all(|b| is_base_digit(b, base))
}

#[inline]
fn is_clean_decimal_digits(digits: &str) -> bool {
    !digits.is_empty() && digits.bytes().all(|b| b.is_ascii_digit())
}

/// Returns `true` if `text` is lexically written as an integer literal: in a
/// radix (`0x`/`0o`/`0b`), or decimal digits with no fraction, exponent, or
/// fractional suffix (`f32`), regardless of whether its value fits in 128 bits.
pub fn is_integer_literal(text: &str) -> bool {
    let (stem, suffix) = split_number_suffix(text);
    if suffix.is_some_and(NumSuffix::is_fractional) {
        return false;
    }
    let mut buf = [0_u8; CLEAN_STACK_BUF];
    if let Some((base, rest)) = radix(stem) {
        let cleaned = clean_digits(rest, &mut buf);
        is_clean_radix_digits(&cleaned, base)
    } else {
        let cleaned = clean_digits(stem, &mut buf);
        is_clean_decimal_digits(&cleaned)
    }
}

#[inline]
fn is_valid_decimal_float_stem(stem: &str, suffix: Option<NumSuffix>) -> bool {
    let bytes = stem.as_bytes();
    if bytes.is_empty() || !bytes[0].is_ascii_digit() {
        return false;
    }
    let mut pos = 0_usize;
    let mut has_frac_or_exp = false;
    while pos < bytes.len() && (bytes[pos].is_ascii_digit() || bytes[pos] == b'_') {
        pos += 1;
    }
    if bytes.get(pos) == Some(&b'.') {
        if bytes[pos - 1] == b'_' {
            return false;
        }
        has_frac_or_exp = true;
        pos += 1;
        let frac_start = pos;
        if !bytes.get(pos).is_some_and(u8::is_ascii_digit) {
            return false;
        }
        while pos < bytes.len() && (bytes[pos].is_ascii_digit() || bytes[pos] == b'_') {
            pos += 1;
        }
        if pos == frac_start {
            return false;
        }
    }
    if matches!(bytes.get(pos), Some(b'e' | b'E')) {
        if bytes[pos - 1] == b'_' {
            return false;
        }
        has_frac_or_exp = true;
        pos += 1;
        if matches!(bytes.get(pos), Some(b'+' | b'-')) {
            pos += 1;
        }
        if !bytes.get(pos).is_some_and(u8::is_ascii_digit) {
            return false;
        }
        while pos < bytes.len() && (bytes[pos].is_ascii_digit() || bytes[pos] == b'_') {
            pos += 1;
        }
    }
    if pos != bytes.len() {
        return false;
    }
    if has_frac_or_exp && suffix.is_some_and(|s| !s.is_fractional()) {
        return false;
    }
    true
}

/// Decodes a Flick numeric token as an IEEE 754 `f64` (rounding radix literals to nearest-even).
pub fn number_value(text: &str) -> Option<f64> {
    let (stem, suffix) = split_number_suffix(text);
    let mut buf = [0_u8; CLEAN_STACK_BUF];
    if let Some((base, rest)) = radix(stem) {
        if suffix.is_some_and(NumSuffix::is_fractional) {
            return None;
        }
        let cleaned = clean_digits(rest, &mut buf);
        if !is_clean_radix_digits(&cleaned, base) {
            return None;
        }
        #[expect(
            clippy::cast_precision_loss,
            reason = "u128 -> f64 rounds to nearest-even, matching JS/Flick semantics"
        )]
        if let Ok(v) = u128::from_str_radix(&cleaned, base) {
            return Some(v as f64);
        }
        let decimal = radix_digits_to_decimal(base, &cleaned)?;
        decimal.parse().ok()
    } else {
        if !is_valid_decimal_float_stem(stem, suffix) {
            return None;
        }
        let cleaned = clean_digits(stem, &mut buf);
        cleaned.parse().ok()
    }
}

/// Decodes a Flick numeric token directly into IEEE 754 `f32` without double-rounding.
pub fn float32_value(text: &str) -> Option<f32> {
    let (stem, suffix) = split_number_suffix(text);
    let mut buf = [0_u8; CLEAN_STACK_BUF];
    if let Some((base, rest)) = radix(stem) {
        if suffix.is_some_and(NumSuffix::is_fractional) {
            return None;
        }
        let cleaned = clean_digits(rest, &mut buf);
        if !is_clean_radix_digits(&cleaned, base) {
            return None;
        }
        #[expect(
            clippy::cast_precision_loss,
            reason = "single rounding to binary32 matches IEEE 754 / Flick semantics"
        )]
        if let Ok(v) = u128::from_str_radix(&cleaned, base) {
            return Some(v as f32);
        }
        let decimal = radix_digits_to_decimal(base, &cleaned)?;
        decimal.parse().ok()
    } else {
        if !is_valid_decimal_float_stem(stem, suffix) {
            return None;
        }
        let cleaned = clean_digits(stem, &mut buf);
        cleaned.parse().ok()
    }
}

/// Decodes an integer numeric token (with any integer suffix stripped) into `i128`.
pub fn integer_value(text: &str) -> Option<i128> {
    let (stem, suffix) = split_number_suffix(text);
    if suffix.is_some_and(NumSuffix::is_fractional) {
        return None;
    }
    let mut buf = [0_u8; CLEAN_STACK_BUF];
    if let Some((base, rest)) = radix(stem) {
        let cleaned = clean_digits(rest, &mut buf);
        if !is_clean_radix_digits(&cleaned, base) {
            return None;
        }
        i128::from_str_radix(&cleaned, base).ok()
    } else {
        let cleaned = clean_digits(stem, &mut buf);
        if !is_clean_decimal_digits(&cleaned) {
            return None;
        }
        cleaned.parse().ok()
    }
}

/// Decodes an unsigned integer numeric token (with any integer suffix stripped) into `u128`.
pub fn unsigned_integer_value(text: &str) -> Option<u128> {
    let (stem, suffix) = split_number_suffix(text);
    if suffix.is_some_and(NumSuffix::is_fractional) {
        return None;
    }
    let mut buf = [0_u8; CLEAN_STACK_BUF];
    if let Some((base, rest)) = radix(stem) {
        let cleaned = clean_digits(rest, &mut buf);
        if !is_clean_radix_digits(&cleaned, base) {
            return None;
        }
        u128::from_str_radix(&cleaned, base).ok()
    } else {
        let cleaned = clean_digits(stem, &mut buf);
        if !is_clean_decimal_digits(&cleaned) {
            return None;
        }
        cleaned.parse().ok()
    }
}

/// Returns the digits of an integer or `BigInt` token with `_` and trailing `n` removed.
pub fn bigint_digits(text: &str) -> String {
    let text = text.strip_suffix('n').unwrap_or(text);
    if !text.as_bytes().contains(&b'_') {
        return text.to_owned();
    }
    let (sign, body) = match text.strip_prefix('-') {
        Some(rest) => ("-", rest),
        None => ("", text),
    };
    if let Some((base, rest)) = radix(body) {
        let prefix = match base {
            2 => "0b",
            8 => "0o",
            16 => "0x",
            _ => "",
        };
        let mut out = String::with_capacity(text.len());
        out.push_str(sign);
        out.push_str(prefix);
        for ch in rest.chars() {
            if ch != '_' {
                out.push(ch);
            }
        }
        return out;
    }
    // Preserve non-decimal characters untouched so malformed inputs like `0_x_1`
    // are not accidentally collapsed into valid radix prefixes.
    if !body.bytes().all(|b| b.is_ascii_digit() || b == b'_') {
        return text.to_owned();
    }
    let mut out = String::with_capacity(text.len());
    out.push_str(sign);
    for ch in body.chars() {
        if ch != '_' {
            out.push(ch);
        }
    }
    out
}

/// Decodes cleaned unsigned `BigInt` digits (as produced by [`bigint_digits`]) into `i128` if it fits.
pub fn bigint_digits_value(digits: &str) -> Option<i128> {
    match radix(digits) {
        Some((base, rest)) if is_clean_radix_digits(rest, base) => {
            i128::from_str_radix(rest, base).ok()
        }
        None if is_clean_decimal_digits(digits) => digits.parse().ok(),
        Some(_) | None => None,
    }
}

/// Decodes cleaned `BigInt` digits with an optional leading `-` (including `i128::MIN`) into `i128`.
pub fn bigint_signed_digits_value(digits: &str) -> Option<i128> {
    if let Some(rest) = digits.strip_prefix('-') {
        let mag = match radix(rest) {
            Some((base, body)) if is_clean_radix_digits(body, base) => {
                u128::from_str_radix(body, base).ok()?
            }
            None if is_clean_decimal_digits(rest) => rest.parse::<u128>().ok()?,
            Some(_) | None => return None,
        };
        if mag == i128::MIN.unsigned_abs() {
            Some(i128::MIN)
        } else {
            i128::try_from(mag).ok()?.checked_neg()
        }
    } else {
        bigint_digits_value(digits)
    }
}

/// Decodes a `BigInt` token (`...n`) into `i128` if it fits in 128 signed bits.
pub fn bigint_value(text: &str) -> Option<i128> {
    let rest = text.strip_suffix('n')?;
    let mut buf = [0_u8; CLEAN_STACK_BUF];
    if let Some((base, body)) = radix(rest) {
        let cleaned = clean_digits(body, &mut buf);
        if !is_clean_radix_digits(&cleaned, base) {
            return None;
        }
        i128::from_str_radix(&cleaned, base).ok()
    } else {
        let cleaned = clean_digits(rest, &mut buf);
        if !is_clean_decimal_digits(&cleaned) {
            return None;
        }
        cleaned.parse().ok()
    }
}

/// Converts cleaned unsigned `BigInt` digits (decimal, `0x`, `0o`, or `0b`) of
/// arbitrary bit width into a canonical base-10 string without leading zeros.
pub fn bigint_to_decimal(digits: &str) -> Option<String> {
    let (base, body) = match radix(digits) {
        Some((base, rest)) => (base, rest),
        None => (10, digits),
    };
    if body.is_empty() {
        return None;
    }
    if base == 10 {
        if !body.bytes().all(|b| b.is_ascii_digit()) {
            return None;
        }
        let trimmed = body.trim_start_matches('0');
        return Some(if trimmed.is_empty() {
            "0".to_owned()
        } else {
            trimmed.to_owned()
        });
    }

    radix_digits_to_decimal(base, body)
}

fn radix_digits_to_decimal(base: u32, body: &str) -> Option<String> {
    let mut limbs: Vec<u32> = Vec::new();
    let base_u64 = u64::from(base);
    for ch in body.chars() {
        let digit = ch.to_digit(base)?;
        let mut carry = u64::from(digit);
        for limb in &mut limbs {
            let val = u64::from(*limb) * base_u64 + carry;
            *limb = (val % LIMB_BASE) as u32;
            carry = val / LIMB_BASE;
        }
        while carry > 0 {
            limbs.push((carry % LIMB_BASE) as u32);
            carry /= LIMB_BASE;
        }
    }

    let Some((&most_sig, rest)) = limbs.split_last() else {
        return Some("0".to_owned());
    };
    let mut out = most_sig.to_string();
    for &limb in rest.iter().rev() {
        let _ = write!(out, "{limb:09}");
    }
    Some(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn scan_valid_numbers() {
        let s = scan_number("1_000_000", 0).expect("decimal with sep");
        assert_eq!(s.end, 9);
        assert_eq!(
            s.kind,
            NumberKind::Integer {
                radix: Radix::Decimal,
                suffix: None
            }
        );

        let hex = scan_number("0xFF_FFu32", 0).expect("hex with suffix");
        assert_eq!(
            hex.kind,
            NumberKind::Integer {
                radix: Radix::Hex,
                suffix: Some(NumSuffix::UInt32)
            }
        );

        let hex_f32 = scan_number("0x1f32", 0).expect("hex ending in f32 digits");
        assert_eq!(
            hex_f32.kind,
            NumberKind::Integer {
                radix: Radix::Hex,
                suffix: None
            }
        );

        let flt = scan_number("1.5e-3f32", 0).expect("f32 literal");
        assert_eq!(
            flt.kind,
            NumberKind::Float {
                suffix: Some(NumSuffix::Float32)
            }
        );

        let big = scan_number("0x1F_FFn", 0).expect("hex bigint");
        assert_eq!(big.kind, NumberKind::BigInt { radix: Radix::Hex });

        // Range syntax `5..10` must leave `..` untouched.
        let range = scan_number("5..10", 0).expect("number before range");
        assert_eq!(range.end, 1);
    }

    #[test]
    fn scan_rejects_invalid_numbers_and_recovers_kind() {
        for (bad, expected_slice, expected_kind) in [
            ("010", "010", NumberErrorKind::LeadingZero),
            ("1__0", "_", NumberErrorKind::InvalidSeparator),
            ("1_", "_", NumberErrorKind::InvalidSeparator),
            ("1._5", "1.", NumberErrorKind::TrailingDot),
            ("1.5n", "1.5n", NumberErrorKind::InvalidBigInt),
            ("1.5i32", "1.5i32", NumberErrorKind::InvalidIntSuffixOnFloat),
            ("1e3u8", "1e3u8", NumberErrorKind::InvalidIntSuffixOnFloat),
            ("0b10f32", "0b10f32", NumberErrorKind::NonDecimalFloat32),
            ("0o10f32", "0o10f32", NumberErrorKind::NonDecimalFloat32),
            ("1e", "1e", NumberErrorKind::MissingExponentDigits),
            ("0x", "0x", NumberErrorKind::MissingRadixDigits),
            ("5.", "5.", NumberErrorKind::TrailingDot),
            (".5", ".5", NumberErrorKind::LeadingDot),
            ("12abc", "abc", NumberErrorKind::InvalidSuffix),
            ("12i7", "i7", NumberErrorKind::InvalidSuffix),
            ("12f64", "f64", NumberErrorKind::InvalidSuffix),
            ("12u8x", "u8x", NumberErrorKind::InvalidSuffix),
            ("0_1", "0_1", NumberErrorKind::LeadingZero),
        ] {
            let err = scan_number(bad, 0).expect_err(bad);
            assert_eq!(err.kind, expected_kind, "{bad}");
            assert_eq!(&bad[err.start..err.end], expected_slice, "{bad}");
            assert_eq!(err.token_end, bad.len(), "{bad}");
        }

        // Malformed BigInts preserve NumberKind::BigInt even when an earlier error fired.
        for (bad_big, expected_kind) in [
            ("010n", NumberErrorKind::InvalidBigInt),
            ("0_1n", NumberErrorKind::InvalidBigInt),
            ("0xn", NumberErrorKind::MissingRadixDigits),
            ("1__0n", NumberErrorKind::InvalidSeparator),
            ("1.5n", NumberErrorKind::InvalidBigInt),
        ] {
            let mut errs = Vec::new();
            let scanned = scan_number_recover(bad_big, 0, |e| errs.push(e));
            assert_eq!(scanned.end, bad_big.len(), "{bad_big}");
            assert!(
                matches!(scanned.kind, NumberKind::BigInt { .. }),
                "{bad_big}: {:?}",
                scanned.kind
            );
            assert_eq!(errs.len(), 1, "{bad_big}");
            assert_eq!(errs[0].kind, expected_kind, "{bad_big}");
            assert_eq!(errs[0].number_kind, scanned.kind, "{bad_big}");
        }

        // Non-digit starts are rejected with MissingDigits.
        for non_num in ["", "e5", "n", "i32", "f32", "abc"] {
            let err = scan_number(non_num, 0).expect_err(non_num);
            assert_eq!(err.kind, NumberErrorKind::MissingDigits, "{non_num}");
            assert_eq!(err.start, 0, "{non_num}");
            assert_eq!(err.end, 0, "{non_num}");
        }

        // Decoders reject Rust-only non-Flick forms.
        for bad in [
            "NaN", "inf", "-inf", "+1", "-1", ".5", "0x+1", "0x-1", "0_x_1",
        ] {
            assert_eq!(number_value(bad), None, "number_value({bad})");
            assert_eq!(float32_value(bad), None, "float32_value({bad})");
        }
        for bad in ["0x+1", "0x-1", "0_x_1", "+42", "-42"] {
            assert_eq!(integer_value(bad), None, "integer_value({bad})");
            assert_eq!(
                unsigned_integer_value(bad),
                None,
                "unsigned_integer_value({bad})"
            );
            assert_eq!(bigint_digits_value(bad), None, "bigint_digits_value({bad})");
        }
        assert_eq!(bigint_signed_digits_value("-+42"), None);
        assert_eq!(bigint_signed_digits_value("-0x+1"), None);
        assert_eq!(bigint_value("+1n"), None);
        assert_eq!(bigint_value("0_x_1n"), None);

        // Leading dot with bad tail emits both inner error and LeadingDot in recover mode.
        let mut errs = Vec::new();
        let scanned = scan_number_recover(".5abc", 0, |e| errs.push(e));
        assert_eq!(scanned.end, 5);
        assert_eq!(scanned.kind, NumberKind::Float { suffix: None });
        assert_eq!(errs.len(), 2);
        assert_eq!(errs[0].kind, NumberErrorKind::InvalidSuffix);
        assert_eq!(&".5abc"[errs[0].start..errs[0].end], "abc");
        assert_eq!(errs[1].kind, NumberErrorKind::LeadingDot);
        assert_eq!(&".5abc"[errs[1].start..errs[1].end], ".5abc");

        // Fail-fast scan_number prioritizes LeadingDot for `.5abc`.
        let err = scan_number(".5abc", 0).expect_err("leading dot");
        assert_eq!(err.kind, NumberErrorKind::LeadingDot);
    }

    #[test]
    fn decode_numbers_and_large_bigints() {
        assert_eq!(number_value("1_000.5"), Some(1000.5));
        assert_eq!(
            number_value("0x20000000000001"),
            Some(9_007_199_254_740_992.0)
        );
        assert_eq!(integer_value("0xFF_u32"), Some(255));
        assert_eq!(bigint_value("0x1F_FFn"), Some(0x1fff));
        assert_eq!(
            bigint_to_decimal("0x100000000000000000000000000000000"),
            Some("340282366920938463463374607431768211456".to_owned()),
        );
        assert_eq!(bigint_to_decimal("0b0000"), Some("0".to_owned()));

        assert!(is_integer_literal("0xFF"));
        assert!(is_integer_literal("1_000"));
        assert!(is_integer_literal(
            "999999999999999999999999999999999999999999"
        ));
        assert!(!is_integer_literal("1.5"));
        assert!(!is_integer_literal("1e3"));
        assert!(!is_integer_literal("1f32"));
        assert!(!is_integer_literal("0b1e"));
        assert!(!is_integer_literal(""));

        assert_eq!(bigint_signed_digits_value("-42"), Some(-42));
        assert_eq!(bigint_signed_digits_value("-0xFF"), Some(-255));
        assert_eq!(
            bigint_signed_digits_value("-170141183460469231731687303715884105728"),
            Some(i128::MIN),
        );
        assert_eq!(
            bigint_signed_digits_value("170141183460469231731687303715884105728"),
            None,
        );

        // Malformed radix prefixes with underscores must NOT be collapsed into valid radix prefixes.
        for bad in ["0_x_1n", "0_b_101n", "0_o_77n"] {
            let digits = bigint_digits(bad);
            assert_eq!(bigint_to_decimal(&digits), None, "{bad} -> {digits}");
            assert_eq!(bigint_value(bad), None, "{bad}");
        }

        // `number_value` and `float32_value` reject invalid suffixes/stems and decode >2^128 radix ints.
        for bad in ["1.5i32", "0b10f32", "0o10f32", "1.", "1_._e_+_5", "0xFFi32"] {
            if bad != "0xFFi32" {
                assert_eq!(number_value(bad), None, "number_value({bad})");
                assert_eq!(float32_value(bad), None, "float32_value({bad})");
            }
        }
        assert_eq!(number_value("0xFFi32"), Some(255.0));
        let hex_pow128 = "0x1_0000_0000_0000_0000_0000_0000_0000_0000";
        assert_eq!(
            number_value(hex_pow128),
            Some(340_282_366_920_938_463_463_374_607_431_768_211_456.0)
        );
        // 2^128 overflows `f32::MAX` (rounding to IEEE 754 +inf), while 2^127 is exact in `f32`.
        assert_eq!(float32_value(hex_pow128), Some(f32::INFINITY));
        assert_eq!(
            float32_value("0x8000_0000_0000_0000_0000_0000_0000_0000"),
            Some(170_141_183_460_469_231_731_687_303_715_884_105_728.0_f32)
        );

        // `.05` reports only LeadingDot (not bogus LeadingZero); `.0xFF` does not scan as hex.
        let mut errs = Vec::new();
        let scanned = scan_number_recover(".05", 0, |e| errs.push(e));
        assert_eq!(scanned.end, 3);
        assert_eq!(errs.len(), 1);
        assert_eq!(errs[0].kind, NumberErrorKind::LeadingDot);

        let mut errs_hex = Vec::new();
        let scanned_hex = scan_number_recover(".0xFF", 0, |e| errs_hex.push(e));
        assert_eq!(scanned_hex.kind, NumberKind::Float { suffix: None });
        assert!(
            errs_hex
                .iter()
                .any(|e| e.kind == NumberErrorKind::LeadingDot)
        );
        assert!(
            errs_hex
                .iter()
                .any(|e| e.kind == NumberErrorKind::InvalidSuffix)
        );
        assert!(
            !errs_hex
                .iter()
                .any(|e| e.kind == NumberErrorKind::LeadingZero)
        );
    }
}
