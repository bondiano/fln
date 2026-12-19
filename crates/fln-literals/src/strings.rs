//! Flick-compatible string scanning, validation, dedenting, unescaping,
//! offset-mapped decoding, and escaping.

use alloc::borrow::ToOwned as _;
use alloc::string::String;
use alloc::vec::Vec;
use core::error::Error;
use core::fmt;

/// Lexical form of a Flick string literal.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum StringStyle {
    /// Standard single-line `"..."` string.
    Standard,
    /// Raw string `r"..."`, `r#"..."#`, etc.
    Raw {
        /// Number of `#` delimiters on each side.
        hashes: usize,
    },
    /// Multi-line dedented `"""..."""` string.
    Multiline,
}

/// Policy for `\{...}` interpolation holes while scanning single-line `"..."` strings.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum InterpolationMode {
    /// Report `\{` as [`StringErrorKind::InterpolationNotAllowed`] (used by pure data formats such as FLN).
    Reject,
    /// Stop right after `\{` and return [`StringScanOutcome::Hole`] (used by Flick's lexer).
    StopAtHole,
}

/// Outcome of scanning a Flick string literal or continuation segment.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum StringScanOutcome {
    /// The string terminated (or recovered at a line break / EOF) at exclusive byte offset `end`.
    Closed {
        /// Exclusive end byte offset within the source string.
        end: usize,
        /// Lexical style of the scanned string.
        style: StringStyle,
    },
    /// Scanning stopped right after an opening `\{` interpolation delimiter.
    Hole {
        /// Exclusive end byte offset immediately after `\{`.
        end: usize,
    },
}

/// Specific lexical error detected while scanning a string literal.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum StringErrorKind {
    /// Missing closing `"` or `"""`.
    Unterminated,
    /// Missing closing `"` followed by `hashes` `#` characters.
    UnterminatedRaw {
        /// Number of `#` delimiters required to close the raw string.
        hashes: usize,
    },
    /// Opening `"""` was not immediately followed by `\n` or `\r\n`.
    MultilineMissingNewline,
    /// `\{` appeared where string interpolation is forbidden.
    InterpolationNotAllowed,
    /// `\0` was immediately followed by an ASCII digit.
    NullEscapeFollowedByDigit,
    /// `\u` was not followed by `{` + 1..=6 hex digits + `}`.
    InvalidUnicodeEscape,
    /// Hex code point in `\u{...}` was a surrogate or exceeded `0x10FFFF`.
    InvalidUnicodeScalar,
    /// Unrecognized backslash escape sequence.
    UnknownEscape,
}

/// Lexical error returned by [`scan_string`], [`scan_raw_string`],
/// [`scan_string_continuation`], or emitted by their `*_recover` counterparts.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
#[must_use]
pub struct StringError {
    /// Start byte offset of the offending span.
    pub start: usize,
    /// Exclusive end byte offset of the offending span.
    pub end: usize,
    /// Classification of the string error.
    pub kind: StringErrorKind,
}

impl fmt::Display for StringError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self.kind {
            StringErrorKind::Unterminated => {
                f.write_str("unterminated string: missing closing `\"`")
            }
            StringErrorKind::UnterminatedRaw { hashes } => {
                write!(
                    f,
                    "unterminated raw string: missing `\"{}`",
                    "#".repeat(hashes)
                )
            }
            StringErrorKind::MultilineMissingNewline => {
                f.write_str("a multi-line string starts with `\"\"\"` followed by a line break")
            }
            StringErrorKind::InterpolationNotAllowed => {
                f.write_str("string interpolation `\\{...}` is not allowed here")
            }
            StringErrorKind::NullEscapeFollowedByDigit => {
                f.write_str("`\\0` cannot be followed by a digit; use `\\u{...}`")
            }
            StringErrorKind::InvalidUnicodeEscape => {
                f.write_str("expected `\\u{...}` with 1 to 6 hex digits")
            }
            StringErrorKind::InvalidUnicodeScalar => f.write_str(
                "`\\u{...}` must be a Unicode scalar value (no surrogates, at most 10FFFF)",
            ),
            StringErrorKind::UnknownEscape => f.write_str("unknown escape sequence"),
        }
    }
}

impl Error for StringError {}

/// Hexadecimal digit case used for `\u{...}` escapes in [`write_escaped_string_with_case`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum EscapeHexCase {
    /// Uppercase hexadecimal digits (e.g. `\u{1B}`).
    #[default]
    Upper,
    /// Lowercase hexadecimal digits (e.g. `\u{1b}`).
    Lower,
}

/// Mapping from a decoded UTF-8 byte range to the corresponding raw byte range
/// inside a Flick string literal token.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct DecodedUnit {
    /// Start byte offset inside [`DecodedStringMap::text`].
    pub decoded_start: usize,
    /// Exclusive end byte offset inside [`DecodedStringMap::text`].
    pub decoded_end: usize,
    /// Start byte offset relative to the start of the raw string token.
    pub raw_start: usize,
    /// Exclusive end byte offset relative to the start of the raw string token.
    pub raw_end: usize,
}

/// Decoded Flick string together with monotonic source-offset mappings.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DecodedStringMap {
    /// Decoded string value (identical to [`decode_string`]).
    pub text: String,
    /// Ordered non-overlapping units mapping decoded byte ranges back to raw token offsets.
    pub units: Vec<DecodedUnit>,
    /// Start byte offset of the string's raw body (after opening delimiter).
    pub content_start: usize,
    /// Exclusive end byte offset of the string's raw body (before closing delimiter).
    pub content_end: usize,
}

impl DecodedStringMap {
    /// Maps a byte range `[decoded_start, decoded_end)` within `self.text` back
    /// to a relative UTF-8 byte range `(raw_start, raw_end)` inside the original
    /// raw token.
    pub fn map_byte_range(&self, decoded_start: usize, decoded_end: usize) -> (usize, usize) {
        if self.units.is_empty() {
            return (self.content_start, self.content_end);
        }
        let dec_len = self.text.len();
        let ds = decoded_start.min(dec_len);
        let de = decoded_end.min(dec_len).max(ds);
        if ds >= dec_len {
            let last = self.units[self.units.len() - 1];
            return (last.raw_start, last.raw_end);
        }
        let first_idx = self
            .units
            .partition_point(|u| u.decoded_end <= ds)
            .min(self.units.len() - 1);
        let raw_start = self.units[first_idx].raw_start;
        let raw_end = if de <= ds {
            self.units[first_idx].raw_end
        } else {
            let last_idx = self
                .units
                .partition_point(|u| u.decoded_start < de)
                .saturating_sub(1)
                .max(first_idx);
            self.units[last_idx].raw_end
        };
        (raw_start, raw_end)
    }

    /// Maps a single byte offset within `self.text` back to a relative UTF-8
    /// byte range inside the original raw token.
    pub fn map_offset(&self, decoded_offset: usize) -> (usize, usize) {
        self.map_byte_range(decoded_offset, decoded_offset)
    }
}

/// If `src[start..]` begins a Flick raw string (`r"..."`, `r#"..."#`, ...),
/// returns the number of `#` delimiters.
#[inline]
pub fn raw_string_hashes(src: &str, start: usize) -> Option<usize> {
    let bytes = src.as_bytes();
    if bytes.get(start) != Some(&b'r') {
        return None;
    }
    let mut i = start + 1;
    let len = bytes.len();
    while i < len && bytes[i] == b'#' {
        i += 1;
    }
    (i < len && bytes[i] == b'"').then_some(i - (start + 1))
}

#[inline]
fn find_raw_string_close(src: &str, body_start: usize, hashes: usize) -> Option<usize> {
    let bytes = src.as_bytes();
    match hashes {
        0 => bytes[body_start..].iter().position(|&b| b == b'"'),
        1 => src[body_start..].find("\"#"),
        2 => src[body_start..].find("\"##"),
        _ => {
            let tail = &bytes[body_start..];
            let mut offset = 0_usize;
            while let Some(rel) = tail[offset..].iter().position(|&b| b == b'"') {
                let quote_pos = offset + rel;
                let after = quote_pos + 1;
                if tail.len() - after >= hashes
                    && tail[after..after + hashes].iter().all(|&b| b == b'#')
                {
                    return Some(quote_pos);
                }
                offset = after;
            }
            None
        }
    }
}

#[inline]
fn next_char_end(src: &str, start: usize) -> usize {
    src.get(start..)
        .and_then(|tail| tail.chars().next())
        .map_or_else(|| src.len().min(start), |ch| start + ch.len_utf8())
}

/// Scans a Flick raw string literal (`r"..."`, `r#"..."#`, ...) starting at
/// `start` with error recovery.
///
/// If unterminated, invokes `on_error` with [`StringErrorKind::UnterminatedRaw`]
/// spanning the opening `r#*"` delimiter and returns
/// [`StringScanOutcome::Closed`] with `end: src.len()`.
#[inline]
pub fn scan_raw_string_recover(
    src: &str,
    start: usize,
    mut on_error: impl FnMut(StringError),
) -> StringScanOutcome {
    let Some(hashes) = raw_string_hashes(src, start) else {
        let clamped_start = start.min(src.len());
        let end = next_char_end(src, clamped_start);
        on_error(StringError {
            start: clamped_start,
            end,
            kind: StringErrorKind::Unterminated,
        });
        return StringScanOutcome::Closed {
            end,
            style: StringStyle::Standard,
        };
    };
    let body_start = start + 2 + hashes;
    if let Some(rel) = find_raw_string_close(src, body_start, hashes) {
        StringScanOutcome::Closed {
            end: body_start + rel + 1 + hashes,
            style: StringStyle::Raw { hashes },
        }
    } else {
        on_error(StringError {
            start,
            end: body_start,
            kind: StringErrorKind::UnterminatedRaw { hashes },
        });
        StringScanOutcome::Closed {
            end: src.len(),
            style: StringStyle::Raw { hashes },
        }
    }
}

/// Scans a Flick raw string literal (`r"..."`, `r#"..."#`, ...) starting at `start`.
///
/// # Errors
///
/// Returns [`StringError`] with [`StringErrorKind::UnterminatedRaw`] if no
/// matching closing delimiter exists before end of input.
#[inline]
pub fn scan_raw_string(src: &str, start: usize) -> Result<StringScanOutcome, StringError> {
    let mut first_err = None;
    let outcome = scan_raw_string_recover(src, start, |err| {
        first_err.get_or_insert(err);
    });
    match first_err {
        Some(err) => Err(err),
        None => Ok(outcome),
    }
}

/// Scans a single-line `"..."` or multi-line `"""..."""` Flick string starting
/// at `start` with full error recovery.
///
/// Always advances through the entire string token (to its closing delimiter,
/// opening `\{` interpolation hole, newline for unterminated single-line
/// strings, or EOF), invoking `on_error` for every lexical error encountered.
#[inline]
pub fn scan_string_recover(
    src: &str,
    start: usize,
    mode: InterpolationMode,
    mut on_error: impl FnMut(StringError),
) -> StringScanOutcome {
    let bytes = src.as_bytes();
    if bytes.get(start) != Some(&b'"') {
        let clamped_start = start.min(src.len());
        let end = next_char_end(src, clamped_start);
        on_error(StringError {
            start: clamped_start,
            end,
            kind: StringErrorKind::Unterminated,
        });
        return StringScanOutcome::Closed {
            end,
            style: StringStyle::Standard,
        };
    }
    if bytes.get(start + 1) == Some(&b'"') && bytes.get(start + 2) == Some(&b'"') {
        let mut pos = start + 3;
        if bytes.get(pos) == Some(&b'\n') {
            pos += 1;
        } else if bytes.get(pos) == Some(&b'\r') && bytes.get(pos + 1) == Some(&b'\n') {
            pos += 2;
        } else {
            on_error(StringError {
                start,
                end: pos,
                kind: StringErrorKind::MultilineMissingNewline,
            });
        }
        return scan_multiline_body_recover(src, start, pos, &mut on_error);
    }
    scan_standard_body_recover(src, start, start + 1, mode, &mut on_error)
}

/// Scans a single-line `"..."` or multi-line `"""..."""` Flick string starting at `start`.
///
/// # Errors
///
/// Returns [`StringError`] if the literal is unterminated, omits the opening
/// line break after `"""`, contains an invalid escape, or contains `\{` where
/// interpolation is forbidden.
#[inline]
pub fn scan_string(
    src: &str,
    start: usize,
    mode: InterpolationMode,
) -> Result<StringScanOutcome, StringError> {
    let mut first_err = None;
    let outcome = scan_string_recover(src, start, mode, |err| {
        first_err.get_or_insert(err);
    });
    match first_err {
        Some(err) => Err(err),
        None => Ok(outcome),
    }
}

/// Scans the continuation of an interpolated string starting at the closing `}`
/// of a hole (`start` must point at `}`) with full error recovery.
#[inline]
pub fn scan_string_continuation_recover(
    src: &str,
    start: usize,
    mut on_error: impl FnMut(StringError),
) -> StringScanOutcome {
    if src.as_bytes().get(start) != Some(&b'}') {
        let clamped_start = start.min(src.len());
        let end = next_char_end(src, clamped_start);
        on_error(StringError {
            start: clamped_start,
            end,
            kind: StringErrorKind::Unterminated,
        });
        return StringScanOutcome::Closed {
            end,
            style: StringStyle::Standard,
        };
    }
    scan_standard_body_recover(
        src,
        start,
        start + 1,
        InterpolationMode::StopAtHole,
        &mut on_error,
    )
}

/// Scans the continuation of an interpolated string starting at the closing `}`
/// of a hole (`start` must point at `}`).
///
/// # Errors
///
/// Returns [`StringError`] if the string continuation is unterminated or has an
/// invalid escape sequence.
#[inline]
pub fn scan_string_continuation(src: &str, start: usize) -> Result<StringScanOutcome, StringError> {
    let mut first_err = None;
    let outcome = scan_string_continuation_recover(src, start, |err| {
        first_err.get_or_insert(err);
    });
    match first_err {
        Some(err) => Err(err),
        None => Ok(outcome),
    }
}

fn scan_standard_body_recover(
    src: &str,
    token_start: usize,
    mut pos: usize,
    mode: InterpolationMode,
    on_error: &mut impl FnMut(StringError),
) -> StringScanOutcome {
    let bytes = src.as_bytes();
    let len = bytes.len();
    loop {
        // UTF-8 multi-byte bytes (>= 0x80) never collide with ASCII delimiters,
        // so scanning raw bytes always stops on a valid UTF-8 boundary.
        while pos < len {
            let b = bytes[pos];
            if b == b'"' || b == b'\\' || b == b'\n' || b == b'\r' {
                break;
            }
            pos += 1;
        }
        if pos >= len {
            on_error(StringError {
                start: token_start,
                end: (token_start + 1).min(len),
                kind: StringErrorKind::Unterminated,
            });
            return StringScanOutcome::Closed {
                end: pos,
                style: StringStyle::Standard,
            };
        }
        match bytes[pos] {
            b'"' => {
                return StringScanOutcome::Closed {
                    end: pos + 1,
                    style: StringStyle::Standard,
                };
            }
            b'\n' | b'\r' => {
                on_error(StringError {
                    start: token_start,
                    end: (token_start + 1).min(len),
                    kind: StringErrorKind::Unterminated,
                });
                return StringScanOutcome::Closed {
                    end: pos,
                    style: StringStyle::Standard,
                };
            }
            _ => {
                // bytes[pos] == b'\\'
                if bytes.get(pos + 1) == Some(&b'{') {
                    pos += 2;
                    match mode {
                        InterpolationMode::StopAtHole => {
                            return StringScanOutcome::Hole { end: pos };
                        }
                        InterpolationMode::Reject => {
                            on_error(StringError {
                                start: pos - 2,
                                end: pos,
                                kind: StringErrorKind::InterpolationNotAllowed,
                            });
                        }
                    }
                } else {
                    pos = scan_escape_recover(src, pos, on_error);
                }
            }
        }
    }
}

fn scan_multiline_body_recover(
    src: &str,
    token_start: usize,
    mut pos: usize,
    on_error: &mut impl FnMut(StringError),
) -> StringScanOutcome {
    let bytes = src.as_bytes();
    let len = bytes.len();
    loop {
        while pos < len {
            let b = bytes[pos];
            if b == b'"' || b == b'\\' {
                break;
            }
            pos += 1;
        }
        if pos >= len {
            on_error(StringError {
                start: token_start,
                end: (token_start + 3).min(len),
                kind: StringErrorKind::Unterminated,
            });
            return StringScanOutcome::Closed {
                end: pos,
                style: StringStyle::Multiline,
            };
        }
        if bytes[pos] == b'"' {
            if pos + 2 < len && bytes[pos + 1] == b'"' && bytes[pos + 2] == b'"' {
                return StringScanOutcome::Closed {
                    end: pos + 3,
                    style: StringStyle::Multiline,
                };
            }
            pos += 1;
        } else if bytes.get(pos + 1) == Some(&b'{') {
            pos += 2;
            on_error(StringError {
                start: pos - 2,
                end: pos,
                kind: StringErrorKind::InterpolationNotAllowed,
            });
        } else {
            pos = scan_escape_recover(src, pos, on_error);
        }
    }
}

#[inline]
pub(crate) const fn hex_nibble(b: u8) -> Option<u32> {
    match b {
        b'0'..=b'9' => Some((b - b'0') as u32),
        b'a'..=b'f' => Some((b - b'a' + 10) as u32),
        b'A'..=b'F' => Some((b - b'A' + 10) as u32),
        _ => None,
    }
}

fn scan_escape_recover(src: &str, start: usize, on_error: &mut impl FnMut(StringError)) -> usize {
    let bytes = src.as_bytes();
    let mut pos = start + 1;
    let Some(&esc) = bytes.get(pos) else {
        on_error(StringError {
            start,
            end: pos,
            kind: StringErrorKind::UnknownEscape,
        });
        return pos;
    };
    match esc {
        b'n' | b't' | b'r' | b'\\' | b'"' => pos + 1,
        b'0' => {
            pos += 1;
            if bytes.get(pos).is_some_and(u8::is_ascii_digit) {
                on_error(StringError {
                    start,
                    end: pos,
                    kind: StringErrorKind::NullEscapeFollowedByDigit,
                });
            }
            pos
        }
        b'u' => {
            pos += 1;
            if bytes.get(pos) != Some(&b'{') {
                on_error(StringError {
                    start,
                    end: pos.max(start + 2).min(src.len()),
                    kind: StringErrorKind::InvalidUnicodeEscape,
                });
                return pos;
            }
            pos += 1;
            let hex_start = pos;
            let mut value = 0_u32;
            while let Some(&b) = bytes.get(pos) {
                let Some(nibble) = hex_nibble(b) else {
                    break;
                };
                if pos - hex_start < 6 {
                    value = (value << 4) | nibble;
                }
                pos += 1;
            }
            let digits = pos - hex_start;
            let closed = bytes.get(pos) == Some(&b'}');
            if closed {
                pos += 1;
            }
            if !closed || !(1..=6).contains(&digits) {
                on_error(StringError {
                    start,
                    end: pos.max(start + 2).min(src.len()),
                    kind: StringErrorKind::InvalidUnicodeEscape,
                });
                return pos;
            }
            if char::from_u32(value).is_none() {
                on_error(StringError {
                    start,
                    end: pos,
                    kind: StringErrorKind::InvalidUnicodeScalar,
                });
            }
            pos
        }
        b'\n' | b'\r' => {
            on_error(StringError {
                start,
                end: pos,
                kind: StringErrorKind::UnknownEscape,
            });
            pos
        }
        _ => {
            let step = if esc < 0x80 {
                1
            } else {
                src[pos..].chars().next().map_or(1, char::len_utf8)
            };
            pos += step;
            on_error(StringError {
                start,
                end: pos,
                kind: StringErrorKind::UnknownEscape,
            });
            pos
        }
    }
}

#[inline]
fn strip_raw_delimiters<'a>(raw_token: &'a str, rest: &str) -> (&'a str, usize, usize) {
    let bytes = rest.as_bytes();
    let mut hashes = 0_usize;
    while hashes < bytes.len() && bytes[hashes] == b'#' {
        hashes += 1;
    }
    let has_open_quote = bytes.get(hashes) == Some(&b'"');
    let open_len = 1 + hashes + usize::from(has_open_quote);
    let close_len = 1 + hashes;
    let raw_bytes = raw_token.as_bytes();
    let body_end = if raw_bytes.len() >= open_len + close_len
        && raw_bytes[raw_bytes.len() - close_len] == b'"'
        && raw_bytes[raw_bytes.len() - hashes..]
            .iter()
            .all(|&b| b == b'#')
    {
        raw_bytes.len() - close_len
    } else {
        raw_bytes.len()
    };
    (&raw_token[open_len..body_end], open_len, body_end)
}

#[inline]
fn has_odd_trailing_backslashes(bytes: &[u8]) -> bool {
    let mut count = 0_usize;
    let mut i = bytes.len();
    while i > 0 && bytes[i - 1] == b'\\' {
        count += 1;
        i -= 1;
    }
    count % 2 == 1
}

#[inline]
fn standard_body_bounds(raw_token: &str) -> (usize, usize) {
    let body_start = usize::from(raw_token.starts_with('"'));
    let body_end = if raw_token.len() > body_start
        && raw_token.ends_with('"')
        && !has_odd_trailing_backslashes(&raw_token.as_bytes()[body_start..raw_token.len() - 1])
    {
        raw_token.len() - 1
    } else {
        raw_token.len()
    };
    (body_start, body_end)
}

#[inline]
fn multiline_body_end(raw_token: &str) -> usize {
    if raw_token.len() >= 6
        && raw_token.ends_with("\"\"\"")
        && !has_odd_trailing_backslashes(&raw_token.as_bytes()[3..raw_token.len() - 3])
    {
        raw_token.len() - 3
    } else {
        raw_token.len()
    }
}

/// Decodes a complete Flick string token (`"..."`, `r#"..."#`, or `"""..."""`)
/// into its runtime `String` value.
///
/// Line breaks inside raw and multi-line strings are normalized from `\r\n` to `\n`.
/// Multi-line strings drop the opening line break, drop a whitespace-only closing
/// line, remove the common space indentation of non-blank lines (including the
/// closing line), and decode escapes afterwards so `\u{20}` counts as content.
#[inline]
pub fn decode_string(raw_token: &str) -> String {
    if let Some(rest) = raw_token.strip_prefix('r') {
        let (body, _, _) = strip_raw_delimiters(raw_token, rest);
        return if body.as_bytes().contains(&b'\r') {
            body.replace("\r\n", "\n")
        } else {
            body.to_owned()
        };
    }
    if raw_token.starts_with("\"\"\"") {
        let body_end = multiline_body_end(raw_token);
        let body = &raw_token[3..body_end];
        let dedented = if body.as_bytes().contains(&b'\r') {
            dedent(&body.replace("\r\n", "\n"))
        } else {
            dedent(body)
        };
        return if dedented.as_bytes().contains(&b'\\') {
            unescape_str(&dedented)
        } else {
            dedented
        };
    }
    let (body_start, body_end) = standard_body_bounds(raw_token);
    unescape_str(&raw_token[body_start..body_end])
}

/// Decodes a Flick string token while recording exact mappings between decoded
/// byte offsets and raw token byte offsets.
///
/// Mirrors [`decode_string`] across `"..."`, `r#"..."#`, and `"""..."""`
/// literals, enabling diagnostics against decoded embedded code (such as inline
/// foreign blocks) to point at exact source spans.
pub fn decode_string_mapped(raw_token: &str) -> DecodedStringMap {
    if let Some(rest) = raw_token.strip_prefix('r') {
        return decode_raw_mapped(raw_token, rest);
    }
    if raw_token.starts_with("\"\"\"") {
        return decode_multiline_mapped(raw_token);
    }
    let (body_start, body_end) = standard_body_bounds(raw_token);
    let body = &raw_token[body_start..body_end];
    let mut text = String::with_capacity(body.len());
    let mut units = Vec::with_capacity(body.len());
    push_unescaped_mapped(body, body_start, &mut text, &mut units);
    DecodedStringMap {
        text,
        units,
        content_start: body_start,
        content_end: body_end,
    }
}

fn decode_raw_mapped(raw_token: &str, rest: &str) -> DecodedStringMap {
    let (body, open_len, body_end) = strip_raw_delimiters(raw_token, rest);
    let mut text = String::with_capacity(body.len());
    let mut units = Vec::with_capacity(body.len());
    let bytes = body.as_bytes();
    let mut i = 0_usize;
    while i < bytes.len() {
        let dec_start = text.len();
        let b = bytes[i];
        if b == b'\r' && bytes.get(i + 1) == Some(&b'\n') {
            text.push('\n');
            units.push(DecodedUnit {
                decoded_start: dec_start,
                decoded_end: dec_start + 1,
                raw_start: open_len + i,
                raw_end: open_len + i + 2,
            });
            i += 2;
        } else if b < 0x80 {
            text.push(b as char);
            units.push(DecodedUnit {
                decoded_start: dec_start,
                decoded_end: dec_start + 1,
                raw_start: open_len + i,
                raw_end: open_len + i + 1,
            });
            i += 1;
        } else {
            let ch = body[i..].chars().next().expect("valid UTF-8");
            let len = ch.len_utf8();
            text.push(ch);
            units.push(DecodedUnit {
                decoded_start: dec_start,
                decoded_end: dec_start + len,
                raw_start: open_len + i,
                raw_end: open_len + i + len,
            });
            i += len;
        }
    }
    DecodedStringMap {
        text,
        units,
        content_start: open_len,
        content_end: body_end,
    }
}

fn decode_multiline_mapped(raw_token: &str) -> DecodedStringMap {
    let mut body_start = 3_usize;
    let body_end = multiline_body_end(raw_token);
    let mut body = &raw_token[body_start..body_end];
    if let Some(rest) = body.strip_prefix("\r\n") {
        body_start += 2;
        body = rest;
    } else if let Some(rest) = body.strip_prefix('\n') {
        body_start += 1;
        body = rest;
    }
    let mut text = String::with_capacity(body.len());
    let mut units = Vec::with_capacity(body.len());
    let mut lines = split_raw_lines(body, body_start);
    let is_blank = |s: &str| s.bytes().all(|b| b == b' ');
    let indent_of = |s: &str| s.bytes().take_while(|&b| b == b' ').count();
    let closing = match lines.last() {
        Some(last) if is_blank(last.text) => {
            let width = last.text.len();
            lines.pop();
            Some(width)
        }
        _ => None,
    };
    let indent = lines
        .iter()
        .filter(|l| !is_blank(l.text))
        .map(|l| indent_of(l.text))
        .chain(closing)
        .min()
        .unwrap_or(0);
    for (idx, line) in lines.iter().enumerate() {
        if idx > 0 {
            let prev = &lines[idx - 1];
            let dec_start = text.len();
            text.push('\n');
            units.push(DecodedUnit {
                decoded_start: dec_start,
                decoded_end: text.len(),
                raw_start: prev.sep_start,
                raw_end: prev.sep_end,
            });
        }
        if !is_blank(line.text) {
            let trimmed = &line.text[indent..];
            push_unescaped_mapped(trimmed, line.raw_start + indent, &mut text, &mut units);
        }
    }
    DecodedStringMap {
        text,
        units,
        content_start: body_start,
        content_end: body_end,
    }
}

struct RawLine<'a> {
    text: &'a str,
    raw_start: usize,
    sep_start: usize,
    sep_end: usize,
}

fn split_raw_lines(body: &str, base: usize) -> Vec<RawLine<'_>> {
    let bytes = body.as_bytes();
    let mut lines = Vec::new();
    let mut line_start = 0_usize;
    let mut i = 0_usize;
    while i < bytes.len() {
        if bytes[i] == b'\r' && bytes.get(i + 1) == Some(&b'\n') {
            lines.push(RawLine {
                text: &body[line_start..i],
                raw_start: base + line_start,
                sep_start: base + i,
                sep_end: base + i + 2,
            });
            i += 2;
            line_start = i;
        } else if bytes[i] == b'\n' {
            lines.push(RawLine {
                text: &body[line_start..i],
                raw_start: base + line_start,
                sep_start: base + i,
                sep_end: base + i + 1,
            });
            i += 1;
            line_start = i;
        } else {
            i += 1;
        }
    }
    lines.push(RawLine {
        text: &body[line_start..],
        raw_start: base + line_start,
        sep_start: base + body.len(),
        sep_end: base + body.len(),
    });
    lines
}

fn push_unescaped_mapped(body: &str, base: usize, out: &mut String, units: &mut Vec<DecodedUnit>) {
    let bytes = body.as_bytes();
    let mut i = 0_usize;
    while i < bytes.len() {
        let b = bytes[i];
        let dec_start = out.len();
        if b != b'\\' {
            if b < 0x80 {
                out.push(b as char);
                units.push(DecodedUnit {
                    decoded_start: dec_start,
                    decoded_end: dec_start + 1,
                    raw_start: base + i,
                    raw_end: base + i + 1,
                });
                i += 1;
            } else {
                let ch = body[i..].chars().next().expect("valid UTF-8");
                let len = ch.len_utf8();
                out.push(ch);
                units.push(DecodedUnit {
                    decoded_start: dec_start,
                    decoded_end: dec_start + len,
                    raw_start: base + i,
                    raw_end: base + i + len,
                });
                i += len;
            }
            continue;
        }
        let esc_start = i;
        i += 1;
        let Some(&next_byte) = bytes.get(i) else {
            out.push('\\');
            units.push(DecodedUnit {
                decoded_start: dec_start,
                decoded_end: out.len(),
                raw_start: base + esc_start,
                raw_end: base + i,
            });
            break;
        };
        match next_byte {
            b'n' => {
                i += 1;
                out.push('\n');
            }
            b't' => {
                i += 1;
                out.push('\t');
            }
            b'r' => {
                i += 1;
                out.push('\r');
            }
            b'0' => {
                i += 1;
                out.push('\0');
            }
            b'u' => {
                i += 1;
                let rest = &body[i..];
                if let Some((hex_len, c)) = parse_unicode_escape_body(rest) {
                    i += hex_len + 2;
                    out.push(c);
                } else {
                    out.push_str("\\u");
                }
            }
            b'\n' | b'\r' => {
                out.push('\\');
            }
            b if b < 0x80 => {
                i += 1;
                out.push(b as char);
            }
            _ => {
                let other = body[i..].chars().next().expect("valid UTF-8");
                i += other.len_utf8();
                out.push(other);
            }
        }
        units.push(DecodedUnit {
            decoded_start: dec_start,
            decoded_end: out.len(),
            raw_start: base + esc_start,
            raw_end: base + i,
        });
    }
}

/// Parses `{H..H}` after `\u` enforcing 1..=6 ASCII hex digits (no `+` sign).
#[inline]
fn parse_unicode_escape_body(rest: &str) -> Option<(usize, char)> {
    let inner = rest.strip_prefix('{')?;
    let (hex, _) = inner.split_once('}')?;
    if !(1..=6).contains(&hex.len()) {
        return None;
    }
    let mut value = 0_u32;
    for &b in hex.as_bytes() {
        value = (value << 4) | hex_nibble(b)?;
    }
    char::from_u32(value).map(|ch| (hex.len(), ch))
}

/// Decodes Flick escape sequences inside an already-unquoted string body.
#[inline]
pub fn unescape_str(body: &str) -> String {
    let bytes = body.as_bytes();
    let Some(first_slash) = bytes.iter().position(|&b| b == b'\\') else {
        return body.to_owned();
    };
    let mut out = String::with_capacity(body.len());
    out.push_str(&body[..first_slash]);
    let mut i = first_slash;
    while i < bytes.len() {
        // i points at '\\'
        i += 1;
        let Some(&esc) = bytes.get(i) else {
            out.push('\\');
            break;
        };
        match esc {
            b'n' => {
                out.push('\n');
                i += 1;
            }
            b't' => {
                out.push('\t');
                i += 1;
            }
            b'r' => {
                out.push('\r');
                i += 1;
            }
            b'0' => {
                out.push('\0');
                i += 1;
            }
            b'u' => {
                i += 1;
                let rest = &body[i..];
                match parse_unicode_escape_body(rest) {
                    Some((hex_len, ch)) => {
                        out.push(ch);
                        i += hex_len + 2;
                    }
                    None => out.push_str("\\u"),
                }
            }
            b'\n' | b'\r' => {
                out.push('\\');
            }
            b if b < 0x80 => {
                out.push(b as char);
                i += 1;
            }
            _ => {
                let ch = body[i..].chars().next().expect("valid UTF-8");
                out.push(ch);
                i += ch.len_utf8();
            }
        }
        let chunk_start = i;
        if let Some(rel) = bytes[chunk_start..].iter().position(|&b| b == b'\\') {
            out.push_str(&body[chunk_start..chunk_start + rel]);
            i = chunk_start + rel;
        } else {
            out.push_str(&body[chunk_start..]);
            break;
        }
    }
    out
}

/// Decodes a Flick string interpolation segment token (`"a\{`, `}a\{`, or `}a"`).
#[inline]
pub fn decode_string_part(segment_token: &str) -> String {
    let body = segment_token
        .strip_prefix('"')
        .or_else(|| segment_token.strip_prefix('}'))
        .unwrap_or(segment_token);
    let body = body
        .strip_suffix("\\{")
        .or_else(|| body.strip_suffix('"'))
        .unwrap_or(body);
    unescape_str(body)
}

fn dedent(body: &str) -> String {
    let body = body.strip_prefix('\n').unwrap_or(body);
    let mut lines: Vec<&str> = body.split('\n').collect();
    let is_blank = |line: &str| line.bytes().all(|b| b == b' ');
    let indent_of = |line: &str| line.bytes().take_while(|&b| b == b' ').count();
    let closing = match lines.last() {
        Some(last) if is_blank(last) => {
            let width = last.len();
            lines.pop();
            Some(width)
        }
        _ => None,
    };
    let indent = lines
        .iter()
        .filter(|line| !is_blank(line))
        .map(|line| indent_of(line))
        .chain(closing)
        .min()
        .unwrap_or(0);
    let mut out = String::with_capacity(body.len());
    for (idx, line) in lines.iter().enumerate() {
        if idx > 0 {
            out.push('\n');
        }
        if !is_blank(line) {
            out.push_str(&line[indent..]);
        }
    }
    out
}

/// Writes Flick-safe escaped contents of `input` (without surrounding quotes)
/// into `out` using uppercase hexadecimal digits for `\u{...}` escapes.
#[inline]
pub fn write_escaped_string(input: &str, out: &mut impl fmt::Write) -> fmt::Result {
    write_escaped_string_with_case(input, EscapeHexCase::Upper, out)
}

/// Writes Flick-safe escaped contents of `input` (without surrounding quotes)
/// into `out` using the specified [`EscapeHexCase`] for `\u{...}` escapes.
pub fn write_escaped_string_with_case(
    input: &str,
    hex_case: EscapeHexCase,
    out: &mut impl fmt::Write,
) -> fmt::Result {
    let bytes = input.as_bytes();
    let len = bytes.len();
    let mut chunk_start = 0_usize;
    let mut i = 0_usize;
    while i < len {
        let b = bytes[i];
        // Printable ASCII except '"' and '\\' needs no escaping; non-ASCII
        // UTF-8 only has control characters in U+0080..=U+009F (0xC2, 0x80..=0x9F).
        let is_c1_control = b == 0xC2
            && bytes
                .get(i + 1)
                .is_some_and(|&n| (0x80..=0x9F).contains(&n));
        if b >= 0x20 && b != b'"' && b != b'\\' && b != 0x7F && !is_c1_control {
            i += 1;
            continue;
        }
        if chunk_start < i {
            out.write_str(&input[chunk_start..i])?;
        }
        match b {
            b'\\' => {
                out.write_str("\\\\")?;
                i += 1;
            }
            b'"' => {
                out.write_str("\\\"")?;
                i += 1;
            }
            b'\n' => {
                out.write_str("\\n")?;
                i += 1;
            }
            b'\r' => {
                out.write_str("\\r")?;
                i += 1;
            }
            b'\t' => {
                out.write_str("\\t")?;
                i += 1;
            }
            b'\0' => {
                if bytes.get(i + 1).is_some_and(u8::is_ascii_digit) {
                    out.write_str("\\u{0}")?;
                } else {
                    out.write_str("\\0")?;
                }
                i += 1;
            }
            0xC2 => {
                // C1 control character U+0080..=U+009F (encoded as 0xC2, 0x80..=0x9F).
                let code = u32::from(bytes[i + 1]);
                match hex_case {
                    EscapeHexCase::Upper => write!(out, "\\u{{{code:X}}}")?,
                    EscapeHexCase::Lower => write!(out, "\\u{{{code:x}}}")?,
                }
                i += 2;
            }
            _ => {
                // Remaining C0 controls and 0x7F (DEL).
                match hex_case {
                    EscapeHexCase::Upper => write!(out, "\\u{{{b:X}}}")?,
                    EscapeHexCase::Lower => write!(out, "\\u{{{b:x}}}")?,
                }
                i += 1;
            }
        }
        chunk_start = i;
    }
    if chunk_start < len {
        out.write_str(&input[chunk_start..len])?;
    }
    Ok(())
}

/// Escapes `input` for emission inside a single-line Flick `"..."` string literal.
///
/// Guarantees round-trip validity under Flick's lexical rules, including
/// emitting `\u{0}` when a NUL byte is immediately followed by an ASCII digit.
pub fn escape_string(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    let _ = write_escaped_string(input, &mut out);
    out
}

#[cfg(test)]
mod tests {
    use alloc::format;
    use alloc::vec;

    use super::*;

    #[test]
    fn decode_matches_flick_rules() {
        assert_eq!(
            decode_string(r#""a\n\t\"\\\0\u{1F600}""#),
            "a\n\t\"\\\0\u{1F600}"
        );
        assert_eq!(decode_string(r#"r"C:\temp""#), "C:\\temp");
        assert_eq!(decode_string("r#\"say \"hi\"\"#"), "say \"hi\"");
        let multi = "\"\"\"\n    first\n      second\n\n    \\u{20}third\n    \"\"\"";
        assert_eq!(decode_string(multi), "first\n  second\n\n third");
        let closing_left = "\"\"\"\r\n    a\r\n  \"\"\"";
        assert_eq!(decode_string(closing_left), "  a");
        let content_last = "\"\"\"\n  a\n  b\"\"\"";
        assert_eq!(decode_string(content_last), "a\nb");
    }

    #[test]
    fn scan_handles_escapes_and_interpolation_modes() {
        let raw = r#""hi \{name}""#;
        assert_eq!(
            scan_string(raw, 0, InterpolationMode::Reject)
                .expect_err("reject interpolation")
                .kind,
            StringErrorKind::InterpolationNotAllowed,
        );
        assert_eq!(
            scan_string(raw, 0, InterpolationMode::StopAtHole),
            Ok(StringScanOutcome::Hole { end: 6 }),
        );
        let null_err =
            scan_string(r#""\05""#, 0, InterpolationMode::Reject).expect_err("null before digit");
        assert_eq!(null_err.kind, StringErrorKind::NullEscapeFollowedByDigit);
        assert_eq!(&r#""\05""#[null_err.start..null_err.end], r"\0");

        let surr_err =
            scan_string(r#""\u{D800}""#, 0, InterpolationMode::Reject).expect_err("surrogate");
        assert_eq!(surr_err.kind, StringErrorKind::InvalidUnicodeScalar);
        assert_eq!(&r#""\u{D800}""#[surr_err.start..surr_err.end], r"\u{D800}");
    }

    #[test]
    fn scan_recover_matches_flick_lexer_recovery() {
        // Multiple bad escapes inside a single string produce one closed token and all errors.
        let bad_multi = r#""a\q\u{D800}\u{}\01""#;
        let mut errs = Vec::new();
        let outcome = scan_string_recover(bad_multi, 0, InterpolationMode::StopAtHole, |e| {
            errs.push(e);
        });
        assert_eq!(
            outcome,
            StringScanOutcome::Closed {
                end: bad_multi.len(),
                style: StringStyle::Standard,
            }
        );
        let spans: Vec<&str> = errs.iter().map(|e| &bad_multi[e.start..e.end]).collect();
        assert_eq!(spans, vec![r"\q", r"\u{D800}", r"\u{}", r"\0"]);

        // Bad escape before an interpolation hole still yields Hole.
        let bad_hole = r#""a\q\{x}""#;
        let mut errs = Vec::new();
        let outcome = scan_string_recover(bad_hole, 0, InterpolationMode::StopAtHole, |e| {
            errs.push(e);
        });
        assert_eq!(outcome, StringScanOutcome::Hole { end: 6 });
        assert_eq!(errs.len(), 1);
        assert_eq!(&bad_hole[errs[0].start..errs[0].end], r"\q");

        // Multiline string missing opening newline still scans to closing `"""`.
        let ml_no_nl = "\"\"\"x\"\"\"";
        let mut errs = Vec::new();
        let outcome = scan_string_recover(ml_no_nl, 0, InterpolationMode::StopAtHole, |e| {
            errs.push(e);
        });
        assert_eq!(
            outcome,
            StringScanOutcome::Closed {
                end: ml_no_nl.len(),
                style: StringStyle::Multiline,
            }
        );
        assert_eq!(errs.len(), 1);
        assert_eq!(errs[0].kind, StringErrorKind::MultilineMissingNewline);
        assert_eq!(&ml_no_nl[errs[0].start..errs[0].end], "\"\"\"");

        // Multiline string with `\{` reports interpolation error and still closes at `"""`.
        let ml_interp = "\"\"\"\n\\{x}\n\"\"\"";
        let mut errs = Vec::new();
        let outcome = scan_string_recover(ml_interp, 0, InterpolationMode::StopAtHole, |e| {
            errs.push(e);
        });
        assert_eq!(
            outcome,
            StringScanOutcome::Closed {
                end: ml_interp.len(),
                style: StringStyle::Multiline,
            }
        );
        assert_eq!(errs.len(), 1);
        assert_eq!(errs[0].kind, StringErrorKind::InterpolationNotAllowed);
        assert_eq!(&ml_interp[errs[0].start..errs[0].end], r"\{");

        // Unterminated single-line string stops before `\n`.
        let unterminated = "\"abc\nx";
        let mut errs = Vec::new();
        let outcome = scan_string_recover(unterminated, 0, InterpolationMode::StopAtHole, |e| {
            errs.push(e);
        });
        assert_eq!(
            outcome,
            StringScanOutcome::Closed {
                end: 4,
                style: StringStyle::Standard,
            }
        );
        assert_eq!(errs.len(), 1);
        assert_eq!(&unterminated[errs[0].start..errs[0].end], "\"");

        // Trailing backslash before newline reports both unknown escape and unterminated string.
        let slash_nl = "\"a\\\n";
        let mut errs = Vec::new();
        let outcome = scan_string_recover(slash_nl, 0, InterpolationMode::StopAtHole, |e| {
            errs.push(e);
        });
        assert_eq!(
            outcome,
            StringScanOutcome::Closed {
                end: 3,
                style: StringStyle::Standard,
            }
        );
        assert_eq!(errs.len(), 2);
        assert_eq!(errs[0].kind, StringErrorKind::UnknownEscape);
        assert_eq!(errs[1].kind, StringErrorKind::Unterminated);

        // Unterminated raw string consumes to EOF and spans opening `r#"`.
        let bad_raw = "r#\"abc\"";
        let mut errs = Vec::new();
        let outcome = scan_raw_string_recover(bad_raw, 0, |e| errs.push(e));
        assert_eq!(
            outcome,
            StringScanOutcome::Closed {
                end: bad_raw.len(),
                style: StringStyle::Raw { hashes: 1 },
            }
        );
        assert_eq!(errs.len(), 1);
        assert_eq!(&bad_raw[errs[0].start..errs[0].end], "r#\"");
    }

    #[test]
    fn decode_mapped_and_parts() {
        let plain = r#""(x) => \"hi\"\n + @bad""#;
        let mapped = decode_string_mapped(plain);
        assert_eq!(mapped.text, decode_string(plain));
        let bad_off = mapped.text.find("@bad").expect("marker");
        let (s, e) = mapped.map_byte_range(bad_off, bad_off + 4);
        assert_eq!(&plain[s..e], "@bad");

        let raw = "r#\"a\r\n  bad\"#";
        let mapped = decode_string_mapped(raw);
        assert_eq!(mapped.text, "a\n  bad");
        assert_eq!(mapped.text, decode_string(raw));
        let bad_off = mapped.text.find("bad").expect("marker");
        let (s, e) = mapped.map_byte_range(bad_off, bad_off + 3);
        assert_eq!(&raw[s..e], "bad");

        let ml = "\"\"\"\r\n    a\r\n    \u{1F600} + ?\r\n  \"\"\"";
        let mapped = decode_string_mapped(ml);
        assert_eq!(mapped.text, "  a\n  \u{1F600} + ?");
        assert_eq!(mapped.text, decode_string(ml));
        let q_off = mapped.text.find('?').expect("marker");
        let (s, e) = mapped.map_byte_range(q_off, q_off + 1);
        assert_eq!(&ml[s..e], "?");

        let esc = r#""\u{1F600} + ""#;
        let mapped = decode_string_mapped(esc);
        assert_eq!(mapped.text, "\u{1F600} + ");
        let (s, e) = mapped.map_byte_range(0, "\u{1F600}".len());
        assert_eq!(&esc[s..e], r"\u{1F600}");

        assert_eq!(decode_string_part(r#""a\n\{"#), "a\n");
        assert_eq!(decode_string_part(r"}b\t\{"), "b\t");
        assert_eq!(decode_string_part(r#"}c""#), "c");
        assert_eq!(unescape_str(r"x\u{41}y"), "xAy");
    }

    #[test]
    fn escape_string_handles_null_before_digit_and_hex_case() {
        let s = "\x005\0a\x1b";
        let escaped = escape_string(s);
        assert_eq!(escaped, "\\u{0}5\\0a\\u{1B}");
        let lit = format!("\"{escaped}\"");
        assert!(scan_string(&lit, 0, InterpolationMode::Reject).is_ok());
        assert_eq!(decode_string(&lit), s);

        let mut lower = String::new();
        write_escaped_string_with_case(s, EscapeHexCase::Lower, &mut lower).expect("write");
        assert_eq!(lower, "\\u{0}5\\0a\\u{1b}");

        // Verify byte-scanning escaper matches char-by-char C0/DEL/C1 control rules.
        let mut all_controls = String::new();
        for code in 0_u32..=0x0300 {
            if let Some(ch) = char::from_u32(code) {
                all_controls.push(ch);
            }
        }
        all_controls.push_str("\u{1F600}\u{0080}\u{009F}\u{00A0}");
        let escaped_all = escape_string(&all_controls);
        let lit_all = format!("\"{escaped_all}\"");
        assert!(scan_string(&lit_all, 0, InterpolationMode::Reject).is_ok());
        assert_eq!(decode_string(&lit_all), all_controls);
        assert!(escaped_all.contains("\\u{7F}"));
        assert!(escaped_all.contains("\\u{80}"));
        assert!(escaped_all.contains("\\u{9F}"));
        assert!(!escaped_all.contains("\\u{A0}"));
    }

    #[test]
    fn fuzz_regressions_utf8_boundaries_and_mapped_parity() {
        let non_ascii = "ȧ'";
        for outcome in [
            scan_string_recover(non_ascii, 0, InterpolationMode::Reject, |err| {
                assert!(non_ascii.is_char_boundary(err.end));
            }),
            scan_raw_string_recover(non_ascii, 0, |err| {
                assert!(non_ascii.is_char_boundary(err.end));
            }),
            scan_string_continuation_recover(non_ascii, 0, |err| {
                assert!(non_ascii.is_char_boundary(err.end));
            }),
        ] {
            let StringScanOutcome::Closed { end, .. } = outcome else {
                panic!("expected closed outcome");
            };
            assert!(non_ascii.is_char_boundary(end));
            assert_eq!(&non_ascii[..end], "ȧ");
        }

        let dangling_slash_ml = "\"\"\"\nfoo\\\nbar\n\"\"\"";
        assert_eq!(
            decode_string_mapped(dangling_slash_ml).text,
            decode_string(dangling_slash_ml),
        );

        // Invalid unicode escapes (`+` sign, >6 hex digits) must not decode as scalars.
        for bad in [r#""\u{+41}""#, r#""\u{0000041}""#] {
            assert_eq!(decode_string(bad), decode_string_mapped(bad).text, "{bad}");
            assert_ne!(decode_string(bad), "A", "{bad}");
        }

        // Unterminated strings ending in escaped quotes keep their literal quotes.
        let unterminated_escaped = "\"a\\\"";
        assert_eq!(decode_string(unterminated_escaped), "a\"");
        assert_eq!(
            decode_string_mapped(unterminated_escaped).text,
            decode_string(unterminated_escaped)
        );
        let closed_escaped_backslash = "\"a\\\\\"";
        assert_eq!(decode_string(closed_escaped_backslash), "a\\");
        let unterminated_ml = "\"\"\"\nfoo\\\"\"\"";
        assert_eq!(
            decode_string_mapped(unterminated_ml).text,
            decode_string(unterminated_ml)
        );
        assert!(decode_string(unterminated_ml).ends_with("\"\"\""));

        // `\` followed by `\r\n` keeps error spans inside the token and matches `\n` decoding.
        let crlf_esc = "\"\\\r\n\"";
        let mut errs = Vec::new();
        let StringScanOutcome::Closed { end, .. } =
            scan_string_recover(crlf_esc, 0, InterpolationMode::Reject, |e| errs.push(e))
        else {
            panic!("expected closed");
        };
        for err in &errs {
            assert!(err.start <= err.end, "{err:?}");
            assert!(err.end <= end, "error span exceeded token end: {err:?}");
            assert!(crlf_esc.is_char_boundary(err.start));
            assert!(crlf_esc.is_char_boundary(err.end));
        }
        assert_eq!(unescape_str("a\\\rb"), "a\\\rb");
        assert_eq!(
            decode_string_mapped("\"a\\\rb\"").text,
            decode_string("\"a\\\rb\"")
        );

        // Out-of-bounds start offsets must never produce inverted `start > end` spans.
        let mut oob_errs = Vec::new();
        let _ = scan_string_recover("abc", 100, InterpolationMode::Reject, |e| oob_errs.push(e));
        let _ = scan_raw_string_recover("abc", 100, |e| oob_errs.push(e));
        let _ = scan_string_continuation_recover("abc", 100, |e| oob_errs.push(e));
        for err in &oob_errs {
            assert!(err.start <= err.end, "inverted OOB span: {err:?}");
        }
    }
}
