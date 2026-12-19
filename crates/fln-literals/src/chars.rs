//! Flick-compatible character literal scanning, validation, decoding, and escaping.
//!
//! Character literals (`'a'`, `'\n'`, `'\''`, `'\u{1F642}'`) hold a single Unicode
//! scalar value and cannot cross line breaks. Loop labels such as `'outer` do not
//! close with `'` and therefore return `None` from [`char_literal_end`],
//! [`scan_char_recover`], and [`scan_char`].

use alloc::string::String;
use core::fmt;

use crate::strings::{EscapeHexCase, StringError, StringErrorKind, hex_nibble};

/// Finds the exclusive end byte offset of a Flick character literal opening at
/// `start`, or returns `None` if `src[start..]` does not form one.
///
/// Matches `'x'`, `'\n'`, `'\''`, and `'\u{...}'` on a single line. Labels
/// (`'outer`), empty quotes (`''`), multi-character bodies (`'ab'`), raw line
/// breaks, and multi-line `\u{...}` escapes return `None`.
#[inline]
pub fn char_literal_end(src: &str, start: usize) -> Option<usize> {
    if src.as_bytes().get(start) != Some(&b'\'') {
        return None;
    }
    let rest = &src[start + 1..];
    let mut chars = rest.char_indices();
    let (_, first) = chars.next()?;
    let body_end = match first {
        '\'' | '\n' | '\r' => return None,
        '\\' => match chars.next()? {
            (i, 'u') if rest[i + 1..].starts_with('{') => {
                let close = rest[i + 1..].find('}')?;
                if rest[i + 1..i + 1 + close].contains(['\n', '\r', '\'']) {
                    return None;
                }
                i + 1 + close + 1
            }
            (i, c) if c != '\n' && c != '\r' => i + c.len_utf8(),
            _ => return None,
        },
        c => c.len_utf8(),
    };
    rest[body_end..]
        .starts_with('\'')
        .then_some(start + 1 + body_end + 1)
}

/// Scans a Flick character literal starting at `start` with error recovery.
///
/// Returns `None` if `src[start..]` does not close as a character literal (for
/// example a loop label `'outer` or a multi-line `'\u{61\n}'`). Otherwise
/// validates any escape sequence without allocating, reports lexical errors via
/// `on_error` using byte offsets into `src`, and returns `Some(end)`.
#[inline]
pub fn scan_char_recover(
    src: &str,
    start: usize,
    mut on_error: impl FnMut(StringError),
) -> Option<usize> {
    let end = char_literal_end(src, start)?;
    let body_start = start + 1;
    let body_end = end - 1;
    let bytes = src.as_bytes();
    if bytes[body_start] != b'\\' {
        return Some(end);
    }
    let esc = bytes[body_start + 1];
    match esc {
        b'n' | b't' | b'r' | b'\\' | b'\'' | b'"' | b'0' => {}
        b'{' => {
            on_error(StringError {
                start: body_start,
                end: body_end,
                kind: StringErrorKind::InterpolationNotAllowed,
            });
        }
        b'u' => {
            validate_unicode_char_escape(bytes, body_start, body_end, &mut on_error);
        }
        _ => {
            on_error(StringError {
                start: body_start,
                end: body_end,
                kind: StringErrorKind::UnknownEscape,
            });
        }
    }
    Some(end)
}

/// Scans and validates a Flick character literal starting at `start`.
///
/// Returns `None` if `src[start..]` does not form a character literal (such as a
/// loop label `'outer`), `Some(Ok(end))` for a valid character literal, or
/// `Some(Err(err))` if the literal contains an invalid escape sequence.
#[inline]
pub fn scan_char(src: &str, start: usize) -> Option<Result<usize, StringError>> {
    let mut first_err = None;
    let end = scan_char_recover(src, start, |err| {
        first_err.get_or_insert(err);
    })?;
    Some(match first_err {
        Some(err) => Err(err),
        None => Ok(end),
    })
}

fn validate_unicode_char_escape(
    bytes: &[u8],
    body_start: usize,
    body_end: usize,
    on_error: &mut impl FnMut(StringError),
) {
    if bytes.get(body_start + 2) != Some(&b'{')
        || body_end < body_start + 4
        || bytes[body_end - 1] != b'}'
    {
        on_error(StringError {
            start: body_start,
            end: body_end,
            kind: StringErrorKind::InvalidUnicodeEscape,
        });
        return;
    }
    let hex = &bytes[body_start + 3..body_end - 1];
    if !(1..=6).contains(&hex.len()) {
        on_error(StringError {
            start: body_start,
            end: body_end,
            kind: StringErrorKind::InvalidUnicodeEscape,
        });
        return;
    }
    let mut value = 0_u32;
    for &b in hex {
        let Some(nibble) = hex_nibble(b) else {
            on_error(StringError {
                start: body_start,
                end: body_end,
                kind: StringErrorKind::InvalidUnicodeEscape,
            });
            return;
        };
        value = (value << 4) | nibble;
    }
    if char::from_u32(value).is_none() {
        on_error(StringError {
            start: body_start,
            end: body_end,
            kind: StringErrorKind::InvalidUnicodeScalar,
        });
    }
}

/// Decodes a complete Flick character literal token (`'a'`, `'"'`, `'\''`,
/// `'\n'`, `'\u{1F642}'`, etc.) into its Unicode scalar value without allocating.
///
/// Returns `None` if `raw_token` is malformed or contains an invalid escape.
#[inline]
pub fn decode_char(raw_token: &str) -> Option<char> {
    if char_literal_end(raw_token, 0) != Some(raw_token.len()) {
        return None;
    }
    let body = &raw_token[1..raw_token.len() - 1];
    let bytes = body.as_bytes();
    if bytes[0] != b'\\' {
        return body.chars().next();
    }
    match bytes[1] {
        b'n' => Some('\n'),
        b't' => Some('\t'),
        b'r' => Some('\r'),
        b'\\' => Some('\\'),
        b'\'' => Some('\''),
        b'"' => Some('"'),
        b'0' => Some('\0'),
        b'u' => {
            if bytes.get(2) != Some(&b'{') || bytes.len() < 5 || bytes[bytes.len() - 1] != b'}' {
                return None;
            }
            let hex = &bytes[3..bytes.len() - 1];
            if !(1..=6).contains(&hex.len()) {
                return None;
            }
            let mut value = 0_u32;
            for &b in hex {
                value = (value << 4) | hex_nibble(b)?;
            }
            char::from_u32(value)
        }
        _ => None,
    }
}

/// Writes `ch` escaped for a Flick character literal body (without surrounding
/// single quotes) using uppercase `\u{...}` hex digits.
pub fn write_escaped_char(ch: char, out: &mut impl fmt::Write) -> fmt::Result {
    write_escaped_char_with_case(ch, EscapeHexCase::Upper, out)
}

/// Writes `ch` escaped for a Flick character literal body (without surrounding
/// single quotes) using the chosen `\u{...}` hex case.
pub fn write_escaped_char_with_case(
    ch: char,
    hex_case: EscapeHexCase,
    out: &mut impl fmt::Write,
) -> fmt::Result {
    match ch {
        '\'' => out.write_str("\\'"),
        '\\' => out.write_str("\\\\"),
        '\n' => out.write_str("\\n"),
        '\r' => out.write_str("\\r"),
        '\t' => out.write_str("\\t"),
        '\0' => out.write_str("\\0"),
        c if c.is_control() => match hex_case {
            EscapeHexCase::Upper => write!(out, "\\u{{{:X}}}", u32::from(c)),
            EscapeHexCase::Lower => write!(out, "\\u{{{:x}}}", u32::from(c)),
        },
        c => out.write_char(c),
    }
}

/// Escapes `ch` for inclusion inside Flick single-quoted character literals
/// (without surrounding `'`).
pub fn escape_char(ch: char) -> String {
    let mut out = String::with_capacity(8);
    let _ = write_escaped_char(ch, &mut out);
    out
}

#[cfg(test)]
mod tests {
    use alloc::format;
    use alloc::vec::Vec;

    use super::*;

    #[test]
    fn char_boundaries_distinguish_chars_from_labels_and_multiline_escapes() {
        assert_eq!(char_literal_end("'a'", 0), Some(3));
        assert_eq!(char_literal_end("'🙂'", 0), Some(6));
        assert_eq!(char_literal_end("'\"'", 0), Some(3));
        assert_eq!(char_literal_end(r"'\''", 0), Some(4));
        assert_eq!(char_literal_end(r"'\u{1F642}'", 0), Some(11));

        // Labels, empty quotes, multi-char bodies, and newlines are not char literals.
        assert_eq!(char_literal_end("'outer", 0), None);
        assert_eq!(char_literal_end("'123", 0), None);
        assert_eq!(char_literal_end("''", 0), None);
        assert_eq!(char_literal_end("'ab'", 0), None);
        assert_eq!(char_literal_end("'\n'", 0), None);
        assert_eq!(char_literal_end("'\r'", 0), None);
        assert_eq!(char_literal_end("'\\\n'", 0), None);
        assert_eq!(char_literal_end("'\\\r'", 0), None);
        assert_eq!(char_literal_end("'\\u{61\n}'", 0), None);
        assert_eq!(char_literal_end("'\\u{61\r\n}'", 0), None);
        assert_eq!(char_literal_end(r"'\u{61' + '}'", 0), None);
        assert_eq!(char_literal_end(r"'\u{61'; let b = '}'", 0), None);
    }

    #[test]
    fn scan_char_reports_escape_errors_with_exact_spans() {
        assert_eq!(scan_char("'a'", 0), Some(Ok(3)));
        assert_eq!(scan_char("'\"'", 0), Some(Ok(3)));
        assert_eq!(scan_char(r"'\''", 0), Some(Ok(4)));
        assert_eq!(scan_char(r#"'\"'"#, 0), Some(Ok(4)));
        assert_eq!(scan_char(r"'\0'", 0), Some(Ok(4)));
        assert_eq!(scan_char(r"'\u{1F642}'", 0), Some(Ok(11)));
        assert_eq!(scan_char("'outer", 0), None);
        assert_eq!(scan_char("'\\u{61\n}'", 0), None);

        let src = r"'\u{D800}' '\u{110000}' '\q' '\u{}' '\u' '\u{1234567}' '\u{61g}' '\{'";
        let expected = [
            (r"\u{D800}", StringErrorKind::InvalidUnicodeScalar),
            (r"\u{110000}", StringErrorKind::InvalidUnicodeScalar),
            (r"\q", StringErrorKind::UnknownEscape),
            (r"\u{}", StringErrorKind::InvalidUnicodeEscape),
            (r"\u", StringErrorKind::InvalidUnicodeEscape),
            (r"\u{1234567}", StringErrorKind::InvalidUnicodeEscape),
            (r"\u{61g}", StringErrorKind::InvalidUnicodeEscape),
            (r"\{", StringErrorKind::InterpolationNotAllowed),
        ];
        let mut pos = 0_usize;
        let mut found = Vec::new();
        while pos < src.len() {
            if src.as_bytes()[pos] == b'\'' {
                let end = scan_char_recover(src, pos, |err| {
                    found.push((&src[err.start..err.end], err.kind));
                })
                .expect("char literal token");
                pos = end;
            } else {
                pos += 1;
            }
        }
        assert_eq!(found, expected);
    }

    #[test]
    fn decode_and_escape_char_round_trip() {
        assert_eq!(decode_char("'a'"), Some('a'));
        assert_eq!(decode_char("'🙂'"), Some('🙂'));
        assert_eq!(decode_char("'\"'"), Some('"'));
        assert_eq!(decode_char(r#"'\"'"#), Some('"'));
        assert_eq!(decode_char(r"'\''"), Some('\''));
        assert_eq!(decode_char(r"'\\'"), Some('\\'));
        assert_eq!(decode_char(r"'\n'"), Some('\n'));
        assert_eq!(decode_char(r"'\r'"), Some('\r'));
        assert_eq!(decode_char(r"'\t'"), Some('\t'));
        assert_eq!(decode_char(r"'\0'"), Some('\0'));
        assert_eq!(decode_char(r"'\u{1F642}'"), Some('🙂'));
        assert_eq!(decode_char(r"'\u{0}'"), Some('\0'));

        assert_eq!(decode_char("''"), None);
        assert_eq!(decode_char("'ab'"), None);
        assert_eq!(decode_char(r"'\q'"), None);
        assert_eq!(decode_char(r"'\u{}'"), None);
        assert_eq!(decode_char(r"'\u{D800}'"), None);
        assert_eq!(decode_char(r"'\u{110000}'"), None);
        assert_eq!(decode_char("'\\u{61\n}'"), None);

        let samples = [
            '\0',
            '\x07',
            '\t',
            '\n',
            '\r',
            '\x1b',
            ' ',
            '"',
            '\'',
            '\\',
            'a',
            '~',
            '\x7f',
            '\u{85}',
            'λ',
            'ё',
            '１',
            '🙂',
            '\u{10FFFF}',
        ];
        for ch in samples {
            let escaped = escape_char(ch);
            let token = format!("'{escaped}'");
            assert_eq!(decode_char(&token), Some(ch), "char {ch:?} -> {token}");
            assert_eq!(scan_char(&token, 0), Some(Ok(token.len())));
        }

        let mut lower = String::new();
        write_escaped_char_with_case('\x1b', EscapeHexCase::Lower, &mut lower).expect("write");
        assert_eq!(lower, r"\u{1b}");
    }
}
