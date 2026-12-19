//! Zero-dependency, `#![no_std]` (`alloc`) Flick-compatible literal scanners, decoders, and lexical helpers.
//!
//! `fln-literals` factors out the low-level lexical rules shared between FLN
//! (Flick Notation) and the Flick language itself:
//!
//! - **Numbers** ([`numbers`]): decimal, hexadecimal (`0x`), octal (`0o`), and
//!   binary (`0b`) integers, floating-point literals, `_` digit separators,
//!   typed suffixes (`i8`..`u64`, `f32`), `BigInt` (`n`), and error-recovering
//!   scanning for lossless lexers.
//! - **Strings** ([`strings`]): single-line `"..."` strings with Flick escapes
//!   and optional `\{...}` interpolation stop-points, raw strings `r#"..."#`,
//!   dedented multi-line `"""..."""` strings, error-recovering scanning, and
//!   source-offset-mapped decoding.
//! - **Characters** ([`chars`]): single-line `'x'` / `'\n'` / `'\u{...}'`
//!   character literal scanning, escape validation, decoding, and escaping.
//! - **Comments** ([`comments`]): `//` line comments, `///` doc comments, and
//!   nested `/* ... */` block comments.
//! - **Keywords & identifiers** ([`keywords`]): typed [`Keyword`] enum, sorted
//!   Flick reserved keyword table, numbered placeholder helpers (`_1`..`_255`),
//!   and identifier / constructor / module / record-field validators.

#![no_std]

extern crate alloc;
#[cfg(test)]
extern crate std;

pub mod chars;
pub mod comments;
pub mod keywords;
pub mod numbers;
pub mod strings;

pub use chars::{
    char_literal_end, decode_char, escape_char, scan_char, scan_char_recover, write_escaped_char,
    write_escaped_char_with_case,
};
pub use comments::{
    CommentError, CommentKind, scan_block_comment, scan_block_comment_recover, scan_line_comment,
};
pub use keywords::{
    Keyword, MAX_PLACEHOLDER_INDEX, RESERVED_KEYWORDS, is_con_start, is_ident_continue,
    is_ident_start, is_numbered_placeholder, is_record_label_keyword, is_reserved_keyword,
    is_valid_con, is_valid_ident, is_valid_module_name, is_valid_record_field, placeholder_digits,
    placeholder_index,
};
pub use numbers::{
    NumSuffix, NumberError, NumberErrorKind, NumberKind, Radix, ScannedNumber, bigint_digits,
    bigint_digits_value, bigint_signed_digits_value, bigint_to_decimal, bigint_value,
    float32_value, integer_value, is_integer_literal, number_value, radix, scan_number,
    scan_number_recover, split_number_suffix, unsigned_integer_value,
};
pub use strings::{
    DecodedStringMap, DecodedUnit, EscapeHexCase, InterpolationMode, StringError, StringErrorKind,
    StringScanOutcome, StringStyle, decode_string, decode_string_mapped, decode_string_part,
    escape_string, raw_string_hashes, scan_raw_string, scan_raw_string_recover, scan_string,
    scan_string_continuation, scan_string_continuation_recover, scan_string_recover, unescape_str,
    write_escaped_string, write_escaped_string_with_case,
};

const _: () = {
    const fn assert_send_sync<T: Send + Sync + 'static>() {}
    assert_send_sync::<CommentError>();
    assert_send_sync::<CommentKind>();
    assert_send_sync::<DecodedStringMap>();
    assert_send_sync::<DecodedUnit>();
    assert_send_sync::<EscapeHexCase>();
    assert_send_sync::<Keyword>();
    assert_send_sync::<NumSuffix>();
    assert_send_sync::<NumberError>();
    assert_send_sync::<NumberKind>();
    assert_send_sync::<Radix>();
    assert_send_sync::<ScannedNumber>();
    assert_send_sync::<InterpolationMode>();
    assert_send_sync::<StringError>();
    assert_send_sync::<StringScanOutcome>();
    assert_send_sync::<StringStyle>();
};
