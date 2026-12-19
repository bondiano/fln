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
    BigInt, Constructor, FlnRecord, Float, ParseLimits, Value, parse_text, parse_text_with_limits,
    pretty_text, render_text,
};
#[cfg(feature = "uuid")]
use uuid::Uuid;

use crate::error::{DecodeError, DecodeResult, Error, alt};

/// Converts a value to an FLN AST using [`ToFln`] and renders it onto a single line.
pub fn encode_text<T: ToFln + ?Sized>(value: &T) -> String {
    render_text(&value.to_fln())
}

/// Converts a value to an FLN AST using [`ToFln`] and pretty-prints it with default 80-column layout.
pub fn encode_pretty<T: ToFln + ?Sized>(value: &T) -> String {
    pretty_text(&value.to_fln())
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

/// Decodes a [`Value`] into `T` using its [`FromFln`] implementation.
///
/// # Errors
///
/// Returns a [`DecodeError`] if `value` does not match the structure or
/// constructor expected by `T`.
pub fn from_fln<T: FromFln>(value: &Value) -> DecodeResult<T> {
    T::parse_fln(value)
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

    fn get_and_mark(&mut self, field: &str) -> Option<&'a Value> {
        let (key, val) = self.record.get_key_value(field)?;
        self.seen.insert(key.as_str());
        Some(val)
    }

    /// Decodes a required field `name` via [`FromFln`].
    pub fn field<T: FromFln>(&mut self, name: &str) -> DecodeResult<T> {
        self.field_with(name, T::parse_fln)
    }

    /// Decodes an optional field `name`, returning `Ok(None)` when absent.
    pub fn field_opt<T: FromFln>(&mut self, name: &str) -> DecodeResult<Option<T>> {
        match self.get_and_mark(name) {
            Some(val) => T::parse_fln(val).map(Some).map_err(|e| e.in_field(name)),
            None => Ok(None),
        }
    }

    /// Decodes field `name`, falling back to `T::default()` when absent.
    pub fn field_or_default<T: FromFln + Default>(&mut self, name: &str) -> DecodeResult<T> {
        self.field_or_else(name, T::default)
    }

    /// Decodes field `name`, falling back to `default()` when absent.
    pub fn field_or_else<T: FromFln>(
        &mut self,
        name: &str,
        default: impl FnOnce() -> T,
    ) -> DecodeResult<T> {
        match self.field_opt(name)? {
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
        match self.get_and_mark(name) {
            Some(val) => decoder(val).map_err(|e| e.in_field(name)),
            None => Err(DecodeError::new(format!("field not found: `{name}`"))),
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

    /// Fails if any unread (unknown) fields remain in the record.
    pub fn finish(self) -> DecodeResult<()> {
        if let Some(unknown) = self.remaining_fields().into_iter().next() {
            return Err(
                DecodeError::new(format!("unknown record field `{unknown}`")).in_field(unknown),
            );
        }
        Ok(())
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

impl<A: ToFln> ToFln for (A,) {
    fn to_fln(&self) -> Value {
        Value::Tuple(vec![self.0.to_fln()])
    }
}

impl<A: ToFln, B: ToFln> ToFln for (A, B) {
    fn to_fln(&self) -> Value {
        Value::Tuple(vec![self.0.to_fln(), self.1.to_fln()])
    }
}

impl<A: ToFln, B: ToFln, C: ToFln> ToFln for (A, B, C) {
    fn to_fln(&self) -> Value {
        Value::Tuple(vec![self.0.to_fln(), self.1.to_fln(), self.2.to_fln()])
    }
}

impl<A: ToFln, B: ToFln, C: ToFln, D: ToFln> ToFln for (A, B, C, D) {
    fn to_fln(&self) -> Value {
        Value::Tuple(vec![
            self.0.to_fln(),
            self.1.to_fln(),
            self.2.to_fln(),
            self.3.to_fln(),
        ])
    }
}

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

impl_from_fln_integral!(i8, i16, i32, i64, u8, u16, u32, u64);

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
                    [inner] => T::parse_fln(inner).map(Some),
                    _ => Err(DecodeError::new("`Some` expects exactly 1 argument")),
                })
            },
        )
    }
}

impl<T: FromFln, E: FromFln> FromFln for Result<T, E> {
    fn parse_fln(value: &Value) -> DecodeResult<Self> {
        alt(
            with_constructor("Ok", value, |args| match args {
                [inner] => T::parse_fln(inner).map(Ok),
                _ => Err(DecodeError::new("`Ok` expects exactly 1 argument")),
            }),
            || {
                with_constructor("Err", value, |args| match args {
                    [inner] => E::parse_fln(inner).map(Err),
                    _ => Err(DecodeError::new("`Err` expects exactly 1 argument")),
                })
            },
        )
    }
}

impl<T: FromFln> FromFln for Vec<T> {
    fn parse_fln(value: &Value) -> DecodeResult<Self> {
        with_list(value, |items| items.iter().map(T::parse_fln).collect())
    }
}

impl<T: FromFln> FromFln for LinkedList<T> {
    fn parse_fln(value: &Value) -> DecodeResult<Self> {
        with_list(value, |items| items.iter().map(T::parse_fln).collect())
    }
}

impl<T: FromFln + Ord> FromFln for BTreeSet<T> {
    fn parse_fln(value: &Value) -> DecodeResult<Self> {
        alt(
            with_constructor("Set", value, |args| match args {
                [list] => with_list(list, |items| items.iter().map(T::parse_fln).collect()),
                _ => Err(DecodeError::new("`Set` expects a single list argument")),
            }),
            || with_list(value, |items| items.iter().map(T::parse_fln).collect()),
        )
    }
}

impl<T: FromFln + Eq + Hash, S: BuildHasher + Default> FromFln for HashSet<T, S> {
    fn parse_fln(value: &Value) -> DecodeResult<Self> {
        alt(
            with_constructor("Set", value, |args| match args {
                [list] => with_list(list, |items| items.iter().map(T::parse_fln).collect()),
                _ => Err(DecodeError::new("`Set` expects a single list argument")),
            }),
            || with_list(value, |items| items.iter().map(T::parse_fln).collect()),
        )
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
                            Ok((K::parse_fln(&Value::String(k.clone()))?, V::parse_fln(v)?))
                        })
                        .collect()
                })
            })
        },
    )
}

fn decode_pair_list<K: FromFln, V: FromFln, C: FromIterator<(K, V)>>(
    value: &Value,
) -> DecodeResult<C> {
    with_list(value, |items| {
        items.iter().map(<(K, V)>::parse_fln).collect()
    })
}

impl<K: FromFln + Ord, V: FromFln> FromFln for BTreeMap<K, V> {
    fn parse_fln(value: &Value) -> DecodeResult<Self> {
        decode_map_entries(value)
    }
}

impl<K: FromFln + Eq + Hash, V: FromFln, S: BuildHasher + Default> FromFln for HashMap<K, V, S> {
    fn parse_fln(value: &Value) -> DecodeResult<Self> {
        decode_map_entries(value)
    }
}

impl<A: FromFln> FromFln for (A,) {
    fn parse_fln(value: &Value) -> DecodeResult<Self> {
        with_tuple(value, |items| match items {
            [a] => Ok((A::parse_fln(a).map_err(|e| e.in_index(0))?,)),
            _ => Err(DecodeError::new("tuple of size 1 expected")),
        })
    }
}

impl<A: FromFln, B: FromFln> FromFln for (A, B) {
    fn parse_fln(value: &Value) -> DecodeResult<Self> {
        with_tuple(value, |items| match items {
            [a, b] => Ok((A::parse_fln(a)?, B::parse_fln(b)?)),
            _ => Err(DecodeError::new("tuple of size 2 expected")),
        })
    }
}

impl<A: FromFln, B: FromFln, C: FromFln> FromFln for (A, B, C) {
    fn parse_fln(value: &Value) -> DecodeResult<Self> {
        with_tuple(value, |items| match items {
            [a, b, c] => Ok((A::parse_fln(a)?, B::parse_fln(b)?, C::parse_fln(c)?)),
            _ => Err(DecodeError::new("tuple of size 3 expected")),
        })
    }
}

impl<A: FromFln, B: FromFln, C: FromFln, D: FromFln> FromFln for (A, B, C, D) {
    fn parse_fln(value: &Value) -> DecodeResult<Self> {
        with_tuple(value, |items| match items {
            [a, b, c, d] => Ok((
                A::parse_fln(a)?,
                B::parse_fln(b)?,
                C::parse_fln(c)?,
                D::parse_fln(d)?,
            )),
            _ => Err(DecodeError::new("tuple of size 4 expected")),
        })
    }
}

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
