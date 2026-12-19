//! Encoding ([`ToFln`]), decoding ([`FromFln`]), and AST-decoding combinators.
//!
//! # Examples
//!
//! ```
//! use fln::{
//!     DecodeResult, FromFln, ToFln, Value, arg_get, decode_text, encode_text, field_get,
//!     mk_record, with_constructor, with_record,
//! };
//!
//! #[derive(Debug, PartialEq, Eq)]
//! struct User {
//!     id: u64,
//!     name: String,
//! }
//!
//! impl ToFln for User {
//!     fn to_fln(&self) -> Value {
//!         Value::constructor(
//!             "User",
//!             [mk_record([
//!                 ("id", self.id.to_fln()),
//!                 ("name", self.name.to_fln()),
//!             ])],
//!         )
//!     }
//! }
//!
//! impl FromFln for User {
//!     fn parse_fln(value: &Value) -> DecodeResult<Self> {
//!         with_constructor("User", value, |args| {
//!             let body: Value = arg_get(0, args)?;
//!             with_record(&body, |rec| {
//!                 Ok(Self {
//!                     id: field_get("id", rec)?,
//!                     name: field_get("name", rec)?,
//!                 })
//!             })
//!         })
//!     }
//! }
//!
//! let user = User { id: 7, name: "Ada".into() };
//! let text = encode_text(&user);
//! assert_eq!(text, r#"User { id = 7; name = "Ada" }"#);
//! assert_eq!(decode_text::<User>("user.fln", &text)?, user);
//! # Ok::<(), fln::Error>(())
//! ```

use std::borrow::Cow;
use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet, LinkedList};
use std::convert::Infallible;
use std::hash::{BuildHasher, Hash};

#[cfg(feature = "chrono")]
use chrono::{DateTime, Utc};
use fln_ast::{
    BigInt, Constructor, FlnRecord, Float, LayoutOptions, ParseLimits, RenderError, RenderMode,
    Value, parse_text, parse_text_with_limits, pretty_text, render_text, try_pretty_text,
    try_render_text,
};
#[cfg(feature = "uuid")]
use uuid::Uuid;

use crate::error::{DecodeError, DecodeErrors, DecodeResult, Error, Errors, alt};

/// Converts a value to an FLN AST using [`ToFln`] and renders it onto a single line.
pub fn encode_text<T: ToFln + ?Sized>(value: &T) -> String {
    render_text(&value.to_fln())
}

/// Converts a value to an FLN AST using [`ToFln`] and pretty-prints it with default 80-column layout.
pub fn encode_pretty<T: ToFln + ?Sized>(value: &T) -> String {
    pretty_text(&value.to_fln())
}

/// Converts a value to an FLN AST using [`ToFln`], validates it under `mode`,
/// and renders it onto a single line.
///
/// # Errors
///
/// Returns [`RenderError`] if the encoded AST violates `mode` (for example a
/// non-finite float, invalid record field or constructor name, or under
/// [`RenderMode::StrictFlick`] an integer outside `i64::MIN..=u64::MAX`).
pub fn try_encode_text<T: ToFln + ?Sized>(
    value: &T,
    mode: RenderMode,
) -> Result<String, RenderError> {
    try_render_text(&value.to_fln(), mode)
}

/// Converts a value to an FLN AST using [`ToFln`], validates it under `mode`,
/// and pretty-prints it with `options`.
///
/// # Errors
///
/// Returns [`RenderError`] if the encoded AST violates `mode`.
pub fn try_encode_pretty<T: ToFln + ?Sized>(
    value: &T,
    options: LayoutOptions,
    mode: RenderMode,
) -> Result<String, RenderError> {
    try_pretty_text(&value.to_fln(), options, mode)
}

/// Parses an FLN document into an AST and decodes it using [`FromFln`].
///
/// # Errors
///
/// Returns [`Error::Parse`] if `source` is not a valid single-expression FLN
/// document, or [`Error::Decode`] if `T::parse_fln` rejects the parsed AST.
pub fn decode_text<T: FromFln>(source_name: &str, source: &str) -> Result<T, Error> {
    let ast = parse_text(source_name, source)?;
    let decoded = from_fln(&ast)?;
    Ok(decoded)
}

/// Parses an FLN document under custom [`ParseLimits`] and decodes it using [`FromFln`].
///
/// # Errors
///
/// Returns [`Error::Parse`] on syntax or limit errors, or [`Error::Decode`] if
/// `T::parse_fln` rejects the parsed AST.
pub fn decode_text_with_limits<T: FromFln>(
    source_name: &str,
    source: &str,
    limits: ParseLimits,
) -> Result<T, Error> {
    let ast = parse_text_with_limits(source_name, source, limits)?;
    let decoded = from_fln(&ast)?;
    Ok(decoded)
}

/// Parses an FLN document and decodes it using [`FromFln::parse_fln_all`],
/// collecting all sibling decode errors instead of stopping at the first failure.
///
/// # Errors
///
/// Returns [`Errors::Parse`] on syntax or limit errors, or [`Errors::Decode`]
/// with all accumulated [`DecodeErrors`].
pub fn decode_text_all<T: FromFln>(source_name: &str, source: &str) -> Result<T, Errors> {
    let ast = parse_text(source_name, source)?;
    let decoded = from_fln_all(&ast)?;
    Ok(decoded)
}

/// Parses an FLN document under custom [`ParseLimits`] and decodes it using
/// [`FromFln::parse_fln_all`].
///
/// # Errors
///
/// Returns [`Errors::Parse`] on syntax or limit errors, or [`Errors::Decode`]
/// with all accumulated [`DecodeErrors`].
pub fn decode_text_all_with_limits<T: FromFln>(
    source_name: &str,
    source: &str,
    limits: ParseLimits,
) -> Result<T, Errors> {
    let ast = parse_text_with_limits(source_name, source, limits)?;
    let decoded = from_fln_all(&ast)?;
    Ok(decoded)
}

/// Decodes a [`Value`] into `T` using its [`FromFln`] implementation.
///
/// # Errors
///
/// Returns a [`DecodeError`] if `value` does not match the structure or
/// constructor expected by `T`.
pub fn from_fln<T: FromFln>(value: &Value) -> DecodeResult<T> {
    T::parse_fln(value)
}

/// Decodes a [`Value`] into `T` using [`FromFln::parse_fln_all`], accumulating
/// all sibling errors when supported by `T`.
///
/// # Errors
///
/// Returns [`DecodeErrors`] containing one or more decoding failures.
pub fn from_fln_all<T: FromFln>(value: &Value) -> Result<T, DecodeErrors> {
    T::parse_fln_all(value)
}

/// A type that can be converted to an FLN AST ([`Value`]).
pub trait ToFln {
    /// Converts `self` to a [`Value`].
    fn to_fln(&self) -> Value;
}

/// A type that can be decoded from an FLN AST ([`Value`]).
pub trait FromFln: Sized {
    /// Decodes a [`Value`] into `Self`.
    fn parse_fln(value: &Value) -> DecodeResult<Self>;

    /// Decodes a [`Value`] into `Self`, accumulating all sibling field, element,
    /// or argument errors when possible instead of stopping at the first failure.
    fn parse_fln_all(value: &Value) -> Result<Self, DecodeErrors> {
        Self::parse_fln(value).map_err(DecodeErrors::from)
    }
}

/// Conversion from FLN `f64` floats used by [`with_fractional`].
pub trait FromF64: Sized {
    /// Converts an `f64` into `Self`.
    fn from_f64(value: f64) -> Self;
}

impl FromF64 for f64 {
    fn from_f64(value: f64) -> Self {
        value
    }
}

impl FromF64 for f32 {
    #[expect(
        clippy::cast_possible_truncation,
        reason = "f64 -> f32 narrowing is the explicit contract of FromF64 for f32"
    )]
    fn from_f64(value: f64) -> Self {
        value as Self
    }
}

// ---------------------------------------------------------------------------
// AST-decoding combinators
// ---------------------------------------------------------------------------

/// Matches [`Value::Unit`] and invokes `f`.
pub fn with_unit<T>(value: &Value, f: impl FnOnce() -> DecodeResult<T>) -> DecodeResult<T> {
    match value {
        Value::Unit => f(),
        other => unexpected(other, "unit"),
    }
}

/// Matches [`Value::Bool`] and passes the `bool` to `f`.
pub fn with_bool<T>(value: &Value, f: impl FnOnce(bool) -> DecodeResult<T>) -> DecodeResult<T> {
    match value {
        Value::Bool(b) => f(*b),
        other => unexpected(other, "bool"),
    }
}

/// Matches [`Value::Int`] and passes the `i128` to `f`.
pub fn with_int<T>(value: &Value, f: impl FnOnce(i128) -> DecodeResult<T>) -> DecodeResult<T> {
    match value {
        Value::Int(i) => f(*i),
        other => unexpected(other, "int"),
    }
}

/// Matches [`Value::Int`], converts it via [`TryFrom<i128>`], and passes the result to `f`.
pub fn with_integral<I, T>(value: &Value, f: impl FnOnce(I) -> DecodeResult<T>) -> DecodeResult<T>
where
    I: TryFrom<i128>,
{
    match value {
        Value::Int(i) => match I::try_from(*i) {
            Ok(converted) => f(converted),
            Err(_) => Err(DecodeError::new(format!(
                "integer {i} out of range for target type"
            ))),
        },
        other => unexpected(other, "int"),
    }
}

/// Matches [`Value::BigInt`] and passes the [`BigInt`] reference to `f`.
pub fn with_bigint<'a, T>(
    value: &'a Value,
    f: impl FnOnce(&'a BigInt) -> DecodeResult<T>,
) -> DecodeResult<T> {
    match value {
        Value::BigInt(big) => f(big),
        other => unexpected(other, "bigint"),
    }
}

/// Matches [`Value::Float`] and passes the `f64` to `f`.
pub fn with_float<T>(value: &Value, f: impl FnOnce(f64) -> DecodeResult<T>) -> DecodeResult<T> {
    match value {
        Value::Float(d) => f(d.into_inner()),
        other => unexpected(other, "float"),
    }
}

/// Matches [`Value::Float`], converts it via [`FromF64`], and passes the result to `f`.
pub fn with_fractional<F, T>(value: &Value, f: impl FnOnce(F) -> DecodeResult<T>) -> DecodeResult<T>
where
    F: FromF64,
{
    match value {
        Value::Float(d) => f(F::from_f64(d.into_inner())),
        other => unexpected(other, "float"),
    }
}

/// Matches [`Value::String`] and passes the string slice to `f`.
pub fn with_string<'a, T>(
    value: &'a Value,
    f: impl FnOnce(&'a str) -> DecodeResult<T>,
) -> DecodeResult<T> {
    match value {
        Value::String(s) => f(s),
        other => unexpected(other, "string"),
    }
}

/// Matches [`Value::Tuple`] and passes its elements slice to `f`.
pub fn with_tuple<'a, T>(
    value: &'a Value,
    f: impl FnOnce(&'a [Value]) -> DecodeResult<T>,
) -> DecodeResult<T> {
    match value {
        Value::Tuple(items) => f(items),
        other => unexpected(other, "tuple"),
    }
}

/// Matches [`Value::List`] and passes its elements slice to `f`.
pub fn with_list<'a, T>(
    value: &'a Value,
    f: impl FnOnce(&'a [Value]) -> DecodeResult<T>,
) -> DecodeResult<T> {
    match value {
        Value::List(items) => f(items),
        other => unexpected(other, "list"),
    }
}

/// Matches [`Value::Record`] and passes the [`FlnRecord`] reference to `f`.
pub fn with_record<'a, T>(
    value: &'a Value,
    f: impl FnOnce(&'a FlnRecord) -> DecodeResult<T>,
) -> DecodeResult<T> {
    match value {
        Value::Record(record) => f(record),
        other => unexpected(other, "record"),
    }
}

/// Stateful decoder over an [`FlnRecord`] that tracks read fields so unknown
/// keys can be rejected via [`RecordDecoder::finish`].
#[derive(Debug)]
pub struct RecordDecoder<'a> {
    record: &'a FlnRecord,
    seen: HashSet<&'a str>,
}

impl<'a> RecordDecoder<'a> {
    /// Creates a decoder tracking accessed keys in `record`.
    pub fn new(record: &'a FlnRecord) -> Self {
        Self {
            record,
            seen: HashSet::with_capacity(record.len()),
        }
    }

    fn find_with_aliases(
        &mut self,
        name: &str,
        aliases: &[&str],
    ) -> DecodeResult<Option<(&'a str, &'a Value)>> {
        let mut matched: Option<(&'a str, &'a Value)> = None;
        if let Some((key, val)) = self.record.get_key_value(name) {
            self.seen.insert(key.as_str());
            matched = Some((key.as_str(), val));
        }
        for &alias in aliases {
            if let Some((key, val)) = self.record.get_key_value(alias) {
                self.seen.insert(key.as_str());
                if matched.is_some() {
                    return Err(DecodeError::new(format!(
                        "duplicate field `{name}` (also specified via alias `{alias}`)"
                    ))
                    .in_field(alias));
                }
                matched = Some((key.as_str(), val));
            }
        }
        Ok(matched)
    }

    /// Decodes a required field `name` via [`FromFln`].
    pub fn field<T: FromFln>(&mut self, name: &str) -> DecodeResult<T> {
        self.field_aliases(name, &[])
    }

    /// Decodes a required field `name` (or any of `aliases`) via [`FromFln`].
    pub fn field_aliases<T: FromFln>(&mut self, name: &str, aliases: &[&str]) -> DecodeResult<T> {
        self.field_aliases_with(name, aliases, T::parse_fln)
    }

    /// Decodes a required field `name` via [`FromFln::parse_fln_all`].
    pub fn field_all<T: FromFln>(&mut self, name: &str) -> Result<T, DecodeErrors> {
        self.field_aliases_all(name, &[])
    }

    /// Decodes a required field `name` (or any of `aliases`) via [`FromFln::parse_fln_all`].
    pub fn field_aliases_all<T: FromFln>(
        &mut self,
        name: &str,
        aliases: &[&str],
    ) -> Result<T, DecodeErrors> {
        self.field_aliases_with_all(name, aliases, T::parse_fln_all)
    }

    /// Decodes an optional field `name`, returning `Ok(None)` when absent.
    pub fn field_opt<T: FromFln>(&mut self, name: &str) -> DecodeResult<Option<T>> {
        self.field_opt_aliases(name, &[])
    }

    /// Decodes an optional field `name` (or any of `aliases`), returning `Ok(None)` when absent.
    pub fn field_opt_aliases<T: FromFln>(
        &mut self,
        name: &str,
        aliases: &[&str],
    ) -> DecodeResult<Option<T>> {
        self.field_opt_aliases_with(name, aliases, T::parse_fln)
    }

    /// Decodes an optional field `name` (or any of `aliases`) using a custom decoder closure.
    pub fn field_opt_aliases_with<T>(
        &mut self,
        name: &str,
        aliases: &[&str],
        decoder: impl FnOnce(&'a Value) -> DecodeResult<T>,
    ) -> DecodeResult<Option<T>> {
        match self.find_with_aliases(name, aliases)? {
            Some((key, val)) => decoder(val).map(Some).map_err(|e| e.in_field(key)),
            None => Ok(None),
        }
    }

    /// Decodes an optional field `name` (or any of `aliases`) via [`FromFln::parse_fln_all`].
    pub fn field_opt_aliases_all<T: FromFln>(
        &mut self,
        name: &str,
        aliases: &[&str],
    ) -> Result<Option<T>, DecodeErrors> {
        self.field_opt_aliases_with_all(name, aliases, T::parse_fln_all)
    }

    /// Decodes an optional field `name` (or any of `aliases`) using a custom multi-error closure.
    pub fn field_opt_aliases_with_all<T>(
        &mut self,
        name: &str,
        aliases: &[&str],
        decoder: impl FnOnce(&'a Value) -> Result<T, DecodeErrors>,
    ) -> Result<Option<T>, DecodeErrors> {
        match self.find_with_aliases(name, aliases)? {
            Some((key, val)) => decoder(val).map(Some).map_err(|errs| errs.in_field(key)),
            None => Ok(None),
        }
    }

    /// Decodes field `name`, falling back to `T::default()` when absent.
    pub fn field_or_default<T: FromFln + Default>(&mut self, name: &str) -> DecodeResult<T> {
        self.field_or_else(name, T::default)
    }

    /// Decodes field `name` (or any of `aliases`), falling back to `T::default()` when absent.
    pub fn field_or_default_aliases<T: FromFln + Default>(
        &mut self,
        name: &str,
        aliases: &[&str],
    ) -> DecodeResult<T> {
        self.field_or_else_aliases(name, aliases, T::default)
    }

    /// Decodes field `name`, falling back to `default()` when absent.
    pub fn field_or_else<T: FromFln>(
        &mut self,
        name: &str,
        default: impl FnOnce() -> T,
    ) -> DecodeResult<T> {
        self.field_or_else_aliases(name, &[], default)
    }

    /// Decodes field `name` (or any of `aliases`), falling back to `default()` when absent.
    pub fn field_or_else_aliases<T: FromFln>(
        &mut self,
        name: &str,
        aliases: &[&str],
        default: impl FnOnce() -> T,
    ) -> DecodeResult<T> {
        match self.field_opt_aliases(name, aliases)? {
            Some(val) => Ok(val),
            None => Ok(default()),
        }
    }

    /// Decodes a required field `name` with a custom closure.
    pub fn field_with<T>(
        &mut self,
        name: &str,
        decoder: impl FnOnce(&'a Value) -> DecodeResult<T>,
    ) -> DecodeResult<T> {
        self.field_aliases_with(name, &[], decoder)
    }

    /// Decodes a required field `name` (or any of `aliases`) with a custom closure.
    pub fn field_aliases_with<T>(
        &mut self,
        name: &str,
        aliases: &[&str],
        decoder: impl FnOnce(&'a Value) -> DecodeResult<T>,
    ) -> DecodeResult<T> {
        match self.find_with_aliases(name, aliases)? {
            Some((key, val)) => decoder(val).map_err(|e| e.in_field(key)),
            None => Err(DecodeError::new(format!("field not found: `{name}`"))),
        }
    }

    /// Decodes a required field `name` (or any of `aliases`) with a custom multi-error closure.
    pub fn field_aliases_with_all<T>(
        &mut self,
        name: &str,
        aliases: &[&str],
        decoder: impl FnOnce(&'a Value) -> Result<T, DecodeErrors>,
    ) -> Result<T, DecodeErrors> {
        match self.find_with_aliases(name, aliases)? {
            Some((key, val)) => decoder(val).map_err(|errs| errs.in_field(key)),
            None => Err(DecodeErrors::from(DecodeError::new(format!(
                "field not found: `{name}`"
            )))),
        }
    }

    /// Returns the sorted list of unread field names remaining in the record.
    pub fn remaining_fields(&self) -> Vec<&'a str> {
        self.record
            .keys()
            .map(String::as_str)
            .filter(|k| !self.seen.contains(k))
            .collect()
    }

    /// Returns a [`Value::Record`] containing only the unread fields remaining in this record.
    pub fn remaining_record(&self) -> Value {
        let fields = self
            .record
            .iter()
            .filter(|(k, _)| !self.seen.contains(k.as_str()))
            .map(|(k, v)| (k.clone(), v.clone()))
            .collect();
        Value::Record(fields)
    }

    /// Returns a [`DecodeError`] for every unread (unknown) field remaining in the record.
    pub fn unknown_field_errors(&self) -> Vec<DecodeError> {
        self.remaining_fields()
            .into_iter()
            .map(|unknown| {
                DecodeError::new(format!("unknown record field `{unknown}`")).in_field(unknown)
            })
            .collect()
    }

    /// Fails if any unread (unknown) fields remain in the record.
    pub fn finish(self) -> DecodeResult<()> {
        if let Some(err) = self.unknown_field_errors().into_iter().next() {
            return Err(err);
        }
        Ok(())
    }

    /// Merges any caller-accumulated errors with all unknown-field errors.
    pub fn finish_all(self, mut accumulated: Vec<DecodeError>) -> Result<(), DecodeErrors> {
        accumulated.extend(self.unknown_field_errors());
        if accumulated.is_empty() {
            Ok(())
        } else {
            Err(DecodeErrors::new(accumulated))
        }
    }
}

/// Internal helper used by `#[derive(ToFln)]` for `#[fln(flatten)]` fields.
#[doc(hidden)]
pub fn flatten_into_record(target: &mut FlnRecord, value: Value) {
    match value {
        Value::Record(fields) => target.extend(fields),
        Value::Constructor(con) if con.path.is_empty() => {
            if con.name == "None" && con.args.is_empty() {
                return;
            }
            if con.name == "Some" && con.args.len() == 1 {
                let inner = con.args.into_iter().next().expect("single Some arg");
                flatten_into_record(target, inner);
                return;
            }
            if con.name == "Map"
                && con.args.len() == 1
                && matches!(con.args.first(), Some(Value::List(_)))
            {
                let Some(Value::List(entries)) = con.args.into_iter().next() else {
                    unreachable!("checked list argument");
                };
                for entry in entries {
                    if let Value::Tuple(mut pair) = entry
                        && pair.len() == 2
                    {
                        let val = pair.pop().expect("pair value");
                        let key = pair.pop().expect("pair key");
                        if let Value::String(k) = key {
                            target.insert(k, val);
                            continue;
                        }
                    }
                    panic!("`#[fln(flatten)]` map entries must be `(String, Value)` pairs");
                }
                return;
            }
            panic!(
                "`#[fln(flatten)]` expects a record, `Option<record>`, or string-keyed `Map`, got constructor `{}`",
                con.full_name()
            );
        }
        other => panic!(
            "`#[fln(flatten)]` expects a record, `Option<record>`, or string-keyed `Map`, got {}",
            other.kind_name()
        ),
    }
}

/// Matches [`Value::Record`], runs `f` with a [`RecordDecoder`], and rejects
/// any unread (unknown) fields.
pub fn with_record_exact<T>(
    value: &Value,
    f: impl FnOnce(&mut RecordDecoder<'_>) -> DecodeResult<T>,
) -> DecodeResult<T> {
    with_record(value, |rec| {
        let mut decoder = RecordDecoder::new(rec);
        let out = f(&mut decoder)?;
        decoder.finish()?;
        Ok(out)
    })
}

/// Matches an unqualified [`Value::Constructor`] named `name` and passes its arguments slice to `f`.
pub fn with_constructor<'a, T>(
    name: &str,
    value: &'a Value,
    f: impl FnOnce(&'a [Value]) -> DecodeResult<T>,
) -> DecodeResult<T> {
    with_qualified_constructor(&[], name, value, f)
}

/// Matches a [`Value::Constructor`] with exact module `path` and `name`, passing its arguments to `f`.
pub fn with_qualified_constructor<'a, T>(
    path: &[&str],
    name: &str,
    value: &'a Value,
    f: impl FnOnce(&'a [Value]) -> DecodeResult<T>,
) -> DecodeResult<T> {
    match value {
        Value::Constructor(con)
            if con.name == name
                && con.path.len() == path.len()
                && con.path.iter().zip(path).all(|(a, b)| a == b) =>
        {
            f(&con.args)
        }
        Value::Constructor(con) => {
            let expected_name = format_con_name(path, name);
            Err(DecodeError::new(format!(
                "unexpected constructor `{}`; expected `{expected_name}`",
                con.full_name()
            )))
        }
        other => unexpected(
            other,
            format!("constructor `{}`", format_con_name(path, name)),
        ),
    }
}

/// Matches any [`Value::Constructor`] and passes the full [`Constructor`] to `f`.
pub fn with_any_constructor<'a, T>(
    value: &'a Value,
    f: impl FnOnce(&'a Constructor) -> DecodeResult<T>,
) -> DecodeResult<T> {
    match value {
        Value::Constructor(con) => f(con),
        other => unexpected(other, "constructor"),
    }
}

/// Returns a [`DecodeError`] indicating that `value` was not of the `expected` kind.
pub fn unexpected<T>(value: &Value, expected: impl Into<String>) -> DecodeResult<T> {
    Err(DecodeError::unexpected(value, expected))
}

/// Decodes constructor argument `index`, failing if the constructor has fewer arguments.
pub fn arg_get<T: FromFln>(index: usize, args: &[Value]) -> DecodeResult<T> {
    match args.get(index) {
        Some(item) => T::parse_fln(item).map_err(|e| e.in_arg(index)),
        None => Err(DecodeError::new(format!(
            "expected constructor with at least {} arguments",
            index + 1,
        ))),
    }
}

/// Decodes element `index` from a list slice, failing if out of bounds.
pub fn list_get<T: FromFln>(index: usize, items: &[Value]) -> DecodeResult<T> {
    match items.get(index) {
        Some(item) => T::parse_fln(item).map_err(|e| e.in_index(index)),
        None => Err(DecodeError::new(format!(
            "expected list with at least {} elements",
            index + 1,
        ))),
    }
}

/// Decodes element `index` from a tuple slice, failing if out of bounds.
pub fn tuple_get<T: FromFln>(index: usize, items: &[Value]) -> DecodeResult<T> {
    match items.get(index) {
        Some(item) => T::parse_fln(item).map_err(|e| e.in_index(index)),
        None => Err(DecodeError::new(format!(
            "expected tuple with at least {} elements",
            index + 1,
        ))),
    }
}

/// Looks up `field` in `record` and applies `decoder` to the stored [`Value`].
pub fn field_get_with<'a, T>(
    field: &str,
    record: &'a FlnRecord,
    decoder: impl FnOnce(&'a Value) -> DecodeResult<T>,
) -> DecodeResult<T> {
    match record.get(field) {
        Some(val) => decoder(val).map_err(|e| e.in_field(field)),
        None => Err(DecodeError::new(format!("field not found: `{field}`"))),
    }
}

/// Looks up `field` in `record` and decodes its value via [`FromFln`].
pub fn field_get<T: FromFln>(field: &str, record: &FlnRecord) -> DecodeResult<T> {
    field_get_with(field, record, T::parse_fln)
}

/// Looks up an optional `field` in `record`, returning `Ok(None)` when absent.
pub fn field_get_opt<T: FromFln>(field: &str, record: &FlnRecord) -> DecodeResult<Option<T>> {
    match record.get(field) {
        Some(val) => T::parse_fln(val).map(Some).map_err(|e| e.in_field(field)),
        None => Ok(None),
    }
}

fn format_con_name(path: &[&str], name: &str) -> String {
    if path.is_empty() {
        name.to_owned()
    } else {
        let mut out = path.join(".");
        out.push('.');
        out.push_str(name);
        out
    }
}

// ---------------------------------------------------------------------------
// Standard ToFln implementations
// ---------------------------------------------------------------------------

impl<T: ToFln + ?Sized> ToFln for &T {
    fn to_fln(&self) -> Value {
        (**self).to_fln()
    }
}

impl<T: ToFln + ?Sized> ToFln for Box<T> {
    fn to_fln(&self) -> Value {
        (**self).to_fln()
    }
}

impl<T: ToFln + ToOwned + ?Sized> ToFln for Cow<'_, T> {
    fn to_fln(&self) -> Value {
        self.as_ref().to_fln()
    }
}

impl ToFln for Value {
    fn to_fln(&self) -> Value {
        self.clone()
    }
}

impl ToFln for Infallible {
    fn to_fln(&self) -> Value {
        match *self {}
    }
}

impl ToFln for () {
    fn to_fln(&self) -> Value {
        Value::Unit
    }
}

impl ToFln for bool {
    fn to_fln(&self) -> Value {
        Value::Bool(*self)
    }
}

impl ToFln for str {
    fn to_fln(&self) -> Value {
        Value::String(self.to_owned())
    }
}

impl ToFln for String {
    fn to_fln(&self) -> Value {
        Value::String(self.clone())
    }
}

impl ToFln for char {
    fn to_fln(&self) -> Value {
        Value::String(self.to_string())
    }
}

macro_rules! impl_to_fln_int {
    ($($ty:ty),+ $(,)?) => {
        $(
            impl ToFln for $ty {
                fn to_fln(&self) -> Value {
                    Value::Int(i128::from(*self))
                }
            }
        )+
    };
}

impl_to_fln_int!(i8, i16, i32, i64, i128, u8, u16, u32, u64);

impl ToFln for isize {
    fn to_fln(&self) -> Value {
        Value::Int(i128::try_from(*self).expect("isize fits in i128"))
    }
}

impl ToFln for usize {
    fn to_fln(&self) -> Value {
        Value::Int(i128::try_from(*self).expect("usize fits in i128"))
    }
}

impl ToFln for u128 {
    fn to_fln(&self) -> Value {
        match i128::try_from(*self) {
            Ok(n) => Value::Int(n),
            Err(_) => Value::BigInt(BigInt::from(*self)),
        }
    }
}

impl ToFln for BigInt {
    fn to_fln(&self) -> Value {
        Value::BigInt(self.clone())
    }
}

impl ToFln for f32 {
    fn to_fln(&self) -> Value {
        Value::Float(Float::new(f64::from(*self)))
    }
}

impl ToFln for f64 {
    fn to_fln(&self) -> Value {
        Value::Float(Float::new(*self))
    }
}

impl<T: ToFln> ToFln for Option<T> {
    fn to_fln(&self) -> Value {
        match self {
            None => Value::unit_constructor("None"),
            Some(inner) => Value::constructor("Some", [inner.to_fln()]),
        }
    }
}

impl<T: ToFln, E: ToFln> ToFln for Result<T, E> {
    fn to_fln(&self) -> Value {
        match self {
            Ok(ok) => Value::constructor("Ok", [ok.to_fln()]),
            Err(err) => Value::constructor("Err", [err.to_fln()]),
        }
    }
}

impl<T: ToFln> ToFln for [T] {
    fn to_fln(&self) -> Value {
        Value::List(self.iter().map(ToFln::to_fln).collect())
    }
}

impl<T: ToFln, const N: usize> ToFln for [T; N] {
    fn to_fln(&self) -> Value {
        self.as_slice().to_fln()
    }
}

impl<T: ToFln> ToFln for Vec<T> {
    fn to_fln(&self) -> Value {
        self.as_slice().to_fln()
    }
}

impl<T: ToFln> ToFln for LinkedList<T> {
    fn to_fln(&self) -> Value {
        Value::List(self.iter().map(ToFln::to_fln).collect())
    }
}

impl<T: ToFln> ToFln for BTreeSet<T> {
    fn to_fln(&self) -> Value {
        Value::constructor(
            "Set",
            [Value::List(self.iter().map(ToFln::to_fln).collect())],
        )
    }
}

impl<T: ToFln, S: BuildHasher> ToFln for HashSet<T, S> {
    fn to_fln(&self) -> Value {
        let mut items: Vec<Value> = self.iter().map(ToFln::to_fln).collect();
        items.sort();
        Value::constructor("Set", [Value::List(items)])
    }
}

impl<K: ToFln, V: ToFln> ToFln for BTreeMap<K, V> {
    fn to_fln(&self) -> Value {
        let pairs = self
            .iter()
            .map(|(k, v)| Value::Tuple(vec![k.to_fln(), v.to_fln()]))
            .collect();
        Value::constructor("Map", [Value::List(pairs)])
    }
}

impl<K: ToFln, V: ToFln, S: BuildHasher> ToFln for HashMap<K, V, S> {
    fn to_fln(&self) -> Value {
        let mut pairs: Vec<Value> = self
            .iter()
            .map(|(k, v)| Value::Tuple(vec![k.to_fln(), v.to_fln()]))
            .collect();
        pairs.sort();
        Value::constructor("Map", [Value::List(pairs)])
    }
}

macro_rules! impl_tuple_to_fln {
    ($(($($ty:ident : $idx:tt),+ $(,)?)),+ $(,)?) => {
        $(
            impl<$($ty: ToFln),+> ToFln for ($($ty,)+) {
                fn to_fln(&self) -> Value {
                    Value::Tuple(vec![$(self.$idx.to_fln()),+])
                }
            }
        )+
    };
}

impl_tuple_to_fln!(
    (A: 0),
    (A: 0, B: 1),
    (A: 0, B: 1, C: 2),
    (A: 0, B: 1, C: 2, D: 3),
    (A: 0, B: 1, C: 2, D: 3, E: 4),
    (A: 0, B: 1, C: 2, D: 3, E: 4, F: 5),
    (A: 0, B: 1, C: 2, D: 3, E: 4, F: 5, G: 6),
    (A: 0, B: 1, C: 2, D: 3, E: 4, F: 5, G: 6, H: 7),
    (A: 0, B: 1, C: 2, D: 3, E: 4, F: 5, G: 6, H: 7, I: 8),
    (A: 0, B: 1, C: 2, D: 3, E: 4, F: 5, G: 6, H: 7, I: 8, J: 9),
    (A: 0, B: 1, C: 2, D: 3, E: 4, F: 5, G: 6, H: 7, I: 8, J: 9, K: 10),
    (A: 0, B: 1, C: 2, D: 3, E: 4, F: 5, G: 6, H: 7, I: 8, J: 9, K: 10, L: 11),
);

#[cfg(feature = "chrono")]
impl ToFln for DateTime<Utc> {
    fn to_fln(&self) -> Value {
        Value::constructor("Instant", [Value::String(format_utc_inst(*self))])
    }
}

#[cfg(feature = "uuid")]
impl ToFln for Uuid {
    fn to_fln(&self) -> Value {
        Value::constructor("Uuid", [Value::String(self.to_string())])
    }
}

// ---------------------------------------------------------------------------
// Standard FromFln implementations
// ---------------------------------------------------------------------------

impl FromFln for Value {
    fn parse_fln(value: &Value) -> DecodeResult<Self> {
        Ok(value.clone())
    }
}

impl FromFln for Infallible {
    fn parse_fln(_value: &Value) -> DecodeResult<Self> {
        Err(DecodeError::new("unable to construct Infallible value"))
    }
}

impl FromFln for () {
    fn parse_fln(value: &Value) -> DecodeResult<Self> {
        with_unit(value, || Ok(()))
    }
}

impl FromFln for bool {
    fn parse_fln(value: &Value) -> DecodeResult<Self> {
        with_bool(value, Ok)
    }
}

impl FromFln for String {
    fn parse_fln(value: &Value) -> DecodeResult<Self> {
        with_string(value, |s| Ok(s.to_owned()))
    }
}

impl FromFln for Box<str> {
    fn parse_fln(value: &Value) -> DecodeResult<Self> {
        with_string(value, |s| Ok(s.into()))
    }
}

impl FromFln for char {
    fn parse_fln(value: &Value) -> DecodeResult<Self> {
        with_string(value, |s| {
            let mut chars = s.chars();
            match (chars.next(), chars.next()) {
                (Some(ch), None) => Ok(ch),
                _ => Err(DecodeError::new(format!(
                    "expected single-character string, got {s:?}"
                ))),
            }
        })
    }
}

impl FromFln for i128 {
    fn parse_fln(value: &Value) -> DecodeResult<Self> {
        with_int(value, Ok)
    }
}

macro_rules! impl_from_fln_integral {
    ($($ty:ty),+ $(,)?) => {
        $(
            impl FromFln for $ty {
                fn parse_fln(value: &Value) -> DecodeResult<Self> {
                    with_integral(value, Ok)
                }
            }
        )+
    };
}

impl_from_fln_integral!(i8, i16, i32, i64, isize, u8, u16, u32, u64, usize);

impl FromFln for u128 {
    fn parse_fln(value: &Value) -> DecodeResult<Self> {
        match value {
            Value::Int(n) => Self::try_from(*n)
                .map_err(|_| DecodeError::new(format!("integer {n} out of range for `u128`"))),
            Value::BigInt(big) => big
                .as_str()
                .parse::<Self>()
                .map_err(|_| DecodeError::new(format!("BigInt {big} out of range for `u128`"))),
            other => Err(DecodeError::unexpected_any(other, ["int", "bigint"])),
        }
    }
}

impl FromFln for BigInt {
    fn parse_fln(value: &Value) -> DecodeResult<Self> {
        with_bigint(value, |big| Ok(big.clone()))
    }
}

impl FromFln for f64 {
    fn parse_fln(value: &Value) -> DecodeResult<Self> {
        with_float(value, Ok)
    }
}

impl FromFln for f32 {
    fn parse_fln(value: &Value) -> DecodeResult<Self> {
        with_fractional(value, Ok)
    }
}

impl<T: FromFln> FromFln for Option<T> {
    fn parse_fln(value: &Value) -> DecodeResult<Self> {
        alt(
            with_constructor("None", value, |args| {
                if args.is_empty() {
                    Ok(None)
                } else {
                    Err(DecodeError::new("`None` takes no arguments"))
                }
            }),
            || {
                with_constructor("Some", value, |args| match args {
                    [inner] => T::parse_fln(inner).map(Some).map_err(|e| e.in_arg(0)),
                    _ => Err(DecodeError::new("`Some` expects exactly 1 argument")),
                })
            },
        )
    }

    fn parse_fln_all(value: &Value) -> Result<Self, DecodeErrors> {
        if let Value::Constructor(con) = value
            && con.path.is_empty()
            && con.name == "Some"
        {
            return match con.args.as_slice() {
                [inner] => T::parse_fln_all(inner)
                    .map(Some)
                    .map_err(|errs| errs.in_arg(0)),
                _ => Err(DecodeErrors::from(DecodeError::new(
                    "`Some` expects exactly 1 argument",
                ))),
            };
        }
        Self::parse_fln(value).map_err(DecodeErrors::from)
    }
}

impl<T: FromFln, E: FromFln> FromFln for Result<T, E> {
    fn parse_fln(value: &Value) -> DecodeResult<Self> {
        alt(
            with_constructor("Ok", value, |args| match args {
                [inner] => T::parse_fln(inner).map(Ok).map_err(|e| e.in_arg(0)),
                _ => Err(DecodeError::new("`Ok` expects exactly 1 argument")),
            }),
            || {
                with_constructor("Err", value, |args| match args {
                    [inner] => E::parse_fln(inner).map(Err).map_err(|e| e.in_arg(0)),
                    _ => Err(DecodeError::new("`Err` expects exactly 1 argument")),
                })
            },
        )
    }

    fn parse_fln_all(value: &Value) -> Result<Self, DecodeErrors> {
        if let Value::Constructor(con) = value
            && con.path.is_empty()
        {
            if con.name == "Ok" {
                return match con.args.as_slice() {
                    [inner] => T::parse_fln_all(inner)
                        .map(Ok)
                        .map_err(|errs| errs.in_arg(0)),
                    _ => Err(DecodeErrors::from(DecodeError::new(
                        "`Ok` expects exactly 1 argument",
                    ))),
                };
            }
            if con.name == "Err" {
                return match con.args.as_slice() {
                    [inner] => E::parse_fln_all(inner)
                        .map(Err)
                        .map_err(|errs| errs.in_arg(0)),
                    _ => Err(DecodeErrors::from(DecodeError::new(
                        "`Err` expects exactly 1 argument",
                    ))),
                };
            }
        }
        Self::parse_fln(value).map_err(DecodeErrors::from)
    }
}

fn decode_list_items<T: FromFln, C: FromIterator<T>>(items: &[Value]) -> DecodeResult<C> {
    items
        .iter()
        .enumerate()
        .map(|(i, item)| T::parse_fln(item).map_err(|e| e.in_index(i)))
        .collect()
}

fn decode_list_items_all<T: FromFln, C: FromIterator<T>>(
    items: &[Value],
) -> Result<C, DecodeErrors> {
    let mut out = Vec::with_capacity(items.len());
    let mut errs = Vec::new();
    for (i, item) in items.iter().enumerate() {
        match T::parse_fln_all(item) {
            Ok(val) => out.push(val),
            Err(item_errs) => errs.extend(item_errs.in_index(i)),
        }
    }
    if errs.is_empty() {
        Ok(out.into_iter().collect())
    } else {
        Err(DecodeErrors::new(errs))
    }
}

fn decode_set_all<T: FromFln, C: FromIterator<T>>(value: &Value) -> Result<C, DecodeErrors> {
    if let Value::Constructor(con) = value
        && con.path.is_empty()
        && con.name == "Set"
    {
        return match con.args.as_slice() {
            [Value::List(items)] => decode_list_items_all(items),
            [other] => Err(DecodeErrors::from(DecodeError::unexpected(other, "list"))),
            _ => Err(DecodeErrors::from(DecodeError::new(
                "`Set` expects a single list argument",
            ))),
        };
    }
    if let Value::List(items) = value {
        return decode_list_items_all(items);
    }
    Err(DecodeErrors::from(DecodeError::unexpected_any(
        value,
        ["constructor `Set`", "list"],
    )))
}

impl<T: FromFln> FromFln for Vec<T> {
    fn parse_fln(value: &Value) -> DecodeResult<Self> {
        with_list(value, decode_list_items)
    }

    fn parse_fln_all(value: &Value) -> Result<Self, DecodeErrors> {
        match value {
            Value::List(items) => decode_list_items_all(items),
            other => Err(DecodeErrors::from(DecodeError::unexpected(other, "list"))),
        }
    }
}

impl<T: FromFln> FromFln for LinkedList<T> {
    fn parse_fln(value: &Value) -> DecodeResult<Self> {
        with_list(value, decode_list_items)
    }

    fn parse_fln_all(value: &Value) -> Result<Self, DecodeErrors> {
        match value {
            Value::List(items) => decode_list_items_all(items),
            other => Err(DecodeErrors::from(DecodeError::unexpected(other, "list"))),
        }
    }
}

impl<T: FromFln + Ord> FromFln for BTreeSet<T> {
    fn parse_fln(value: &Value) -> DecodeResult<Self> {
        alt(
            with_constructor("Set", value, |args| match args {
                [list] => with_list(list, decode_list_items),
                _ => Err(DecodeError::new("`Set` expects a single list argument")),
            }),
            || with_list(value, decode_list_items),
        )
    }

    fn parse_fln_all(value: &Value) -> Result<Self, DecodeErrors> {
        decode_set_all(value)
    }
}

impl<T: FromFln + Eq + Hash, S: BuildHasher + Default> FromFln for HashSet<T, S> {
    fn parse_fln(value: &Value) -> DecodeResult<Self> {
        alt(
            with_constructor("Set", value, |args| match args {
                [list] => with_list(list, decode_list_items),
                _ => Err(DecodeError::new("`Set` expects a single list argument")),
            }),
            || with_list(value, decode_list_items),
        )
    }

    fn parse_fln_all(value: &Value) -> Result<Self, DecodeErrors> {
        decode_set_all(value)
    }
}

fn decode_map_entries<K: FromFln, V: FromFln, C: FromIterator<(K, V)>>(
    value: &Value,
) -> DecodeResult<C> {
    alt(
        with_constructor("Map", value, |args| match args {
            [list] => decode_pair_list(list),
            _ => Err(DecodeError::new("`Map` expects a single list argument")),
        }),
        || {
            alt(decode_pair_list(value), || {
                with_record(value, |rec| {
                    rec.iter()
                        .map(|(k, v)| {
                            let key = K::parse_fln(&Value::String(k.clone()))
                                .map_err(|e| e.in_field(k.clone()))?;
                            let val = V::parse_fln(v).map_err(|e| e.in_field(k.clone()))?;
                            Ok((key, val))
                        })
                        .collect()
                })
            })
        },
    )
}

fn decode_map_entries_all<K: FromFln, V: FromFln, C: FromIterator<(K, V)>>(
    value: &Value,
) -> Result<C, DecodeErrors> {
    if let Value::Constructor(con) = value
        && con.path.is_empty()
        && con.name == "Map"
    {
        return match con.args.as_slice() {
            [Value::List(items)] => decode_list_items_all::<(K, V), C>(items),
            [other] => Err(DecodeErrors::from(DecodeError::unexpected(other, "list"))),
            _ => Err(DecodeErrors::from(DecodeError::new(
                "`Map` expects a single list argument",
            ))),
        };
    }
    if let Value::List(items) = value {
        return decode_list_items_all::<(K, V), C>(items);
    }
    if let Value::Record(rec) = value {
        let mut out = Vec::with_capacity(rec.len());
        let mut errs = Vec::new();
        for (k, v) in rec {
            let key_res =
                K::parse_fln_all(&Value::String(k.clone())).map_err(|es| es.in_field(k.clone()));
            let val_res = V::parse_fln_all(v).map_err(|es| es.in_field(k.clone()));
            match (key_res, val_res) {
                (Ok(key), Ok(val)) => out.push((key, val)),
                (k_r, v_r) => {
                    if let Err(es) = k_r {
                        errs.extend(es);
                    }
                    if let Err(es) = v_r {
                        errs.extend(es);
                    }
                }
            }
        }
        return if errs.is_empty() {
            Ok(out.into_iter().collect())
        } else {
            Err(DecodeErrors::new(errs))
        };
    }
    decode_map_entries(value).map_err(DecodeErrors::from)
}

fn decode_pair_list<K: FromFln, V: FromFln, C: FromIterator<(K, V)>>(
    value: &Value,
) -> DecodeResult<C> {
    with_list(value, decode_list_items::<(K, V), C>)
}

impl<K: FromFln + Ord, V: FromFln> FromFln for BTreeMap<K, V> {
    fn parse_fln(value: &Value) -> DecodeResult<Self> {
        decode_map_entries(value)
    }

    fn parse_fln_all(value: &Value) -> Result<Self, DecodeErrors> {
        decode_map_entries_all(value)
    }
}

impl<K: FromFln + Eq + Hash, V: FromFln, S: BuildHasher + Default> FromFln for HashMap<K, V, S> {
    fn parse_fln(value: &Value) -> DecodeResult<Self> {
        decode_map_entries(value)
    }

    fn parse_fln_all(value: &Value) -> Result<Self, DecodeErrors> {
        decode_map_entries_all(value)
    }
}

macro_rules! impl_tuple_from_fln {
    ($($len:literal => ($($ty:ident : $var:ident : $idx:literal),+ $(,)?)),+ $(,)?) => {
        $(
            impl<$($ty: FromFln),+> FromFln for ($($ty,)+) {
                fn parse_fln(value: &Value) -> DecodeResult<Self> {
                    with_tuple(value, |items| match items {
                        [$($var),+] => Ok(($($ty::parse_fln($var).map_err(|e| e.in_index($idx))?,)+)),
                        _ => Err(DecodeError::new(concat!("tuple of size ", stringify!($len), " expected"))),
                    })
                }

                fn parse_fln_all(value: &Value) -> Result<Self, DecodeErrors> {
                    match value {
                        Value::Tuple(items) => match items.as_slice() {
                            [$($var),+] => {
                                let mut errs = Vec::new();
                                $(
                                    let $var = match $ty::parse_fln_all($var) {
                                        Ok(v) => Some(v),
                                        Err(es) => {
                                            errs.extend(es.in_index($idx));
                                            None
                                        }
                                    };
                                )+
                                if !errs.is_empty() {
                                    return Err(DecodeErrors::new(errs));
                                }
                                $(
                                    let Some($var) = $var else {
                                        return Err(DecodeErrors::new(errs));
                                    };
                                )+
                                Ok(($($var,)+))
                            }
                            _ => Err(DecodeErrors::from(DecodeError::new(concat!(
                                "tuple of size ",
                                stringify!($len),
                                " expected"
                            )))),
                        },
                        other => Err(DecodeErrors::from(DecodeError::unexpected(other, "tuple"))),
                    }
                }
            }
        )+
    };
}

impl_tuple_from_fln!(
    1 => (A: a: 0),
    2 => (A: a: 0, B: b: 1),
    3 => (A: a: 0, B: b: 1, C: c: 2),
    4 => (A: a: 0, B: b: 1, C: c: 2, D: d: 3),
    5 => (A: a: 0, B: b: 1, C: c: 2, D: d: 3, E: e: 4),
    6 => (A: a: 0, B: b: 1, C: c: 2, D: d: 3, E: e: 4, F: f: 5),
    7 => (A: a: 0, B: b: 1, C: c: 2, D: d: 3, E: e: 4, F: f: 5, G: g: 6),
    8 => (A: a: 0, B: b: 1, C: c: 2, D: d: 3, E: e: 4, F: f: 5, G: g: 6, H: h: 7),
    9 => (A: a: 0, B: b: 1, C: c: 2, D: d: 3, E: e: 4, F: f: 5, G: g: 6, H: h: 7, I: i: 8),
    10 => (A: a: 0, B: b: 1, C: c: 2, D: d: 3, E: e: 4, F: f: 5, G: g: 6, H: h: 7, I: i: 8, J: j: 9),
    11 => (A: a: 0, B: b: 1, C: c: 2, D: d: 3, E: e: 4, F: f: 5, G: g: 6, H: h: 7, I: i: 8, J: j: 9, K: k: 10),
    12 => (A: a: 0, B: b: 1, C: c: 2, D: d: 3, E: e: 4, F: f: 5, G: g: 6, H: h: 7, I: i: 8, J: j: 9, K: k: 10, L: l: 11),
);

#[cfg(feature = "chrono")]
impl FromFln for DateTime<Utc> {
    fn parse_fln(value: &Value) -> DecodeResult<Self> {
        alt(
            with_constructor("Instant", value, |args| match args {
                [arg] => with_string(arg, parse_utc_inst),
                _ => Err(DecodeError::new(
                    "`Instant` expects a single string argument",
                )),
            }),
            || with_string(value, parse_utc_inst),
        )
    }
}

#[cfg(feature = "uuid")]
impl FromFln for Uuid {
    fn parse_fln(value: &Value) -> DecodeResult<Self> {
        alt(
            with_constructor("Uuid", value, |args| match args {
                [arg] => with_string(arg, parse_uuid),
                _ => Err(DecodeError::new("`Uuid` expects a single string argument")),
            }),
            || with_string(value, parse_uuid),
        )
    }
}

#[cfg(feature = "chrono")]
fn format_utc_inst(dt: DateTime<Utc>) -> String {
    let base = dt.format("%Y-%m-%dT%H:%M:%S");
    let nanos = dt.timestamp_subsec_nanos();
    if nanos == 0 {
        format!("{base}Z")
    } else {
        let padded = format!("{nanos:09}");
        let trimmed = padded.trim_end_matches('0');
        format!("{base}.{trimmed}Z")
    }
}

#[cfg(feature = "chrono")]
fn parse_utc_inst(text: &str) -> DecodeResult<DateTime<Utc>> {
    if let Ok(dt) = DateTime::parse_from_rfc3339(text) {
        return Ok(dt.with_timezone(&Utc));
    }
    if let Some(prefix) = text.strip_suffix("UTC") {
        let normalized = format!("{prefix}Z");
        if let Ok(dt) = DateTime::parse_from_rfc3339(&normalized) {
            return Ok(dt.with_timezone(&Utc));
        }
    }
    Err(DecodeError::new(format!(
        "invalid RFC 3339 timestamp: {text:?}"
    )))
}

#[cfg(feature = "uuid")]
fn parse_uuid(text: &str) -> DecodeResult<Uuid> {
    Uuid::parse_str(text).map_err(|_| DecodeError::new("invalid UUID string"))
}
