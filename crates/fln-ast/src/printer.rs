//! Wadler-Lindig pretty printer for FLN ASTs.
//!
//! Emits canonical Flick-compatible syntax: single-line collections use `, `
//! (lists/tuples) and `; ` (records); multi-line collections break cleanly
//! with 2-space indentation and Flick layout rules; trailing container
//! arguments hug constructor heads (`App.Config { ... }`); negative numbers
//! and non-nullary constructor applications are automatically parenthesized
//! when emitted as constructor arguments.

use alloc::borrow::ToOwned as _;
use alloc::boxed::Box;
#[cfg(not(feature = "std"))]
use alloc::collections::BTreeSet;
use alloc::format;
use alloc::string::{String, ToString};
use alloc::vec;
use alloc::vec::Vec;
use core::error::Error;
use core::fmt;
use core::mem;
#[cfg(feature = "std")]
use std::collections::HashSet;

use fln_literals::{
    InterpolationMode, NumSuffix, NumberKind, StringScanOutcome, StringStyle, decode_char,
    decode_string, escape_char, escape_string, float32_value, is_valid_con, is_valid_record_field,
    number_value, scan_char, scan_number, scan_raw_string, scan_string, unsigned_integer_value,
};

use crate::bigint::BigInt;
use crate::float::Float;
use crate::parser::fits_int_suffix;
use crate::spanned::{SpannedConstructor, SpannedValue, SpannedValueKind};
use crate::value::{Constructor, Value};

/// Default target line width used by [`pretty_text`].
pub const DEFAULT_LINE_WIDTH: usize = 80;

/// Target line width used by Flick's canonical formatter (`flick fmt`).
pub const FLICK_LINE_WIDTH: usize = 100;

pub(crate) const INDENT_WIDTH: usize = 2;

/// Strictness mode for fallible rendering via [`try_render_text`],
/// [`try_pretty_text`], [`try_render_spanned_text`], and
/// [`try_pretty_spanned_text`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum RenderMode {
    /// Standard FLN data rendering: rejects non-finite floats (`NaN`, `inf`,
    /// `-inf`), invalid record field names, duplicate record fields (on
    /// [`SpannedValue`]), and invalid constructor names or module segments.
    #[default]
    Fln,
    /// Strict Flick expression rendering: additionally rejects `Value::Int` values
    /// outside Flick's fixed-width integer bounds (`i64::MIN..=u64::MAX`), which
    /// require `Value::BigInt` (`n` suffix) in Flick.
    StrictFlick,
}

/// Error returned by fallible FLN rendering when a [`Value`] or [`SpannedValue`]
/// cannot be emitted as valid Flick/FLN source text.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
#[must_use]
#[non_exhaustive]
pub enum RenderError {
    /// A `Value::Float` contained `NaN`, `+inf`, or `-inf`.
    NonFiniteFloat,
    /// Under [`RenderMode::StrictFlick`], a `Value::Int` fell outside `i64::MIN..=u64::MAX`.
    IntOutOfFlickRange(i128),
    /// A record field name is not a valid FLN/Flick record label (for example a
    /// reserved keyword, numbered placeholder `_1`, or non-identifier string).
    InvalidRecordField(String),
    /// A [`SpannedValue`] record contained two fields with the same name.
    DuplicateRecordField(String),
    /// A constructor name or module path segment is not a valid uppercase
    /// FLN/Flick constructor identifier.
    InvalidConstructorName(String),
    /// A tuple had zero elements (empty tuples must be represented as `Value::Unit`).
    EmptyTuple,
    /// A spanned numeric literal carried an incompatible or out-of-range Flick type suffix.
    InvalidNumberSuffix {
        /// Stringified numeric value.
        value: String,
        /// Incompatible or out-of-range numeric suffix.
        suffix: NumSuffix,
    },
    /// A spanned literal carried a preserved raw source token that is invalid or
    /// inconsistent with its decoded value.
    InvalidRawLiteral(String),
}

impl fmt::Display for RenderError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::NonFiniteFloat => {
                f.write_str("cannot render non-finite float (`NaN`/`inf`) as FLN/Flick literal")
            }
            Self::IntOutOfFlickRange(n) => write!(
                f,
                "integer {n} exceeds Flick fixed-width integer bounds (`i64::MIN..=u64::MAX`); use `BigInt`"
            ),
            Self::InvalidRecordField(name) => write!(
                f,
                "record field `{name}` is not a valid FLN/Flick record label"
            ),
            Self::DuplicateRecordField(name) => {
                write!(f, "duplicate record field `{name}`")
            }
            Self::InvalidConstructorName(name) => write!(
                f,
                "constructor segment `{name}` is not a valid FLN/Flick uppercase identifier"
            ),
            Self::EmptyTuple => {
                f.write_str("cannot render empty tuple as FLN/Flick literal; use `Value::Unit`")
            }
            Self::InvalidNumberSuffix { value, suffix } => write!(
                f,
                "literal `{value}` is not valid for numeric suffix `{}`",
                suffix.as_str()
            ),
            Self::InvalidRawLiteral(raw) => write!(
                f,
                "preserved raw literal {raw:?} is invalid or does not match its AST value"
            ),
        }
    }
}

impl Error for RenderError {}

/// Target page width configuration for [`LayoutOptions`].
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum PageWidth {
    /// Wrap lines to stay within `line_width` columns and `ribbon_fraction` (in `0.0..=1.0`).
    AvailablePerLine {
        /// Maximum target columns per line.
        line_width: usize,
        /// Fraction of `line_width` available for non-indentation content.
        ribbon_fraction: f64,
    },
    /// Never break lines; lay everything out on a single line.
    Unbounded,
}

/// Layout options controlling [`pretty_text_with_options`].
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct LayoutOptions {
    /// Page width policy.
    pub page_width: PageWidth,
}

impl LayoutOptions {
    /// Returns layout options matching Flick's canonical formatter (`100` columns).
    pub const fn flick() -> Self {
        Self {
            page_width: PageWidth::AvailablePerLine {
                line_width: FLICK_LINE_WIDTH,
                ribbon_fraction: 1.0,
            },
        }
    }
}

impl Default for LayoutOptions {
    fn default() -> Self {
        Self {
            page_width: PageWidth::AvailablePerLine {
                line_width: DEFAULT_LINE_WIDTH,
                ribbon_fraction: 1.0,
            },
        }
    }
}

/// A Wadler-Lindig pretty-printing document node.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Doc {
    /// Empty document.
    Empty,
    /// Literal text containing no newlines.
    Text(String),
    /// A soft break: renders as a single space when flat, or newline + indent when broken.
    Line,
    /// A mandatory line break that always emits a newline at the current indentation.
    HardLine,
    /// A flexible break: renders `flat` when flat, or `broken` + newline + indent when broken.
    Break {
        /// Text emitted in flat mode.
        flat: &'static str,
        /// Text emitted before the newline in break mode.
        broken: &'static str,
    },
    /// Sequence of child documents.
    Concat(Vec<Doc>),
    /// Increases the indentation level for nested line breaks by a fixed number of spaces.
    Nest(usize, Box<Doc>),
    /// Increases indentation by a fixed number of spaces only when the enclosing group breaks.
    NestIfBroken(usize, Box<Doc>),
    /// Indents nested line breaks by the current output column.
    Align(Box<Doc>),
    /// Renders flat if the whole group fits on the current line; otherwise breaks its lines.
    Group(Box<Doc>),
    /// Lets an enclosing [`Doc::Group`] stop measuring at the first break inside `inner`,
    /// enabling opening delimiters to hug constructor heads (`App.Config {`).
    NextBreakFits(Box<Doc>),
    /// Disables any nested [`Doc::NextBreakFits`] for outer groups measuring `inner`
    /// so enclosing collections measure the child document in full.
    DisableNextBreakFits(Box<Doc>),
}

impl Doc {
    /// Constructs a text leaf.
    pub fn text(s: impl Into<String>) -> Self {
        let s = s.into();
        if s.is_empty() {
            Self::Empty
        } else {
            Self::Text(s)
        }
    }

    /// Constructs a mandatory line break.
    pub const fn hard_line() -> Self {
        Self::HardLine
    }

    /// Constructs a flexible break emitting `flat` on one line or `broken` before a newline.
    pub const fn line_or(flat: &'static str, broken: &'static str) -> Self {
        Self::Break { flat, broken }
    }

    /// Concatenates documents into a sequence.
    pub fn concat(parts: Vec<Self>) -> Self {
        if parts.is_empty() {
            Self::Empty
        } else {
            Self::Concat(parts)
        }
    }

    /// Increases indentation inside `inner` by `indent` spaces.
    pub fn nest(indent: usize, inner: Self) -> Self {
        Self::Nest(indent, Box::new(inner))
    }

    /// Increases indentation inside `inner` by `indent` spaces only when the enclosing group breaks.
    pub fn nest_if_broken(indent: usize, inner: Self) -> Self {
        Self::NestIfBroken(indent, Box::new(inner))
    }

    /// Wraps a document so its line breaks align to the column where it begins.
    pub fn align(inner: Self) -> Self {
        Self::Align(Box::new(inner))
    }

    /// Marks a document as a flat-or-broken layout group.
    pub fn group(inner: Self) -> Self {
        Self::Group(Box::new(inner))
    }

    /// Allows an enclosing group's fit check to stop at the first break inside `inner`.
    pub fn next_break_fits(inner: Self) -> Self {
        Self::NextBreakFits(Box::new(inner))
    }

    /// Disables nested [`Doc::NextBreakFits`] markers when outer groups measure `inner`.
    pub fn disable_next_break_fits(inner: Self) -> Self {
        Self::DisableNextBreakFits(Box::new(inner))
    }

    /// Writes this document according to `options` into `out` with lazy indentation
    /// (blank lines carry no trailing spaces).
    pub fn write_pretty(&self, options: LayoutOptions, out: &mut impl fmt::Write) -> fmt::Result {
        layout_pretty(self, options, out)
    }

    /// Renders this document according to `options`.
    pub fn render(&self, options: LayoutOptions) -> String {
        let mut out = String::new();
        let _ = self.write_pretty(options, &mut out);
        out
    }
}

impl Drop for Doc {
    fn drop(&mut self) {
        if matches!(
            self,
            Self::Empty | Self::Text(_) | Self::Line | Self::HardLine | Self::Break { .. }
        ) {
            return;
        }
        let mut stack = Vec::new();
        push_doc_children(self, &mut stack);
        while let Some(mut node) = stack.pop() {
            push_doc_children(&mut node, &mut stack);
        }
    }
}

fn push_doc_children(doc: &mut Doc, stack: &mut Vec<Doc>) {
    match doc {
        Doc::Concat(parts) => stack.extend(mem::take(parts)),
        Doc::Nest(_, inner)
        | Doc::NestIfBroken(_, inner)
        | Doc::Align(inner)
        | Doc::Group(inner)
        | Doc::NextBreakFits(inner)
        | Doc::DisableNextBreakFits(inner) => {
            stack.push(mem::replace(inner.as_mut(), Doc::Empty));
        }
        Doc::Empty | Doc::Text(_) | Doc::Line | Doc::HardLine | Doc::Break { .. } => {}
    }
}

/// Validates that `value` can be rendered cleanly under `mode`.
///
/// # Errors
///
/// Returns [`RenderError`] if `value` contains a non-finite float, an invalid
/// record field name, an invalid constructor name or module path segment, or
/// (under [`RenderMode::StrictFlick`]) an integer outside `i64::MIN..=u64::MAX`.
pub fn validate_renderable(value: &Value, mode: RenderMode) -> Result<(), RenderError> {
    match value {
        Value::Unit | Value::Bool(_) | Value::BigInt(_) | Value::Char(_) | Value::String(_) => {
            Ok(())
        }
        Value::Int(n) => {
            if mode == RenderMode::StrictFlick
                && !(i128::from(i64::MIN)..=i128::from(u64::MAX)).contains(n)
            {
                Err(RenderError::IntOutOfFlickRange(*n))
            } else {
                Ok(())
            }
        }
        Value::Float(f) => {
            if f.is_finite() {
                Ok(())
            } else {
                Err(RenderError::NonFiniteFloat)
            }
        }
        Value::Tuple(items) => {
            if items.is_empty() {
                return Err(RenderError::EmptyTuple);
            }
            for item in items {
                validate_renderable(item, mode)?;
            }
            Ok(())
        }
        Value::List(items) => {
            for item in items {
                validate_renderable(item, mode)?;
            }
            Ok(())
        }
        Value::Record(fields) => {
            for (key, val) in fields {
                if !is_valid_record_field(key) {
                    return Err(RenderError::InvalidRecordField(key.clone()));
                }
                validate_renderable(val, mode)?;
            }
            Ok(())
        }
        Value::Constructor(con) => {
            for seg in &con.path {
                if !is_valid_con(seg) {
                    return Err(RenderError::InvalidConstructorName(seg.clone()));
                }
            }
            if !is_valid_con(&con.name) {
                return Err(RenderError::InvalidConstructorName(con.name.clone()));
            }
            for arg in &con.args {
                validate_renderable(arg, mode)?;
            }
            Ok(())
        }
    }
}

/// Validates that a [`SpannedValue`] can be rendered cleanly under `mode`.
///
/// # Errors
///
/// Returns [`RenderError`] if `value` contains a non-finite float, an invalid
/// or duplicate record field name, an invalid constructor name or module path
/// segment, or (under [`RenderMode::StrictFlick`]) an integer outside
/// `i64::MIN..=u64::MAX`.
pub fn validate_spanned_renderable(
    value: &SpannedValue,
    mode: RenderMode,
) -> Result<(), RenderError> {
    match &value.kind {
        SpannedValueKind::Unit | SpannedValueKind::Bool(_) => Ok(()),
        SpannedValueKind::Int { value, suffix, raw } => {
            if let Some(suf) = *suffix
                && !fits_int_suffix(*value, suf)
            {
                return Err(RenderError::InvalidNumberSuffix {
                    value: value.to_string(),
                    suffix: suf,
                });
            }
            if mode == RenderMode::StrictFlick
                && !(i128::from(i64::MIN)..=i128::from(u64::MAX)).contains(value)
            {
                return Err(RenderError::IntOutOfFlickRange(*value));
            }
            if let Some(raw_str) = raw {
                validate_raw_int(raw_str, *value, *suffix)?;
            }
            Ok(())
        }
        SpannedValueKind::BigInt { value, raw } => {
            if let Some(raw_str) = raw {
                validate_raw_bigint(raw_str, value)?;
            }
            Ok(())
        }
        SpannedValueKind::Float { value, suffix, raw } => {
            validate_spanned_float(*value, *suffix, raw.as_deref())
        }
        SpannedValueKind::Char { value, raw } => {
            if let Some(raw_str) = raw {
                validate_raw_char(raw_str, *value)?;
            }
            Ok(())
        }
        SpannedValueKind::String { value, style, raw } => {
            if let Some(raw_str) = raw {
                validate_raw_string(raw_str, value, *style)?;
            }
            Ok(())
        }
        SpannedValueKind::Tuple(items) => {
            if items.is_empty() {
                return Err(RenderError::EmptyTuple);
            }
            for item in items {
                validate_spanned_renderable(item, mode)?;
            }
            Ok(())
        }
        SpannedValueKind::List(items) => {
            for item in items {
                validate_spanned_renderable(item, mode)?;
            }
            Ok(())
        }
        SpannedValueKind::Record(fields) => {
            #[cfg(feature = "std")]
            let mut seen = HashSet::with_capacity(fields.len());
            #[cfg(not(feature = "std"))]
            let mut seen = BTreeSet::new();
            for field in fields {
                let key = field.name.get_ref();
                if !is_valid_record_field(key) {
                    return Err(RenderError::InvalidRecordField(key.clone()));
                }
                if !seen.insert(key.as_str()) {
                    return Err(RenderError::DuplicateRecordField(key.clone()));
                }
                validate_spanned_renderable(&field.value, mode)?;
            }
            Ok(())
        }
        SpannedValueKind::Constructor(con) => {
            for seg in &con.path {
                if !is_valid_con(seg.get_ref()) {
                    return Err(RenderError::InvalidConstructorName(seg.get_ref().clone()));
                }
            }
            if !is_valid_con(con.name.get_ref()) {
                return Err(RenderError::InvalidConstructorName(
                    con.name.get_ref().clone(),
                ));
            }
            for arg in &con.args {
                validate_spanned_renderable(arg, mode)?;
            }
            Ok(())
        }
    }
}

/// Renders an FLN [`Value`] onto a single unbounded line.
///
/// # Examples
///
/// ```
/// use fln_ast::{parse_text, render_text};
///
/// let ast = parse_text("ex", "{\n  a = 1\n  b = 2\n}")?;
/// assert_eq!(render_text(&ast), "{ a = 1; b = 2 }");
/// # Ok::<(), fln_ast::ParseError>(())
/// ```
pub fn render_text(value: &Value) -> String {
    pretty_text_with_options(
        value,
        LayoutOptions {
            page_width: PageWidth::Unbounded,
        },
    )
}

/// Fallibly validates and renders an FLN [`Value`] onto a single unbounded line.
///
/// # Errors
///
/// Returns [`RenderError`] if `value` violates `mode` (for example a non-finite float).
pub fn try_render_text(value: &Value, mode: RenderMode) -> Result<String, RenderError> {
    validate_renderable(value, mode)?;
    Ok(render_text(value))
}

/// Renders an FLN [`Value`] with default 80-column pretty-printing layout.
///
/// Collections stay on a single line when they fit within [`DEFAULT_LINE_WIDTH`]
/// columns and break with 2-space Flick indentation otherwise.
pub fn pretty_text(value: &Value) -> String {
    pretty_text_with_options(value, LayoutOptions::default())
}

/// Renders an FLN [`Value`] with custom [`LayoutOptions`].
pub fn pretty_text_with_options(value: &Value, options: LayoutOptions) -> String {
    pretty_value(value).render(options)
}

/// Fallibly validates and pretty-prints an FLN [`Value`] with custom [`LayoutOptions`].
///
/// # Errors
///
/// Returns [`RenderError`] if `value` violates `mode`.
pub fn try_pretty_text(
    value: &Value,
    options: LayoutOptions,
    mode: RenderMode,
) -> Result<String, RenderError> {
    validate_renderable(value, mode)?;
    Ok(pretty_text_with_options(value, options))
}

/// Renders an FLN [`Value`] prefixed by `//` header comment lines.
///
/// Embedded line breaks (`\n` / `\r\n`) inside an entry of `header_lines` are
/// split so every header line is emitted as a valid `//` comment.
pub fn pretty_with_header(value: &Value, header_lines: &[&str], options: LayoutOptions) -> String {
    render_doc_with_header(pretty_value(value), header_lines, options)
}

/// Fallibly validates and renders an FLN [`Value`] prefixed by `//` header comment lines.
///
/// # Errors
///
/// Returns [`RenderError`] if `value` violates `mode`.
pub fn try_pretty_with_header(
    value: &Value,
    header_lines: &[&str],
    options: LayoutOptions,
    mode: RenderMode,
) -> Result<String, RenderError> {
    validate_renderable(value, mode)?;
    Ok(pretty_with_header(value, header_lines, options))
}

/// Renders a [`SpannedValue`] prefixed by `//` header comment lines while
/// preserving source record field order, literal styles, and numeric suffixes.
pub fn pretty_spanned_with_header(
    value: &SpannedValue,
    header_lines: &[&str],
    options: LayoutOptions,
) -> String {
    render_doc_with_header(pretty_spanned_value(value), header_lines, options)
}

/// Fallibly validates and renders a [`SpannedValue`] prefixed by `//` header comment lines.
///
/// # Errors
///
/// Returns [`RenderError`] if `value` violates `mode`.
pub fn try_pretty_spanned_with_header(
    value: &SpannedValue,
    header_lines: &[&str],
    options: LayoutOptions,
    mode: RenderMode,
) -> Result<String, RenderError> {
    validate_spanned_renderable(value, mode)?;
    Ok(pretty_spanned_with_header(value, header_lines, options))
}

fn render_doc_with_header(body: Doc, header_lines: &[&str], options: LayoutOptions) -> String {
    if header_lines.is_empty() {
        return body.render(options);
    }
    let mut parts = Vec::with_capacity(header_lines.len() * 2 + 1);
    for entry in header_lines {
        for raw_line in entry.split('\n') {
            let line = raw_line.trim_end_matches('\r');
            if line.is_empty() {
                parts.push(Doc::text("//"));
            } else {
                parts.push(Doc::text(format!("// {line}")));
            }
            parts.push(Doc::hard_line());
        }
    }
    parts.push(body);
    Doc::concat(parts).render(options)
}

/// Renders a [`SpannedValue`] with unbounded line width while preserving source
/// record field order, literal styles, and explicit numeric suffixes.
///
/// Multi-line string literals (`"""..."""` and multi-line raw strings) retain
/// their line breaks so the rendered output remains valid FLN.
pub fn render_spanned_text(value: &SpannedValue) -> String {
    pretty_spanned_text_with_options(
        value,
        LayoutOptions {
            page_width: PageWidth::Unbounded,
        },
    )
}

/// Pretty-prints a [`SpannedValue`] with default 80-column layout while preserving
/// source record field order and explicit numeric suffixes.
pub fn pretty_spanned_text(value: &SpannedValue) -> String {
    pretty_spanned_text_with_options(value, LayoutOptions::default())
}

/// Pretty-prints a [`SpannedValue`] with custom [`LayoutOptions`] while preserving
/// source record field order and explicit numeric suffixes.
pub fn pretty_spanned_text_with_options(value: &SpannedValue, options: LayoutOptions) -> String {
    pretty_spanned_value(value).render(options)
}

/// Fallibly validates and renders a [`SpannedValue`] onto a single unbounded line.
///
/// # Errors
///
/// Returns [`RenderError`] if `value` violates `mode`.
pub fn try_render_spanned_text(
    value: &SpannedValue,
    mode: RenderMode,
) -> Result<String, RenderError> {
    validate_spanned_renderable(value, mode)?;
    Ok(render_spanned_text(value))
}

/// Fallibly validates and pretty-prints a [`SpannedValue`] with custom [`LayoutOptions`].
///
/// # Errors
///
/// Returns [`RenderError`] if `value` violates `mode`.
pub fn try_pretty_spanned_text(
    value: &SpannedValue,
    options: LayoutOptions,
    mode: RenderMode,
) -> Result<String, RenderError> {
    validate_spanned_renderable(value, mode)?;
    Ok(pretty_spanned_text_with_options(value, options))
}

/// Converts a [`Value`] into a pretty-printable [`Doc`].
pub fn pretty_value(value: &Value) -> Doc {
    match value {
        Value::Unit => Doc::text("()"),
        Value::Bool(true) => Doc::text("true"),
        Value::Bool(false) => Doc::text("false"),
        Value::Int(int) => Doc::text(int.to_string()),
        Value::BigInt(big) => Doc::text(format!("{big}n")),
        Value::Float(float) => Doc::text(float.to_string()),
        Value::Char(ch) => Doc::text(format!("'{}'", escape_char(*ch))),
        Value::String(text) => Doc::text(format!("\"{}\"", escape_string(text))),
        Value::List(items) => {
            if items.is_empty() {
                Doc::text("[]")
            } else {
                bracket_comma("[", "]", items.iter().map(pretty_value).collect(), false)
            }
        }
        Value::Tuple(items) => match items.as_slice() {
            [] => Doc::text("()"),
            [only] => bracket_comma("(", ")", vec![pretty_value(only)], true),
            _ => bracket_comma("(", ")", items.iter().map(pretty_value).collect(), false),
        },
        Value::Record(fields) => pretty_record_entries(
            fields
                .iter()
                .map(|(k, v)| (k.as_str(), pretty_value(v)))
                .collect(),
        ),
        Value::Constructor(con) => pretty_constructor(con),
    }
}

/// Converts a [`SpannedValue`] into a pretty-printable [`Doc`], preserving
/// source record field order, literal styles, and explicit numeric suffixes.
pub fn pretty_spanned_value(value: &SpannedValue) -> Doc {
    match &value.kind {
        SpannedValueKind::Unit
        | SpannedValueKind::Bool(_)
        | SpannedValueKind::Int { .. }
        | SpannedValueKind::BigInt { .. }
        | SpannedValueKind::Float { .. }
        | SpannedValueKind::Char { .. }
        | SpannedValueKind::String { .. } => spanned_leaf_doc(&value.kind),
        SpannedValueKind::List(items) => {
            if items.is_empty() {
                Doc::text("[]")
            } else {
                bracket_comma(
                    "[",
                    "]",
                    items.iter().map(pretty_spanned_value).collect(),
                    false,
                )
            }
        }
        SpannedValueKind::Tuple(items) => match items.as_slice() {
            [] => Doc::text("()"),
            [only] => bracket_comma("(", ")", vec![pretty_spanned_value(only)], true),
            _ => bracket_comma(
                "(",
                ")",
                items.iter().map(pretty_spanned_value).collect(),
                false,
            ),
        },
        SpannedValueKind::Record(fields) => pretty_record_entries(
            fields
                .iter()
                .map(|f| (f.name.get_ref().as_str(), pretty_spanned_value(&f.value)))
                .collect(),
        ),
        SpannedValueKind::Constructor(con) => pretty_spanned_constructor(con),
    }
}

fn pretty_record_entries(fields: Vec<(&str, Doc)>) -> Doc {
    if fields.is_empty() {
        return Doc::text("{}");
    }
    let mut entries = Vec::with_capacity(fields.len() * 2);
    entries.push(Doc::line_or(" ", ""));
    for (idx, (k, v)) in fields.into_iter().enumerate() {
        if idx > 0 {
            entries.push(Doc::line_or("; ", ""));
        }
        entries.push(Doc::concat(vec![Doc::text(format!("{k} = ")), v]));
    }
    Doc::group(Doc::concat(vec![
        Doc::text("{"),
        Doc::nest(INDENT_WIDTH, Doc::concat(entries)),
        Doc::line_or(" ", ""),
        Doc::text("}"),
    ]))
}

fn pretty_constructor(con: &Constructor) -> Doc {
    let head = Doc::text(con.full_name());
    if con.args.is_empty() {
        return head;
    }
    let last_idx = con.args.len() - 1;
    let hugs_last = is_huggable_value(&con.args[last_idx]);
    let mut tail = Vec::with_capacity(con.args.len() * 2);
    for (idx, arg) in con.args.iter().enumerate() {
        tail.push(Doc::Line);
        let rendered = pretty_arg(arg);
        if idx == last_idx && hugs_last {
            tail.push(Doc::next_break_fits(rendered));
        } else {
            tail.push(rendered);
        }
    }
    let doc = Doc::group(Doc::concat(vec![
        head,
        Doc::nest_if_broken(INDENT_WIDTH, Doc::concat(tail)),
    ]));
    if hugs_last {
        Doc::disable_next_break_fits(doc)
    } else {
        doc
    }
}

fn pretty_spanned_constructor(con: &SpannedConstructor) -> Doc {
    let head = Doc::text(con.full_name());
    if con.args.is_empty() {
        return head;
    }
    let last_idx = con.args.len() - 1;
    let hugs_last = is_huggable_spanned(&con.args[last_idx]);
    let mut tail = Vec::with_capacity(con.args.len() * 2);
    for (idx, arg) in con.args.iter().enumerate() {
        tail.push(Doc::Line);
        let rendered = pretty_spanned_arg(arg);
        if idx == last_idx && hugs_last {
            tail.push(Doc::next_break_fits(rendered));
        } else {
            tail.push(rendered);
        }
    }
    let doc = Doc::group(Doc::concat(vec![
        head,
        Doc::nest_if_broken(INDENT_WIDTH, Doc::concat(tail)),
    ]));
    if hugs_last {
        Doc::disable_next_break_fits(doc)
    } else {
        doc
    }
}

fn is_huggable_value(value: &Value) -> bool {
    match value {
        Value::Record(fields) => !fields.is_empty(),
        Value::List(items) | Value::Tuple(items) => !items.is_empty(),
        _ => false,
    }
}

pub(crate) fn spanned_leaf_doc(kind: &SpannedValueKind) -> Doc {
    match kind {
        SpannedValueKind::Unit => Doc::text("()"),
        SpannedValueKind::Bool(true) => Doc::text("true"),
        SpannedValueKind::Bool(false) => Doc::text("false"),
        SpannedValueKind::Int { value, suffix, raw } => {
            if let Some(raw_str) = raw {
                Doc::text(raw_str.clone())
            } else if let Some(suf) = suffix {
                Doc::text(format!("{value}{}", suf.as_str()))
            } else {
                Doc::text(value.to_string())
            }
        }
        SpannedValueKind::BigInt { value, raw } => {
            if let Some(raw_str) = raw {
                Doc::text(raw_str.clone())
            } else {
                Doc::text(format!("{value}n"))
            }
        }
        SpannedValueKind::Float { value, suffix, raw } => {
            if let Some(raw_str) = raw {
                Doc::text(raw_str.clone())
            } else if let Some(suf) = suffix {
                Doc::text(format!("{value}{}", suf.as_str()))
            } else {
                Doc::text(value.to_string())
            }
        }
        SpannedValueKind::Char { value, raw } => {
            if let Some(raw_str) = raw {
                Doc::text(raw_str.clone())
            } else {
                Doc::text(format!("'{}'", escape_char(*value)))
            }
        }
        SpannedValueKind::String { value, style, raw } => {
            spanned_string_doc(value, *style, raw.as_deref())
        }
        SpannedValueKind::Tuple(_)
        | SpannedValueKind::List(_)
        | SpannedValueKind::Record(_)
        | SpannedValueKind::Constructor(_) => Doc::Empty,
    }
}

fn spanned_string_doc(value: &str, style: StringStyle, raw: Option<&str>) -> Doc {
    match style {
        StringStyle::Standard => Doc::text(format!("\"{}\"", escape_string(value))),
        StringStyle::Raw { hashes } => {
            if let Some(raw_str) = raw
                && raw_str.starts_with('r')
            {
                let normalized =
                    if raw_str.as_bytes().contains(&b'\r') && !raw_str.contains("\r\r\n") {
                        raw_str.replace("\r\n", "\n")
                    } else {
                        raw_str.to_owned()
                    };
                return Doc::text(normalized);
            }
            if value.contains("\r\n") {
                return Doc::text(format!("\"{}\"", escape_string(value)));
            }
            let needed = hashes.max(min_raw_hashes(value));
            let pounds = "#".repeat(needed);
            Doc::text(format!("r{pounds}\"{value}\"{pounds}"))
        }
        StringStyle::Multiline => {
            if let Some(raw_str) = raw
                && let Some(doc) = format_multiline_raw_doc(raw_str)
            {
                return doc;
            }
            format_multiline_value_doc(value)
        }
    }
}

fn min_raw_hashes(value: &str) -> usize {
    let mut hashes = 0_usize;
    loop {
        let mut closer = String::with_capacity(1 + hashes);
        closer.push('"');
        for _ in 0..hashes {
            closer.push('#');
        }
        if !value.contains(&closer) {
            return hashes;
        }
        hashes += 1;
    }
}

fn format_multiline_raw_doc(raw_token: &str) -> Option<Doc> {
    let rest = raw_token.strip_prefix("\"\"\"")?;
    let body = rest.strip_suffix("\"\"\"")?;
    let body = body
        .strip_prefix("\r\n")
        .or_else(|| body.strip_prefix('\n'))?;
    let mut lines: Vec<&str> = split_crlf_or_lf(body);
    let is_blank = |s: &str| s.bytes().all(|b| b == b' ');
    let indent_of = |s: &str| s.bytes().take_while(|&b| b == b' ').count();
    let closing = match lines.last() {
        Some(&last) if is_blank(last) => {
            let width = last.len();
            lines.pop();
            Some(width)
        }
        _ => None,
    };
    let indent = lines
        .iter()
        .filter(|l| !is_blank(l))
        .map(|l| indent_of(l))
        .chain(closing)
        .min()
        .unwrap_or(0);
    let mut inner = Vec::with_capacity(lines.len() * 2 + 2);
    for line in lines {
        inner.push(Doc::HardLine);
        if !is_blank(line) {
            let trimmed = &line[indent..];
            if trimmed.ends_with('\r') {
                let prefix = trimmed.trim_end_matches('\r');
                let cr_count = trimmed.len() - prefix.len();
                let mut escaped = String::with_capacity(prefix.len() + cr_count * 2);
                escaped.push_str(prefix);
                for _ in 0..cr_count {
                    escaped.push_str("\\r");
                }
                inner.push(Doc::text(escaped));
            } else {
                inner.push(Doc::text(trimmed));
            }
        }
    }
    inner.push(Doc::HardLine);
    inner.push(Doc::text("\"\"\""));
    Some(Doc::concat(vec![
        Doc::text("\"\"\""),
        Doc::nest(INDENT_WIDTH, Doc::concat(inner)),
    ]))
}

fn split_crlf_or_lf(body: &str) -> Vec<&str> {
    let bytes = body.as_bytes();
    let mut lines = Vec::new();
    let mut start = 0_usize;
    let mut i = 0_usize;
    while i < bytes.len() {
        if bytes[i] == b'\r' && bytes.get(i + 1) == Some(&b'\n') {
            lines.push(&body[start..i]);
            i += 2;
            start = i;
        } else if bytes[i] == b'\n' {
            lines.push(&body[start..i]);
            i += 1;
            start = i;
        } else {
            i += 1;
        }
    }
    lines.push(&body[start..]);
    lines
}

fn format_multiline_value_doc(value: &str) -> Doc {
    if value.is_empty() {
        return Doc::concat(vec![
            Doc::text("\"\"\""),
            Doc::nest(
                INDENT_WIDTH,
                Doc::concat(vec![Doc::HardLine, Doc::text("\"\"\"")]),
            ),
        ]);
    }
    let lines: Vec<&str> = value.split('\n').collect();
    let mut inner = Vec::with_capacity(lines.len() * 2 + 2);
    for line in lines {
        inner.push(Doc::HardLine);
        if !line.is_empty() {
            inner.push(Doc::text(escape_multiline_line(line)));
        }
    }
    inner.push(Doc::HardLine);
    inner.push(Doc::text("\"\"\""));
    Doc::concat(vec![
        Doc::text("\"\"\""),
        Doc::nest(INDENT_WIDTH, Doc::concat(inner)),
    ])
}

fn escape_multiline_line(line: &str) -> String {
    if line.bytes().all(|b| b == b' ') {
        let mut out = String::with_capacity(line.len() + 6);
        out.push_str(&line[..line.len() - 1]);
        out.push_str("\\u{20}");
        return out;
    }
    let mut out = String::with_capacity(line.len());
    let mut quote_run = 0_usize;
    let mut chars = line.chars().peekable();
    while let Some(ch) = chars.next() {
        if ch == '"' {
            quote_run += 1;
            if quote_run == 3 {
                out.push_str("\\\"");
                quote_run = 0;
            } else {
                out.push('"');
            }
            continue;
        }
        quote_run = 0;
        match ch {
            '\\' => out.push_str("\\\\"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            '\0' => {
                if chars.peek().is_some_and(char::is_ascii_digit) {
                    out.push_str("\\u{0}");
                } else {
                    out.push_str("\\0");
                }
            }
            c if c.is_control() => {
                use core::fmt::Write as _;
                let _ = write!(out, "\\u{{{:X}}}", c as u32);
            }
            c => out.push(c),
        }
    }
    out
}

fn validate_raw_int(
    raw: &str,
    expected: i128,
    suffix: Option<NumSuffix>,
) -> Result<(), RenderError> {
    let (negative, rest) = match raw.strip_prefix('-') {
        Some(tail) => (true, tail),
        None => (false, raw),
    };
    let Ok(scanned) = scan_number(rest, 0) else {
        return Err(RenderError::InvalidRawLiteral(raw.to_owned()));
    };
    if scanned.end != rest.len() {
        return Err(RenderError::InvalidRawLiteral(raw.to_owned()));
    }
    let NumberKind::Integer {
        suffix: raw_suffix, ..
    } = scanned.kind
    else {
        return Err(RenderError::InvalidRawLiteral(raw.to_owned()));
    };
    if raw_suffix != suffix || (negative && raw_suffix.is_some_and(NumSuffix::is_unsigned)) {
        return Err(RenderError::InvalidRawLiteral(raw.to_owned()));
    }
    let Some(mag) = unsigned_integer_value(rest) else {
        return Err(RenderError::InvalidRawLiteral(raw.to_owned()));
    };
    let decoded = if negative {
        if mag == i128::MIN.unsigned_abs() {
            i128::MIN
        } else if let Ok(pos) = i128::try_from(mag) {
            -pos
        } else {
            return Err(RenderError::InvalidRawLiteral(raw.to_owned()));
        }
    } else if let Ok(pos) = i128::try_from(mag) {
        pos
    } else {
        return Err(RenderError::InvalidRawLiteral(raw.to_owned()));
    };
    if decoded != expected {
        return Err(RenderError::InvalidRawLiteral(raw.to_owned()));
    }
    Ok(())
}

fn validate_raw_bigint(raw: &str, expected: &BigInt) -> Result<(), RenderError> {
    let rest = raw.strip_prefix('-').unwrap_or(raw);
    let Ok(scanned) = scan_number(rest, 0) else {
        return Err(RenderError::InvalidRawLiteral(raw.to_owned()));
    };
    if scanned.end != rest.len() || !matches!(scanned.kind, NumberKind::BigInt { .. }) {
        return Err(RenderError::InvalidRawLiteral(raw.to_owned()));
    }
    let Ok(parsed) = BigInt::parse(raw) else {
        return Err(RenderError::InvalidRawLiteral(raw.to_owned()));
    };
    if &parsed != expected {
        return Err(RenderError::InvalidRawLiteral(raw.to_owned()));
    }
    Ok(())
}

fn validate_spanned_float(
    value: Float,
    suffix: Option<NumSuffix>,
    raw: Option<&str>,
) -> Result<(), RenderError> {
    if !value.is_finite() {
        return Err(RenderError::NonFiniteFloat);
    }
    if let Some(suf) = suffix {
        if !suf.is_fractional() {
            return Err(RenderError::InvalidNumberSuffix {
                value: value.to_string(),
                suffix: suf,
            });
        }
        #[expect(
            clippy::cast_possible_truncation,
            reason = "explicit exactness check for f32 suffix representability"
        )]
        let narrow = value.into_inner() as f32;
        if !narrow.is_finite() || Float::new(f64::from(narrow)) != value {
            return Err(RenderError::InvalidNumberSuffix {
                value: value.to_string(),
                suffix: suf,
            });
        }
    }
    if let Some(raw_str) = raw {
        validate_raw_float(raw_str, value, suffix)?;
    }
    Ok(())
}

fn validate_raw_float(
    raw: &str,
    expected: Float,
    suffix: Option<NumSuffix>,
) -> Result<(), RenderError> {
    let (negative, rest) = match raw.strip_prefix('-') {
        Some(tail) => (true, tail),
        None => (false, raw),
    };
    let Ok(scanned) = scan_number(rest, 0) else {
        return Err(RenderError::InvalidRawLiteral(raw.to_owned()));
    };
    if scanned.end != rest.len() {
        return Err(RenderError::InvalidRawLiteral(raw.to_owned()));
    }
    let NumberKind::Float { suffix: raw_suffix } = scanned.kind else {
        return Err(RenderError::InvalidRawLiteral(raw.to_owned()));
    };
    if raw_suffix != suffix {
        return Err(RenderError::InvalidRawLiteral(raw.to_owned()));
    }
    let decoded = match raw_suffix {
        Some(NumSuffix::Float32) => float32_value(rest).map(f64::from),
        _ => number_value(rest),
    };
    let Some(num) = decoded else {
        return Err(RenderError::InvalidRawLiteral(raw.to_owned()));
    };
    let signed = Float::new(if negative { -num } else { num });
    if signed != expected {
        return Err(RenderError::InvalidRawLiteral(raw.to_owned()));
    }
    Ok(())
}

fn validate_raw_char(raw: &str, expected: char) -> Result<(), RenderError> {
    if scan_char(raw, 0) != Some(Ok(raw.len())) || decode_char(raw) != Some(expected) {
        return Err(RenderError::InvalidRawLiteral(raw.to_owned()));
    }
    Ok(())
}

fn validate_raw_string(raw: &str, expected: &str, style: StringStyle) -> Result<(), RenderError> {
    let outcome = match style {
        StringStyle::Raw { .. } => scan_raw_string(raw, 0),
        StringStyle::Standard | StringStyle::Multiline => {
            scan_string(raw, 0, InterpolationMode::Reject)
        }
    };
    let Ok(StringScanOutcome::Closed {
        end,
        style: scanned_style,
    }) = outcome
    else {
        return Err(RenderError::InvalidRawLiteral(raw.to_owned()));
    };
    if end != raw.len() || scanned_style != style || decode_string(raw) != expected {
        return Err(RenderError::InvalidRawLiteral(raw.to_owned()));
    }
    Ok(())
}

pub(crate) fn is_huggable_spanned(value: &SpannedValue) -> bool {
    match &value.kind {
        SpannedValueKind::Record(fields) => !fields.is_empty(),
        SpannedValueKind::List(items) | SpannedValueKind::Tuple(items) => !items.is_empty(),
        SpannedValueKind::String {
            style: StringStyle::Multiline,
            ..
        } => true,
        _ => false,
    }
}

fn pretty_arg(value: &Value) -> Doc {
    if needs_parens_as_arg(value) {
        Doc::concat(vec![Doc::text("("), pretty_value(value), Doc::text(")")])
    } else {
        pretty_value(value)
    }
}

fn pretty_spanned_arg(value: &SpannedValue) -> Doc {
    if needs_parens_as_spanned_arg(value) {
        Doc::concat(vec![
            Doc::text("("),
            pretty_spanned_value(value),
            Doc::text(")"),
        ])
    } else {
        pretty_spanned_value(value)
    }
}

/// Returns `true` when `value` must be parenthesized as an argument to a constructor
/// to preserve strict Flick grammar semantics.
fn needs_parens_as_arg(value: &Value) -> bool {
    match value {
        Value::Int(n) => *n < 0,
        Value::BigInt(b) => b.is_negative(),
        Value::Float(f) => f.into_inner().is_sign_negative(),
        Value::Constructor(con) => !con.args.is_empty(),
        Value::Unit
        | Value::Bool(_)
        | Value::Char(_)
        | Value::String(_)
        | Value::Tuple(_)
        | Value::List(_)
        | Value::Record(_) => false,
    }
}

pub(crate) fn needs_parens_as_spanned_arg(value: &SpannedValue) -> bool {
    match &value.kind {
        SpannedValueKind::Int { value, raw, .. } => {
            *value < 0 || raw.as_deref().is_some_and(|r| r.starts_with('-'))
        }
        SpannedValueKind::BigInt { value, raw } => {
            value.is_negative() || raw.as_deref().is_some_and(|r| r.starts_with('-'))
        }
        SpannedValueKind::Float { value, raw, .. } => {
            value.into_inner().is_sign_negative()
                || raw.as_deref().is_some_and(|r| r.starts_with('-'))
        }
        SpannedValueKind::Constructor(con) => !con.args.is_empty(),
        SpannedValueKind::Unit
        | SpannedValueKind::Bool(_)
        | SpannedValueKind::Char { .. }
        | SpannedValueKind::String { .. }
        | SpannedValueKind::Tuple(_)
        | SpannedValueKind::List(_)
        | SpannedValueKind::Record(_) => false,
    }
}

fn bracket_comma(
    open: &'static str,
    close: &'static str,
    items: Vec<Doc>,
    trailing_flat_comma: bool,
) -> Doc {
    let mut inner = Vec::with_capacity(items.len() * 2);
    inner.push(Doc::line_or("", ""));
    for (idx, item) in items.into_iter().enumerate() {
        if idx > 0 {
            inner.push(Doc::line_or(", ", ","));
        }
        inner.push(item);
    }
    let close_sep = if trailing_flat_comma {
        Doc::line_or(",", ",")
    } else {
        Doc::line_or("", ",")
    };
    Doc::group(Doc::concat(vec![
        Doc::text(open),
        Doc::nest(INDENT_WIDTH, Doc::concat(inner)),
        close_sep,
        Doc::text(close),
    ]))
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Mode {
    Flat,
    Fitted,
    Break,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum FitMode {
    Flat,
    Break,
    NextBreakFits,
    ForcedFlat,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Fit {
    No,
    UpToBreak,
    Whole,
}

fn flush_indent(out: &mut impl fmt::Write, pending: &mut usize) -> fmt::Result {
    const SPACES: &str = "                                ";
    let mut count = *pending;
    *pending = 0;
    while count > 0 {
        let chunk = count.min(SPACES.len());
        out.write_str(&SPACES[..chunk])?;
        count -= chunk;
    }
    Ok(())
}

fn write_text(
    out: &mut impl fmt::Write,
    col: &mut usize,
    indent_pending: &mut usize,
    s: &str,
) -> fmt::Result {
    if s.is_empty() {
        return Ok(());
    }
    flush_indent(out, indent_pending)?;
    out.write_str(s)?;
    if let Some((_, tail)) = s.rsplit_once('\n') {
        *col = tail.chars().count();
    } else {
        *col += s.chars().count();
    }
    Ok(())
}

fn write_newline(
    out: &mut impl fmt::Write,
    col: &mut usize,
    indent_pending: &mut usize,
    indent: usize,
) -> fmt::Result {
    out.write_char('\n')?;
    *col = indent;
    *indent_pending = indent;
    Ok(())
}

fn layout_pretty(doc: &Doc, options: LayoutOptions, out: &mut impl fmt::Write) -> fmt::Result {
    let mut col = 0_usize;
    let mut indent_pending = 0_usize;
    let mut stack: Vec<(usize, Mode, &Doc)> = vec![(0, Mode::Break, doc)];

    while let Some((indent, mode, node)) = stack.pop() {
        match node {
            Doc::Empty => {}
            Doc::Text(s) => write_text(out, &mut col, &mut indent_pending, s)?,
            Doc::HardLine => write_newline(out, &mut col, &mut indent_pending, indent)?,
            Doc::Line => match mode {
                Mode::Flat | Mode::Fitted => write_text(out, &mut col, &mut indent_pending, " ")?,
                Mode::Break => write_newline(out, &mut col, &mut indent_pending, indent)?,
            },
            Doc::Break { flat, broken } => match mode {
                Mode::Flat | Mode::Fitted => write_text(out, &mut col, &mut indent_pending, flat)?,
                Mode::Break => {
                    write_text(out, &mut col, &mut indent_pending, broken)?;
                    write_newline(out, &mut col, &mut indent_pending, indent)?;
                }
            },
            Doc::Concat(parts) => {
                for part in parts.iter().rev() {
                    stack.push((indent, mode, part));
                }
            }
            Doc::Nest(delta, inner) => {
                stack.push((indent + delta, mode, inner));
            }
            Doc::NestIfBroken(delta, inner) => {
                let next_indent = if mode == Mode::Break {
                    indent + delta
                } else {
                    indent
                };
                stack.push((next_indent, mode, inner));
            }
            Doc::Align(inner) => {
                stack.push((col, mode, inner));
            }
            Doc::NextBreakFits(inner) | Doc::DisableNextBreakFits(inner) => {
                stack.push((indent, mode, inner));
            }
            Doc::Group(inner) => {
                let chosen = match (mode, options.page_width) {
                    (Mode::Fitted, _) => Mode::Fitted,
                    (Mode::Flat | Mode::Break, PageWidth::Unbounded) => {
                        match fits(isize::MAX, col, &stack, (indent, FitMode::Flat, inner)) {
                            Fit::No => Mode::Break,
                            Fit::UpToBreak => Mode::Flat,
                            Fit::Whole => Mode::Fitted,
                        }
                    }
                    (
                        Mode::Flat | Mode::Break,
                        PageWidth::AvailablePerLine {
                            line_width,
                            ribbon_fraction,
                        },
                    ) => {
                        let rem = available_width(line_width, ribbon_fraction, col, indent);
                        match fits(rem, col, &stack, (indent, FitMode::Flat, inner)) {
                            Fit::No => Mode::Break,
                            Fit::UpToBreak => Mode::Flat,
                            Fit::Whole => Mode::Fitted,
                        }
                    }
                };
                stack.push((indent, chosen, inner));
            }
        }
    }

    Ok(())
}

fn available_width(line_width: usize, ribbon_fraction: f64, col: usize, indent: usize) -> isize {
    #[expect(
        clippy::cast_precision_loss,
        clippy::cast_possible_truncation,
        clippy::cast_sign_loss,
        reason = "line_width is a screen column count and scaled >= 0.0, so +0.5 rounds to nearest"
    )]
    let ribbon_width = (line_width as f64 * ribbon_fraction.clamp(0.0, 1.0) + 0.5) as usize;
    let columns_left = line_width.saturating_sub(col);
    let current_ribbon = col.saturating_sub(indent);
    let ribbon_left = ribbon_width.saturating_sub(current_ribbon);
    let remaining = columns_left.min(ribbon_left);
    isize::try_from(remaining).unwrap_or(isize::MAX)
}

fn fit_text(s: &str, mode: FitMode, remaining: &mut isize, col: &mut usize) -> Option<Fit> {
    if let Some((head, _)) = s.split_once('\n') {
        let len = head.chars().count();
        *remaining -= isize::try_from(len).unwrap_or(isize::MAX);
        if *remaining < 0 {
            return Some(Fit::No);
        }
        return Some(match mode {
            FitMode::Flat | FitMode::ForcedFlat => Fit::No,
            FitMode::Break | FitMode::NextBreakFits => Fit::UpToBreak,
        });
    }
    let len = s.chars().count();
    *remaining -= isize::try_from(len).unwrap_or(isize::MAX);
    *col += len;
    (*remaining < 0).then_some(Fit::No)
}

fn fits(
    mut remaining: isize,
    mut col: usize,
    rest_stack: &[(usize, Mode, &Doc)],
    first: (usize, FitMode, &Doc),
) -> Fit {
    let mut local_stack = vec![first];
    let mut rest_idx = rest_stack.len();

    while remaining >= 0 {
        let next = if let Some(item) = local_stack.pop() {
            item
        } else if rest_idx > 0 {
            rest_idx -= 1;
            let (indent, mode, doc) = rest_stack[rest_idx];
            let fit_mode = match mode {
                Mode::Flat | Mode::Fitted => FitMode::Flat,
                Mode::Break => FitMode::Break,
            };
            (indent, fit_mode, doc)
        } else {
            return Fit::Whole;
        };

        let (indent, mode, node) = next;
        match node {
            Doc::Empty => {}
            Doc::Text(s) => {
                if let Some(fit) = fit_text(s, mode, &mut remaining, &mut col) {
                    return fit;
                }
            }
            Doc::HardLine => match mode {
                FitMode::Flat | FitMode::ForcedFlat => return Fit::No,
                FitMode::Break | FitMode::NextBreakFits => return Fit::UpToBreak,
            },
            Doc::Line => match mode {
                FitMode::Flat | FitMode::ForcedFlat => {
                    remaining -= 1;
                    col += 1;
                    if remaining < 0 {
                        return Fit::No;
                    }
                }
                FitMode::Break | FitMode::NextBreakFits => return Fit::UpToBreak,
            },
            Doc::Break { flat, .. } => match mode {
                FitMode::Flat | FitMode::ForcedFlat => {
                    let len = flat.chars().count();
                    let len_signed = isize::try_from(len).unwrap_or(isize::MAX);
                    remaining -= len_signed;
                    col += len;
                    if remaining < 0 {
                        return Fit::No;
                    }
                }
                FitMode::Break | FitMode::NextBreakFits => return Fit::UpToBreak,
            },
            Doc::Concat(parts) => {
                for part in parts.iter().rev() {
                    local_stack.push((indent, mode, part));
                }
            }
            Doc::Nest(delta, inner) => {
                local_stack.push((indent + delta, mode, inner));
            }
            Doc::NestIfBroken(_, inner) => {
                local_stack.push((indent, mode, inner));
            }
            Doc::Align(inner) => {
                local_stack.push((col, mode, inner));
            }
            Doc::NextBreakFits(inner) => {
                let next_mode = if mode == FitMode::ForcedFlat {
                    FitMode::ForcedFlat
                } else {
                    FitMode::NextBreakFits
                };
                local_stack.push((indent, next_mode, inner));
            }
            Doc::DisableNextBreakFits(inner) => {
                local_stack.push((indent, FitMode::ForcedFlat, inner));
            }
            Doc::Group(inner) => {
                let inner_mode = match mode {
                    FitMode::Break => FitMode::Flat,
                    FitMode::Flat | FitMode::NextBreakFits | FitMode::ForcedFlat => mode,
                };
                local_stack.push((indent, inner_mode, inner));
            }
        }
    }

    Fit::No
}
