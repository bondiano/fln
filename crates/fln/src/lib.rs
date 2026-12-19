//! FLN (Flick Notation): a strict data subset of Flick with parsing,
//! formatting, typed encoding/decoding, compile-time literals, derive macros,
//! and recursion schemes.
//!
//! # Overview
//!
//! - **Literals and lexical helpers** ([`literals`]): zero-dependency Flick
//!   number, string, character, comment, placeholder, and keyword scanners and
//!   decoders (`fln-literals`).
//! - **AST, spanned AST, parser, and formatter**: [`Value`], [`SpannedValue`],
//!   [`Span`], [`Spanned`], [`Constructor`], [`BigInt`], [`Float`],
//!   [`ParseLimits`], [`parse_text`], [`parse_spanned`],
//!   [`parse_spanned_recover`], [`Parser`], [`render_text`], [`pretty_text`],
//!   [`try_render_text`], [`format_text`], [`collect_comments`], and [`Doc`].
//! - **Typed codecs** ([`codec`], [`spanned_codec`]): [`ToFln`], [`FromFln`],
//!   [`FromSpannedFln`], [`RecordDecoder`], [`SpannedRecordDecoder`],
//!   [`encode_text`], [`encode_pretty`], [`decode_text`], [`decode_spanned`],
//!   [`from_fln`], [`from_spanned_fln`], and `Result`-based combinators.
//! - **Compile-time literals and derives** (`qq`, `macros` feature): `fln!`,
//!   `fln_list!`, `fln_tuple!`, `fln_record!`, `from_fln!`, plus
//!   `#[derive(ToFln, FromFln, FromSpannedFln)]`.
//! - **Recursion schemes** ([`functor`]): [`functor::ValueF`],
//!   [`functor::project`], [`functor::embed`], [`functor::cata`],
//!   [`functor::para`], [`functor::ana`], and [`functor::hylo`].
//!
//! # Cargo features
//!
//! All features are additive (`macros`, `uuid`, and `chrono` are enabled by
//! default; `serde` is opt-in):
//!
//! - `macros`: re-exports compile-time FLN literal macros under `fln::qq` and
//!   derive macros (`ToFln`, `FromFln`, `FromSpannedFln`) at the crate root.
//! - `uuid`: implements [`ToFln`], [`FromFln`], and [`FromSpannedFln`] for
//!   `uuid::Uuid` (`Uuid "..."`).
//! - `chrono`: implements [`ToFln`], [`FromFln`], and [`FromSpannedFln`] for
//!   `chrono::DateTime<chrono::Utc>` (`Instant "..."`).
//! - `serde` *(off by default)*: adds the `fln::serde` module for serializing
//!   and deserializing `serde::Serialize` / `serde::Deserialize` types
//!   (including [`Spanned<T>`] fields and map keys via `from_spanned_str`).
//!
//! # Examples
//!
//! ```
//! use fln::{Value, decode_text, encode_text, parse_text, render_text};
//!
//! let ast = parse_text("example.fln", "App.Point (-10) 20")?;
//! assert_eq!(render_text(&ast), "App.Point (-10) 20");
//! assert_eq!(
//!     ast,
//!     Value::qualified_constructor(["App"], "Point", [Value::Int(-10), Value::Int(20)]),
//! );
//!
//! let encoded = encode_text(&(true, Some(42_i64)));
//! assert_eq!(encoded, "(true, Some 42)");
//! let decoded: (bool, Option<i64>) = decode_text("example.fln", &encoded)?;
//! assert_eq!(decoded, (true, Some(42)));
//! # Ok::<(), fln::Error>(())
//! ```

pub mod codec;
pub mod error;
pub mod functor;
#[cfg(feature = "serde")]
pub mod serde;
pub mod spanned_codec;

/// Re-exported Flick-compatible literal scanners, decoders, and keyword rules (`fln-literals`).
pub mod literals {
    pub use fln_literals::{
        CommentError, CommentKind, DecodedStringMap, DecodedUnit, EscapeHexCase, InterpolationMode,
        Keyword, MAX_PLACEHOLDER_INDEX, NumSuffix, NumberError, NumberErrorKind, NumberKind,
        RESERVED_KEYWORDS, Radix, ScannedNumber, StringError, StringErrorKind, StringScanOutcome,
        StringStyle, bigint_digits, bigint_digits_value, bigint_signed_digits_value,
        bigint_to_decimal, bigint_value, char_literal_end, decode_char, decode_string,
        decode_string_mapped, decode_string_part, escape_char, escape_string, float32_value,
        integer_value, is_con_start, is_ident_continue, is_ident_start, is_integer_literal,
        is_numbered_placeholder, is_record_label_keyword, is_reserved_keyword, is_valid_con,
        is_valid_ident, is_valid_module_name, is_valid_record_field, number_value,
        placeholder_digits, placeholder_index, radix, raw_string_hashes, scan_block_comment,
        scan_block_comment_recover, scan_char, scan_char_recover, scan_line_comment, scan_number,
        scan_number_recover, scan_raw_string, scan_raw_string_recover, scan_string,
        scan_string_continuation, scan_string_continuation_recover, scan_string_recover,
        split_number_suffix, unescape_str, unsigned_integer_value, write_escaped_char,
        write_escaped_char_with_case, write_escaped_string, write_escaped_string_with_case,
    };
}

/// Compile-time FLN literal macros.
///
/// Each macro parses its string literal at compile time and expands directly
/// into AST constructors without runtime parsing.
///
/// # Examples
///
/// ```
/// use fln::qq::{fln, fln_list, fln_record, fln_tuple, from_fln};
/// use fln::{Value, render_text};
///
/// let tagged = fln!("App.Flag true");
/// assert_eq!(tagged, Value::qualified_constructor(["App"], "Flag", [Value::Bool(true)]));
///
/// assert_eq!(render_text(&fln_list!("1, 2, 3")), "[1, 2, 3]");
/// assert_eq!(render_text(&fln_tuple!("true, 42")), "(true, 42)");
/// assert_eq!(render_text(&fln_record!(r#"host = "localhost"; port = 8080"#)), r#"{ host = "localhost"; port = 8080 }"#);
///
/// let pair = from_fln!((bool, i64), "(true, 42)")?;
/// assert_eq!(pair, (true, 42));
/// # Ok::<(), fln::DecodeError>(())
/// ```
///
/// Syntax errors in FLN literals are rejected at compile time:
///
/// ```compile_fail
/// let _ = fln::qq::fln!("[1, 2");
/// ```
#[cfg(feature = "macros")]
pub mod qq {
    pub use fln_macros::{fln, fln_list, fln_record, fln_tuple, from_fln};
}

pub use codec::{
    FlattenFromFln, FlattenToFln, FromF64, FromFln, RecordDecoder, ToFln, arg_get, decode_text,
    decode_text_all, decode_text_all_with_limits, decode_text_with_limits, encode_pretty,
    encode_pretty_with_options, encode_text, field_get, field_get_opt, field_get_with, from_fln,
    from_fln_all, list_get, try_encode_pretty, try_encode_text, tuple_get, unexpected,
    with_any_constructor, with_bigint, with_bool, with_char, with_constructor, with_float,
    with_fractional, with_int, with_integral, with_list, with_qualified_constructor, with_record,
    with_record_exact, with_string, with_tuple, with_unit,
};
pub use error::{DecodeError, DecodeErrors, DecodeResult, Error, Errors, PathSegment, alt};
pub use fln_ast::{
    BigInt, BigIntError, Comment, Constructor, DEFAULT_LINE_WIDTH, Doc, FLICK_LINE_WIDTH, FlnList,
    FlnRecord, FlnTuple, Float, LayoutOptions, LineCol, LineIndex, NonFiniteFloatError, NumSuffix,
    PageWidth, ParseError, ParseLimits, ParseOutput, Parser, RenderError, RenderMode, Span,
    Spanned, SpannedConstructor, SpannedField, SpannedValue, SpannedValueKind, StringStyle, Value,
    collect_comments, contains_comments, format_text, format_text_with_limits,
    format_text_with_options, mk_list, mk_record, mk_tuple, parse_spanned, parse_spanned_recover,
    parse_spanned_recover_with_limits, parse_spanned_with_limits, parse_text,
    parse_text_with_limits, pretty_spanned_text, pretty_spanned_text_with_options,
    pretty_spanned_value, pretty_spanned_with_header, pretty_text, pretty_text_with_options,
    pretty_value, pretty_with_header, render_diagnostic, render_diagnostic_with_index,
    render_spanned_text, render_text, try_pretty_spanned_text, try_pretty_spanned_with_header,
    try_pretty_text, try_pretty_with_header, try_render_spanned_text, try_render_text,
    validate_renderable, validate_spanned_renderable,
};
/// Derives [`ToFln`] for structs and enums.
///
/// Invalid `#[fln(...)]` attribute combinations fail compilation:
///
/// ```compile_fail
/// #[derive(fln::ToFln)]
/// #[fln(module = "App")]
/// struct MissingConstructor {
///     x: i32,
/// }
/// ```
///
/// ```compile_fail
/// #[derive(fln::ToFln)]
/// #[fln(transparent)]
/// struct TwoFields {
///     a: i32,
///     b: i32,
/// }
/// ```
///
/// ```compile_fail
/// #[derive(fln::ToFln)]
/// #[fln(transparent)]
/// enum TransparentEnum {
///     A(i32),
/// }
/// ```
#[cfg(feature = "macros")]
pub use fln_macros::ToFln;

/// Derives [`FromFln`] for structs and enums (including [`FromFln::parse_fln_all`]).
///
/// ```compile_fail
/// #[derive(fln::FromFln)]
/// struct BadSkipRename {
///     #[fln(skip, rename = "x")]
///     a: i32,
/// }
/// ```
///
/// ```compile_fail
/// #[derive(fln::FromFln)]
/// struct DuplicateAlias {
///     #[fln(alias = "b")]
///     a: i32,
///     b: i32,
/// }
/// ```
#[cfg(feature = "macros")]
pub use fln_macros::FromFln;

/// Derives [`FromSpannedFln`] for structs and enums (including [`FromSpannedFln::parse_spanned_fln_all`]).
#[cfg(feature = "macros")]
pub use fln_macros::FromSpannedFln;
pub use spanned_codec::{
    FlattenFromSpannedFln, FromSpannedFln, SpannedRecordDecoder, decode_spanned,
    decode_spanned_all, decode_spanned_all_with_limits, decode_spanned_with_limits,
    from_spanned_fln, from_spanned_fln_all, from_unspanned, from_unspanned_all, spanned_arg_get,
    with_spanned_any_constructor, with_spanned_char, with_spanned_constructor, with_spanned_list,
    with_spanned_qualified_constructor, with_spanned_record, with_spanned_record_exact,
    with_spanned_tuple,
};

const _: () = {
    const fn assert_send_sync<T: Send + Sync + 'static>() {}
    assert_send_sync::<DecodeError>();
    assert_send_sync::<DecodeErrors>();
    assert_send_sync::<Error>();
    assert_send_sync::<Errors>();
    assert_send_sync::<PathSegment>();
    assert_send_sync::<functor::ValueF<()>>();
    assert_send_sync::<functor::SpannedValueF<()>>();
    assert_send_sync::<functor::SpannedValueKindF<()>>();
    assert_send_sync::<functor::SpannedFieldF<()>>();
    #[cfg(feature = "serde")]
    assert_send_sync::<serde::SerdeError>();
};
