//! Spanned AST decoding ([`FromSpannedFln`]) and strict [`SpannedRecordDecoder`].
//!
//! Preserves exact byte [`Span`]s on decoded [`Spanned<T>`] fields, record keys,
//! and [`DecodeError`] diagnostics, supporting config and manifest schemas such
//! as `flick.toml` / `flick.lock` with `deny_unknown_fields`.

use std::borrow::Cow;
use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet, LinkedList, VecDeque};
use std::convert::Infallible;
use std::hash::{BuildHasher, Hash};
use std::marker::PhantomData;
use std::net::{IpAddr, Ipv4Addr, Ipv6Addr, SocketAddr, SocketAddrV4, SocketAddrV6};
use std::num::{
    NonZeroI8, NonZeroI16, NonZeroI32, NonZeroI64, NonZeroI128, NonZeroIsize, NonZeroU8,
    NonZeroU16, NonZeroU32, NonZeroU64, NonZeroU128, NonZeroUsize,
};
use std::rc::Rc;
use std::sync::Arc;

#[cfg(feature = "chrono")]
use chrono::{DateTime, Utc};
use fln_ast::{
    BigInt, Float, ParseLimits, Span, Spanned, SpannedConstructor, SpannedField, SpannedValue,
    SpannedValueKind, Value, parse_spanned, parse_spanned_with_limits,
};
#[cfg(feature = "uuid")]
use uuid::Uuid;

use crate::codec::FromFln;
#[cfg(feature = "chrono")]
use crate::codec::parse_utc_inst;
#[cfg(feature = "uuid")]
use crate::codec::parse_uuid;
use crate::error::{DecodeError, DecodeErrors, DecodeResult, Error, Errors};

/// Parses an FLN document into a [`SpannedValue`] and decodes it via [`FromSpannedFln`].
///
/// # Errors
///
/// Returns [`Error::Parse`] on syntax errors or [`Error::Decode`] (with exact
/// source [`Span`] and path) on schema/type mismatches.
pub fn decode_spanned<T: FromSpannedFln>(source_name: &str, source: &str) -> Result<T, Error> {
    let ast = parse_spanned(source_name, source)?;
    let decoded = from_spanned_fln(&ast)?;
    Ok(decoded)
}

/// Parses an FLN document into a [`SpannedValue`] under custom [`ParseLimits`]
/// and decodes it via [`FromSpannedFln`].
///
/// # Errors
///
/// Returns [`Error::Parse`] on syntax or limit errors, or [`Error::Decode`]
/// (with exact source [`Span`] and path) on schema/type mismatches.
pub fn decode_spanned_with_limits<T: FromSpannedFln>(
    source_name: &str,
    source: &str,
    limits: ParseLimits,
) -> Result<T, Error> {
    let ast = parse_spanned_with_limits(source_name, source, limits)?;
    let decoded = from_spanned_fln(&ast)?;
    Ok(decoded)
}

/// Parses an FLN document into a [`SpannedValue`] and decodes it via
/// [`FromSpannedFln::parse_spanned_fln_all`], collecting all sibling errors
/// with exact source [`Span`]s and paths.
///
/// # Errors
///
/// Returns [`Errors::Parse`] on syntax or limit errors, or [`Errors::Decode`]
/// with all accumulated [`DecodeErrors`].
pub fn decode_spanned_all<T: FromSpannedFln>(source_name: &str, source: &str) -> Result<T, Errors> {
    let ast = parse_spanned(source_name, source)?;
    let decoded = from_spanned_fln_all(&ast)?;
    Ok(decoded)
}

/// Parses an FLN document into a [`SpannedValue`] under custom [`ParseLimits`]
/// and decodes it via [`FromSpannedFln::parse_spanned_fln_all`].
///
/// # Errors
///
/// Returns [`Errors::Parse`] on syntax or limit errors, or [`Errors::Decode`]
/// with all accumulated [`DecodeErrors`].
pub fn decode_spanned_all_with_limits<T: FromSpannedFln>(
    source_name: &str,
    source: &str,
    limits: ParseLimits,
) -> Result<T, Errors> {
    let ast = parse_spanned_with_limits(source_name, source, limits)?;
    let decoded = from_spanned_fln_all(&ast)?;
    Ok(decoded)
}

/// Decodes an already-parsed [`SpannedValue`] via [`FromSpannedFln`].
pub fn from_spanned_fln<T: FromSpannedFln>(value: &SpannedValue) -> DecodeResult<T> {
    T::parse_spanned_fln(value)
}

/// Decodes an already-parsed [`SpannedValue`] via [`FromSpannedFln::parse_spanned_fln_all`],
/// accumulating all sibling errors when supported by `T`.
pub fn from_spanned_fln_all<T: FromSpannedFln>(value: &SpannedValue) -> Result<T, DecodeErrors> {
    T::parse_spanned_fln_all(value)
}

/// Adapter decoding a [`SpannedValue`] through an unspanned [`FromFln`] implementation,
/// attaching `value.span` if the inner error carries no span.
pub fn from_unspanned<T: FromFln>(value: &SpannedValue) -> DecodeResult<T> {
    T::parse_fln(&value.to_value()).map_err(|err| err.with_span_if_missing(value.span))
}

/// Adapter decoding a [`SpannedValue`] through [`FromFln::parse_fln_all`],
/// attaching `value.span` to every inner error that carries no span.
pub fn from_unspanned_all<T: FromFln>(value: &SpannedValue) -> Result<T, DecodeErrors> {
    T::parse_fln_all(&value.to_value()).map_err(|errs| errs.with_span_if_missing(value.span))
}

/// A type that can be decoded from a [`SpannedValue`] while preserving source byte spans.
pub trait FromSpannedFln: Sized {
    /// Decodes a [`SpannedValue`] into `Self`.
    fn parse_spanned_fln(value: &SpannedValue) -> DecodeResult<Self>;

    /// Decodes a [`SpannedValue`] into `Self`, accumulating all sibling field,
    /// element, or argument errors with their exact spans when possible.
    fn parse_spanned_fln_all(value: &SpannedValue) -> Result<Self, DecodeErrors> {
        Self::parse_spanned_fln(value).map_err(DecodeErrors::from)
    }
}

/// A type that can be decoded directly from an in-progress [`SpannedRecordDecoder`]
/// when annotated with `#[fln(flatten)]` under `#[derive(FromSpannedFln)]`.
pub trait FlattenFromSpannedFln: Sized {
    /// Whether this flattened type expects unknown fields in the enclosing
    /// record to be rejected after all direct and flattened fields are decoded.
    const DENY_UNKNOWN_FIELDS: bool = false;

    /// Whether this flattened decoder consumes all remaining unread fields
    /// (for example a catch-all map or `SpannedValue`), so structs with
    /// multiple flattened fields decode concrete flattened structs first.
    const IS_CATCH_ALL: bool = false;

    /// Returns whether this decoded flattened value expects unknown fields in
    /// the enclosing record to be rejected.
    fn deny_unknown_fields(&self) -> bool {
        Self::DENY_UNKNOWN_FIELDS
    }

    /// Returns `true` if any unread field belonging to `Self` is present in `dec`.
    fn has_any_field(dec: &SpannedRecordDecoder<'_>) -> bool;

    /// Decodes `Self` by consuming its fields from `dec`.
    fn parse_flattened_spanned(dec: &mut SpannedRecordDecoder<'_>) -> DecodeResult<Self>;

    /// Decodes `Self` from `dec`, collecting all field decoding errors with spans.
    fn parse_flattened_spanned_all(
        dec: &mut SpannedRecordDecoder<'_>,
    ) -> Result<Self, DecodeErrors> {
        Self::parse_flattened_spanned(dec).map_err(DecodeErrors::from)
    }
}

// ---------------------------------------------------------------------------
// Spanned AST combinators
// ---------------------------------------------------------------------------

/// Matches [`SpannedValueKind::Char`] and passes the `char` to `f`.
pub fn with_spanned_char<T>(
    value: &SpannedValue,
    f: impl FnOnce(char) -> DecodeResult<T>,
) -> DecodeResult<T> {
    match value.kind {
        SpannedValueKind::Char { value: c, .. } => f(c),
        _ => Err(DecodeError::unexpected_spanned(value, "char")),
    }
}

/// Matches a [`SpannedValueKind::Record`] and passes its ordered fields to `f`.
pub fn with_spanned_record<'a, T>(
    value: &'a SpannedValue,
    f: impl FnOnce(&'a [SpannedField], Span) -> DecodeResult<T>,
) -> DecodeResult<T> {
    match &value.kind {
        SpannedValueKind::Record(fields) => f(fields, value.span),
        _ => Err(DecodeError::unexpected_spanned(value, "record")),
    }
}

/// Matches a [`SpannedValueKind::Record`], runs `f` with a [`SpannedRecordDecoder`],
/// and rejects any unread (unknown) fields with exact key spans.
pub fn with_spanned_record_exact<T>(
    value: &SpannedValue,
    f: impl FnOnce(&mut SpannedRecordDecoder<'_>) -> DecodeResult<T>,
) -> DecodeResult<T> {
    with_spanned_record(value, |fields, span| {
        let mut decoder = SpannedRecordDecoder::new(fields, span);
        let out = f(&mut decoder)?;
        decoder.finish()?;
        Ok(out)
    })
}

/// Matches an unqualified [`SpannedValueKind::Constructor`] named `name`.
pub fn with_spanned_constructor<'a, T>(
    name: &str,
    value: &'a SpannedValue,
    f: impl FnOnce(&'a [SpannedValue]) -> DecodeResult<T>,
) -> DecodeResult<T> {
    with_spanned_qualified_constructor(&[], name, value, f)
}

/// Matches a [`SpannedValueKind::Constructor`] with exact module `path` and `name`.
pub fn with_spanned_qualified_constructor<'a, T>(
    path: &[&str],
    name: &str,
    value: &'a SpannedValue,
    f: impl FnOnce(&'a [SpannedValue]) -> DecodeResult<T>,
) -> DecodeResult<T> {
    match &value.kind {
        SpannedValueKind::Constructor(con)
            if con.name.get_ref() == name
                && con.path.len() == path.len()
                && con
                    .path
                    .iter()
                    .zip(path)
                    .all(|(seg, expected)| seg.get_ref() == expected) =>
        {
            f(&con.args)
        }
        SpannedValueKind::Constructor(con) => {
            let expected_name = format_con_name(path, name);
            Err(DecodeError::new(format!(
                "unexpected constructor `{}`; expected `{expected_name}`",
                con.full_name()
            ))
            .with_expected([format!("constructor `{expected_name}`")])
            .with_span(value.span))
        }
        _ => Err(DecodeError::unexpected_spanned(
            value,
            format!("constructor `{}`", format_con_name(path, name)),
        )),
    }
}

/// Matches any [`SpannedValueKind::Constructor`] and passes it to `f`.
pub fn with_spanned_any_constructor<'a, T>(
    value: &'a SpannedValue,
    f: impl FnOnce(&'a SpannedConstructor) -> DecodeResult<T>,
) -> DecodeResult<T> {
    match &value.kind {
        SpannedValueKind::Constructor(con) => f(con),
        _ => Err(DecodeError::unexpected_spanned(value, "constructor")),
    }
}

/// Matches a [`SpannedValueKind::List`] and passes its elements to `f`.
pub fn with_spanned_list<'a, T>(
    value: &'a SpannedValue,
    f: impl FnOnce(&'a [SpannedValue]) -> DecodeResult<T>,
) -> DecodeResult<T> {
    match &value.kind {
        SpannedValueKind::List(items) => f(items),
        _ => Err(DecodeError::unexpected_spanned(value, "list")),
    }
}

/// Matches a [`SpannedValueKind::Tuple`] and passes its elements to `f`.
pub fn with_spanned_tuple<'a, T>(
    value: &'a SpannedValue,
    f: impl FnOnce(&'a [SpannedValue]) -> DecodeResult<T>,
) -> DecodeResult<T> {
    match &value.kind {
        SpannedValueKind::Tuple(items) => f(items),
        _ => Err(DecodeError::unexpected_spanned(value, "tuple")),
    }
}

/// Decodes constructor argument `index` from a spanned argument slice.
pub fn spanned_arg_get<T: FromSpannedFln>(
    index: usize,
    args: &[SpannedValue],
    con_span: Span,
) -> DecodeResult<T> {
    match args.get(index) {
        Some(item) => T::parse_spanned_fln(item).map_err(|err| err.in_arg(index)),
        None => Err(DecodeError::new(format!(
            "expected constructor with at least {} arguments",
            index + 1,
        ))
        .with_span(con_span)),
    }
}

/// Stateful record decoder tracking accessed fields so unknown keys can be
/// reported with their exact source [`Span`].
#[derive(Debug)]
pub struct SpannedRecordDecoder<'a> {
    fields: &'a [SpannedField],
    record_span: Span,
    seen: HashSet<&'a str>,
}

impl<'a> SpannedRecordDecoder<'a> {
    /// Creates a decoder over `fields` belonging to a record spanning `record_span`.
    pub fn new(fields: &'a [SpannedField], record_span: Span) -> Self {
        Self {
            fields,
            record_span,
            seen: HashSet::with_capacity(fields.len()),
        }
    }

    /// Returns the source span of the enclosing record `{ ... }`.
    pub const fn span(&self) -> Span {
        self.record_span
    }

    fn find_with_aliases(
        &mut self,
        name: &str,
        aliases: &[&str],
    ) -> DecodeResult<Option<&'a SpannedField>> {
        let mut matched: Option<&'a SpannedField> = None;
        let mut dup_err: Option<DecodeError> = None;
        let mut newly_seen: Vec<&'a str> = Vec::new();
        for field in self.fields {
            let key = field.name.get_ref().as_str();
            if (key == name || aliases.contains(&key)) && !self.seen.contains(key) {
                newly_seen.push(key);
                if let Some(prev) = matched {
                    dup_err.get_or_insert_with(|| {
                        DecodeError::new(format!(
                            "duplicate field `{name}` (specified via `{}` and `{key}`)",
                            prev.name.get_ref()
                        ))
                        .with_span(field.name.span())
                        .in_field(key)
                    });
                } else {
                    matched = Some(field);
                }
            }
        }
        for key in newly_seen {
            self.seen.insert(key);
        }
        if let Some(err) = dup_err {
            return Err(err);
        }
        Ok(matched)
    }

    /// Returns `true` if `name` exists in the record and has not yet been consumed.
    pub fn has_unread(&self, name: &str) -> bool {
        !self.seen.contains(name) && self.fields.iter().any(|f| f.name.get_ref() == name)
    }

    /// Returns `true` if any key in `names` exists in the record and has not yet been consumed.
    pub fn has_unread_any(&self, names: &[&str]) -> bool {
        self.fields.iter().any(|f| {
            let key = f.name.get_ref().as_str();
            !self.seen.contains(key) && names.contains(&key)
        })
    }

    /// Returns the unread field names remaining in source order.
    pub fn remaining_fields(&self) -> Vec<&'a str> {
        self.fields
            .iter()
            .map(|f| f.name.get_ref().as_str())
            .filter(|k| !self.seen.contains(k))
            .collect()
    }

    /// Marks every currently unread [`SpannedField`] as read and returns them in source order.
    pub fn take_remaining_fields(&mut self) -> Vec<&'a SpannedField> {
        let remaining: Vec<&'a SpannedField> = self
            .fields
            .iter()
            .filter(|f| !self.seen.contains(f.name.get_ref().as_str()))
            .collect();
        for field in &remaining {
            self.seen.insert(field.name.get_ref().as_str());
        }
        remaining
    }

    /// Decodes a required field `name` via [`FromSpannedFln`].
    pub fn field<T: FromSpannedFln>(&mut self, name: &str) -> DecodeResult<T> {
        self.field_aliases(name, &[])
    }

    /// Decodes a required field `name` (or any of `aliases`) via [`FromSpannedFln`].
    pub fn field_aliases<T: FromSpannedFln>(
        &mut self,
        name: &str,
        aliases: &[&str],
    ) -> DecodeResult<T> {
        self.field_aliases_with(name, aliases, T::parse_spanned_fln)
    }

    /// Decodes a required field `name` via [`FromSpannedFln::parse_spanned_fln_all`].
    pub fn field_all<T: FromSpannedFln>(&mut self, name: &str) -> Result<T, DecodeErrors> {
        self.field_aliases_all(name, &[])
    }

    /// Decodes a required field `name` (or any of `aliases`) via [`FromSpannedFln::parse_spanned_fln_all`].
    pub fn field_aliases_all<T: FromSpannedFln>(
        &mut self,
        name: &str,
        aliases: &[&str],
    ) -> Result<T, DecodeErrors> {
        self.field_aliases_with_all(name, aliases, T::parse_spanned_fln_all)
    }

    /// Decodes a required field `name` wrapped in [`Spanned<T>`].
    pub fn field_spanned<T: FromSpannedFln>(&mut self, name: &str) -> DecodeResult<Spanned<T>> {
        self.field::<Spanned<T>>(name)
    }

    /// Decodes a required field `name` wrapped in [`Spanned<T>`] via `parse_spanned_fln_all`.
    pub fn field_spanned_all<T: FromSpannedFln>(
        &mut self,
        name: &str,
    ) -> Result<Spanned<T>, DecodeErrors> {
        self.field_all::<Spanned<T>>(name)
    }

    /// Decodes an optional field `name` wrapped in [`Spanned<T>`].
    pub fn field_spanned_opt<T: FromSpannedFln>(
        &mut self,
        name: &str,
    ) -> DecodeResult<Option<Spanned<T>>> {
        self.field_opt::<Spanned<T>>(name)
    }

    /// Decodes an optional field `name` via `parse_spanned_fln_all`, returning `Ok(None)` if absent.
    pub fn field_opt_all<T: FromSpannedFln>(
        &mut self,
        name: &str,
    ) -> Result<Option<T>, DecodeErrors> {
        self.field_opt_aliases_all(name, &[])
    }

    /// Decodes an optional field `name` using a custom closure.
    pub fn field_opt_with<T>(
        &mut self,
        name: &str,
        decoder: impl FnOnce(&'a SpannedValue) -> DecodeResult<T>,
    ) -> DecodeResult<Option<T>> {
        self.field_opt_aliases_with(name, &[], decoder)
    }

    /// Decodes an optional field `name` using a custom multi-error closure.
    pub fn field_opt_with_all<T>(
        &mut self,
        name: &str,
        decoder: impl FnOnce(&'a SpannedValue) -> Result<T, DecodeErrors>,
    ) -> Result<Option<T>, DecodeErrors> {
        self.field_opt_aliases_with_all(name, &[], decoder)
    }

    /// Decodes field `name` via `parse_spanned_fln_all`, falling back to `T::default()`.
    pub fn field_or_default_all<T: FromSpannedFln + Default>(
        &mut self,
        name: &str,
    ) -> Result<T, DecodeErrors> {
        self.field_or_default_aliases_all(name, &[])
    }

    /// Decodes field `name` (or any of `aliases`) via `parse_spanned_fln_all`, falling back to `T::default()`.
    pub fn field_or_default_aliases_all<T: FromSpannedFln + Default>(
        &mut self,
        name: &str,
        aliases: &[&str],
    ) -> Result<T, DecodeErrors> {
        self.field_or_else_aliases_all(name, aliases, T::default)
    }

    /// Decodes field `name` via `parse_spanned_fln_all`, falling back to `default()`.
    pub fn field_or_else_all<T: FromSpannedFln>(
        &mut self,
        name: &str,
        default: impl FnOnce() -> T,
    ) -> Result<T, DecodeErrors> {
        self.field_or_else_aliases_all(name, &[], default)
    }

    /// Decodes field `name` (or any of `aliases`) via `parse_spanned_fln_all`, falling back to `default()`.
    pub fn field_or_else_aliases_all<T: FromSpannedFln>(
        &mut self,
        name: &str,
        aliases: &[&str],
        default: impl FnOnce() -> T,
    ) -> Result<T, DecodeErrors> {
        match self.field_opt_aliases_all(name, aliases)? {
            Some(val) => Ok(val),
            None => Ok(default()),
        }
    }

    /// Decodes a required field `name` using a custom multi-error closure.
    pub fn field_with_all<T>(
        &mut self,
        name: &str,
        decoder: impl FnOnce(&'a SpannedValue) -> Result<T, DecodeErrors>,
    ) -> Result<T, DecodeErrors> {
        self.field_aliases_with_all(name, &[], decoder)
    }

    /// Decodes an optional field `name`, returning `Ok(None)` if absent.
    pub fn field_opt<T: FromSpannedFln>(&mut self, name: &str) -> DecodeResult<Option<T>> {
        self.field_opt_aliases(name, &[])
    }

    /// Decodes an optional field `name` (or any of `aliases`), returning `Ok(None)` if absent.
    pub fn field_opt_aliases<T: FromSpannedFln>(
        &mut self,
        name: &str,
        aliases: &[&str],
    ) -> DecodeResult<Option<T>> {
        self.field_opt_aliases_with(name, aliases, T::parse_spanned_fln)
    }

    /// Decodes an optional field `name` (or any of `aliases`) using a custom closure.
    pub fn field_opt_aliases_with<T>(
        &mut self,
        name: &str,
        aliases: &[&str],
        decoder: impl FnOnce(&'a SpannedValue) -> DecodeResult<T>,
    ) -> DecodeResult<Option<T>> {
        match self.find_with_aliases(name, aliases)? {
            Some(field) => {
                let key = field.name.get_ref().as_str();
                decoder(&field.value)
                    .map(Some)
                    .map_err(|err| err.with_span_if_missing(field.value.span).in_field(key))
            }
            None => Ok(None),
        }
    }

    /// Decodes an optional field `name` (or any of `aliases`) via [`FromSpannedFln::parse_spanned_fln_all`].
    pub fn field_opt_aliases_all<T: FromSpannedFln>(
        &mut self,
        name: &str,
        aliases: &[&str],
    ) -> Result<Option<T>, DecodeErrors> {
        self.field_opt_aliases_with_all(name, aliases, T::parse_spanned_fln_all)
    }

    /// Decodes an optional field `name` (or any of `aliases`) using a custom multi-error closure.
    pub fn field_opt_aliases_with_all<T>(
        &mut self,
        name: &str,
        aliases: &[&str],
        decoder: impl FnOnce(&'a SpannedValue) -> Result<T, DecodeErrors>,
    ) -> Result<Option<T>, DecodeErrors> {
        match self.find_with_aliases(name, aliases)? {
            Some(field) => {
                let key = field.name.get_ref().as_str();
                decoder(&field.value)
                    .map(Some)
                    .map_err(|errs| errs.with_span_if_missing(field.value.span).in_field(key))
            }
            None => Ok(None),
        }
    }

    /// Decodes field `name`, falling back to `T::default()` if absent.
    pub fn field_or_default<T: FromSpannedFln + Default>(&mut self, name: &str) -> DecodeResult<T> {
        self.field_or_else(name, T::default)
    }

    /// Decodes field `name` (or any of `aliases`), falling back to `T::default()` if absent.
    pub fn field_or_default_aliases<T: FromSpannedFln + Default>(
        &mut self,
        name: &str,
        aliases: &[&str],
    ) -> DecodeResult<T> {
        self.field_or_else_aliases(name, aliases, T::default)
    }

    /// Decodes field `name`, falling back to `default()` if absent.
    pub fn field_or_else<T: FromSpannedFln>(
        &mut self,
        name: &str,
        default: impl FnOnce() -> T,
    ) -> DecodeResult<T> {
        self.field_or_else_aliases(name, &[], default)
    }

    /// Decodes field `name` (or any of `aliases`), falling back to `default()` if absent.
    pub fn field_or_else_aliases<T: FromSpannedFln>(
        &mut self,
        name: &str,
        aliases: &[&str],
        default: impl FnOnce() -> T,
    ) -> DecodeResult<T> {
        match self.field_opt_aliases(name, aliases)? {
            Some(value) => Ok(value),
            None => Ok(default()),
        }
    }

    /// Decodes a required field `name` using a custom closure.
    pub fn field_with<T>(
        &mut self,
        name: &str,
        decoder: impl FnOnce(&'a SpannedValue) -> DecodeResult<T>,
    ) -> DecodeResult<T> {
        self.field_aliases_with(name, &[], decoder)
    }

    /// Decodes a required field `name` (or any of `aliases`) using a custom closure.
    pub fn field_aliases_with<T>(
        &mut self,
        name: &str,
        aliases: &[&str],
        decoder: impl FnOnce(&'a SpannedValue) -> DecodeResult<T>,
    ) -> DecodeResult<T> {
        match self.find_with_aliases(name, aliases)? {
            Some(field) => {
                let key = field.name.get_ref().as_str();
                decoder(&field.value)
                    .map_err(|err| err.with_span_if_missing(field.value.span).in_field(key))
            }
            None => {
                Err(DecodeError::new(format!("field not found: `{name}`"))
                    .with_span(self.record_span))
            }
        }
    }

    /// Decodes a required field `name` (or any of `aliases`) using a custom multi-error closure.
    pub fn field_aliases_with_all<T>(
        &mut self,
        name: &str,
        aliases: &[&str],
        decoder: impl FnOnce(&'a SpannedValue) -> Result<T, DecodeErrors>,
    ) -> Result<T, DecodeErrors> {
        match self.find_with_aliases(name, aliases)? {
            Some(field) => {
                let key = field.name.get_ref().as_str();
                decoder(&field.value)
                    .map_err(|errs| errs.with_span_if_missing(field.value.span).in_field(key))
            }
            None => Err(DecodeErrors::from(
                DecodeError::new(format!("field not found: `{name}`")).with_span(self.record_span),
            )),
        }
    }

    /// Returns a [`SpannedValue`] record containing only the unread fields
    /// remaining in this record, preserving their original order and spans.
    pub fn remaining_record(&self) -> SpannedValue {
        let fields = self
            .fields
            .iter()
            .filter(|f| !self.seen.contains(f.name.get_ref().as_str()))
            .cloned()
            .collect();
        SpannedValue::new(SpannedValueKind::Record(fields), self.record_span)
    }

    /// Returns a [`DecodeError`] (pointing at the unknown field key's span)
    /// for every field in the record that was never accessed.
    pub fn unknown_field_errors(&self) -> Vec<DecodeError> {
        self.fields
            .iter()
            .filter(|f| !self.seen.contains(f.name.get_ref().as_str()))
            .map(|f| {
                let key = f.name.get_ref();
                DecodeError::new(format!("unknown record field `{key}`"))
                    .with_span(f.name.span())
                    .in_field(key.clone())
            })
            .collect()
    }

    /// Fails with the first unknown field error if any unread fields remain.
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
// Standard FromSpannedFln implementations
// ---------------------------------------------------------------------------

impl<T: FromSpannedFln> FromSpannedFln for Spanned<T> {
    fn parse_spanned_fln(value: &SpannedValue) -> DecodeResult<Self> {
        let inner = T::parse_spanned_fln(value)?;
        Ok(Self::new(inner, value.span))
    }

    fn parse_spanned_fln_all(value: &SpannedValue) -> Result<Self, DecodeErrors> {
        let inner = T::parse_spanned_fln_all(value)?;
        Ok(Self::new(inner, value.span))
    }
}

impl FromSpannedFln for SpannedValue {
    fn parse_spanned_fln(value: &SpannedValue) -> DecodeResult<Self> {
        Ok(value.clone())
    }
}

impl FromSpannedFln for Value {
    fn parse_spanned_fln(value: &SpannedValue) -> DecodeResult<Self> {
        Ok(value.to_value())
    }
}

impl FromSpannedFln for Infallible {
    fn parse_spanned_fln(value: &SpannedValue) -> DecodeResult<Self> {
        Err(DecodeError::new("unable to construct Infallible value").with_span(value.span))
    }
}

impl FromSpannedFln for () {
    fn parse_spanned_fln(value: &SpannedValue) -> DecodeResult<Self> {
        match value.kind {
            SpannedValueKind::Unit => Ok(()),
            _ => Err(DecodeError::unexpected_spanned(value, "unit")),
        }
    }
}

impl FromSpannedFln for bool {
    fn parse_spanned_fln(value: &SpannedValue) -> DecodeResult<Self> {
        match value.kind {
            SpannedValueKind::Bool(b) => Ok(b),
            _ => Err(DecodeError::unexpected_spanned(value, "bool")),
        }
    }
}

impl FromSpannedFln for String {
    fn parse_spanned_fln(value: &SpannedValue) -> DecodeResult<Self> {
        match &value.kind {
            SpannedValueKind::String { value: s, .. } => Ok(s.clone()),
            _ => Err(DecodeError::unexpected_spanned(value, "string")),
        }
    }
}

impl FromSpannedFln for Box<str> {
    fn parse_spanned_fln(value: &SpannedValue) -> DecodeResult<Self> {
        match &value.kind {
            SpannedValueKind::String { value: s, .. } => Ok(s.as_str().into()),
            _ => Err(DecodeError::unexpected_spanned(value, "string")),
        }
    }
}

impl FromSpannedFln for Arc<str> {
    fn parse_spanned_fln(value: &SpannedValue) -> DecodeResult<Self> {
        match &value.kind {
            SpannedValueKind::String { value: s, .. } => Ok(s.as_str().into()),
            _ => Err(DecodeError::unexpected_spanned(value, "string")),
        }
    }
}

impl FromSpannedFln for Rc<str> {
    fn parse_spanned_fln(value: &SpannedValue) -> DecodeResult<Self> {
        match &value.kind {
            SpannedValueKind::String { value: s, .. } => Ok(s.as_str().into()),
            _ => Err(DecodeError::unexpected_spanned(value, "string")),
        }
    }
}

impl<T: FromSpannedFln> FromSpannedFln for Box<T> {
    fn parse_spanned_fln(value: &SpannedValue) -> DecodeResult<Self> {
        T::parse_spanned_fln(value).map(Self::new)
    }

    fn parse_spanned_fln_all(value: &SpannedValue) -> Result<Self, DecodeErrors> {
        T::parse_spanned_fln_all(value).map(Self::new)
    }
}

impl<T: FromSpannedFln> FromSpannedFln for Arc<T> {
    fn parse_spanned_fln(value: &SpannedValue) -> DecodeResult<Self> {
        T::parse_spanned_fln(value).map(Self::new)
    }

    fn parse_spanned_fln_all(value: &SpannedValue) -> Result<Self, DecodeErrors> {
        T::parse_spanned_fln_all(value).map(Self::new)
    }
}

impl<T: FromSpannedFln> FromSpannedFln for Rc<T> {
    fn parse_spanned_fln(value: &SpannedValue) -> DecodeResult<Self> {
        T::parse_spanned_fln(value).map(Self::new)
    }

    fn parse_spanned_fln_all(value: &SpannedValue) -> Result<Self, DecodeErrors> {
        T::parse_spanned_fln_all(value).map(Self::new)
    }
}

impl<T: FromSpannedFln> FromSpannedFln for Box<[T]> {
    fn parse_spanned_fln(value: &SpannedValue) -> DecodeResult<Self> {
        Vec::<T>::parse_spanned_fln(value).map(Vec::into_boxed_slice)
    }

    fn parse_spanned_fln_all(value: &SpannedValue) -> Result<Self, DecodeErrors> {
        Vec::<T>::parse_spanned_fln_all(value).map(Vec::into_boxed_slice)
    }
}

impl<T: FromSpannedFln> FromSpannedFln for Arc<[T]> {
    fn parse_spanned_fln(value: &SpannedValue) -> DecodeResult<Self> {
        Vec::<T>::parse_spanned_fln(value).map(Self::from)
    }

    fn parse_spanned_fln_all(value: &SpannedValue) -> Result<Self, DecodeErrors> {
        Vec::<T>::parse_spanned_fln_all(value).map(Self::from)
    }
}

impl<T: FromSpannedFln> FromSpannedFln for Rc<[T]> {
    fn parse_spanned_fln(value: &SpannedValue) -> DecodeResult<Self> {
        Vec::<T>::parse_spanned_fln(value).map(Self::from)
    }

    fn parse_spanned_fln_all(value: &SpannedValue) -> Result<Self, DecodeErrors> {
        Vec::<T>::parse_spanned_fln_all(value).map(Self::from)
    }
}

impl<T: ToOwned + ?Sized> FromSpannedFln for Cow<'_, T>
where
    T::Owned: FromSpannedFln,
{
    fn parse_spanned_fln(value: &SpannedValue) -> DecodeResult<Self> {
        T::Owned::parse_spanned_fln(value).map(Cow::Owned)
    }

    fn parse_spanned_fln_all(value: &SpannedValue) -> Result<Self, DecodeErrors> {
        T::Owned::parse_spanned_fln_all(value).map(Cow::Owned)
    }
}

impl<T: ?Sized> FromSpannedFln for PhantomData<T> {
    fn parse_spanned_fln(value: &SpannedValue) -> DecodeResult<Self> {
        match value.kind {
            SpannedValueKind::Unit => Ok(Self),
            _ => Err(DecodeError::unexpected_spanned(value, "unit")),
        }
    }
}

impl FromSpannedFln for Float {
    fn parse_spanned_fln(value: &SpannedValue) -> DecodeResult<Self> {
        match value.kind {
            SpannedValueKind::Float { value: f, .. } => Self::try_new(f.into_inner())
                .map_err(|e| DecodeError::new(e.to_string()).with_span(value.span)),
            _ => Err(DecodeError::unexpected_spanned(value, "float")),
        }
    }
}

impl FromSpannedFln for Span {
    fn parse_spanned_fln(value: &SpannedValue) -> DecodeResult<Self> {
        match &value.kind {
            SpannedValueKind::Record(fields) => {
                let mut dec = SpannedRecordDecoder::new(fields, value.span);
                let start: usize = dec.field("start")?;
                let end: usize = dec.field("end")?;
                dec.finish()?;
                Ok(Self::new(start, end))
            }
            SpannedValueKind::Tuple(items) => {
                match items.as_slice() {
                    [start, end] => Ok(Self::new(
                        usize::parse_spanned_fln(start).map_err(|e| e.in_index(0))?,
                        usize::parse_spanned_fln(end).map_err(|e| e.in_index(1))?,
                    )),
                    _ => Err(DecodeError::new("Span tuple expects exactly 2 elements")
                        .with_span(value.span)),
                }
            }
            _ => Err(DecodeError::unexpected_spanned_any(
                value,
                ["record", "tuple"],
            )),
        }
    }

    fn parse_spanned_fln_all(value: &SpannedValue) -> Result<Self, DecodeErrors> {
        match &value.kind {
            SpannedValueKind::Record(fields) => {
                let mut dec = SpannedRecordDecoder::new(fields, value.span);
                let mut errs = Vec::new();
                let start = match dec.field_all::<usize>("start") {
                    Ok(v) => Some(v),
                    Err(es) => {
                        errs.extend(es);
                        None
                    }
                };
                let end = match dec.field_all::<usize>("end") {
                    Ok(v) => Some(v),
                    Err(es) => {
                        errs.extend(es);
                        None
                    }
                };
                errs.extend(dec.unknown_field_errors());
                match (start, end, errs.is_empty()) {
                    (Some(s), Some(e), true) => Ok(Self::new(s, e)),
                    _ => Err(DecodeErrors::new(errs)),
                }
            }
            SpannedValueKind::Tuple(_) => <(usize, usize)>::parse_spanned_fln_all(value)
                .map(|(start, end)| Self::new(start, end)),
            _ => Err(DecodeErrors::from(DecodeError::unexpected_spanned_any(
                value,
                ["record", "tuple"],
            ))),
        }
    }
}

impl FromSpannedFln for char {
    fn parse_spanned_fln(value: &SpannedValue) -> DecodeResult<Self> {
        match &value.kind {
            SpannedValueKind::Char { value: ch, .. } => Ok(*ch),
            SpannedValueKind::String { value: s, .. } => {
                let mut chars = s.chars();
                match (chars.next(), chars.next()) {
                    (Some(ch), None) => Ok(ch),
                    _ => Err(
                        DecodeError::new(format!("expected single character, got {s:?}"))
                            .with_span(value.span),
                    ),
                }
            }
            _ => Err(DecodeError::unexpected_spanned_any(
                value,
                ["char", "string"],
            )),
        }
    }
}

impl FromSpannedFln for i128 {
    fn parse_spanned_fln(value: &SpannedValue) -> DecodeResult<Self> {
        match value.kind {
            SpannedValueKind::Int { value, .. } => Ok(value),
            _ => Err(DecodeError::unexpected_spanned(value, "int")),
        }
    }
}

macro_rules! impl_from_spanned_integral {
    ($($ty:ty),+ $(,)?) => {
        $(
            impl FromSpannedFln for $ty {
                fn parse_spanned_fln(value: &SpannedValue) -> DecodeResult<Self> {
                    match value.kind {
                        SpannedValueKind::Int { value: n, .. } => Self::try_from(n).map_err(|_| {
                            DecodeError::new(format!("integer {n} out of range for target type"))
                                .with_span(value.span)
                        }),
                        _ => Err(DecodeError::unexpected_spanned(value, "int")),
                    }
                }
            }
        )+
    };
}

impl_from_spanned_integral!(i8, i16, i32, i64, isize, u8, u16, u32, u64, usize);

impl FromSpannedFln for u128 {
    fn parse_spanned_fln(value: &SpannedValue) -> DecodeResult<Self> {
        match &value.kind {
            SpannedValueKind::Int { value: n, .. } => Self::try_from(*n).map_err(|_| {
                DecodeError::new(format!("integer {n} out of range for `u128`"))
                    .with_span(value.span)
            }),
            SpannedValueKind::BigInt { value: big, .. } => {
                big.as_str().parse::<Self>().map_err(|_| {
                    DecodeError::new(format!("BigInt {big} out of range for `u128`"))
                        .with_span(value.span)
                })
            }
            _ => Err(DecodeError::unexpected_spanned_any(
                value,
                ["int", "bigint"],
            )),
        }
    }
}

impl FromSpannedFln for BigInt {
    fn parse_spanned_fln(value: &SpannedValue) -> DecodeResult<Self> {
        match &value.kind {
            SpannedValueKind::BigInt { value: big, .. } => Ok(big.clone()),
            _ => Err(DecodeError::unexpected_spanned(value, "bigint")),
        }
    }
}

impl FromSpannedFln for f64 {
    fn parse_spanned_fln(value: &SpannedValue) -> DecodeResult<Self> {
        match value.kind {
            SpannedValueKind::Float { value: f, .. } => Float::try_new(f.into_inner())
                .map(Float::into_inner)
                .map_err(|e| DecodeError::new(e.to_string()).with_span(value.span)),
            _ => Err(DecodeError::unexpected_spanned(value, "float")),
        }
    }
}

impl FromSpannedFln for f32 {
    fn parse_spanned_fln(value: &SpannedValue) -> DecodeResult<Self> {
        match value.kind {
            SpannedValueKind::Float { value: f, .. } => {
                let d = f.into_inner();
                #[expect(
                    clippy::cast_possible_truncation,
                    reason = "explicit overflow check guarantees finite f32"
                )]
                let narrowed = d as Self;
                if narrowed.is_finite() {
                    Ok(narrowed)
                } else {
                    Err(
                        DecodeError::new(format!("float {d} out of range for `f32`"))
                            .with_span(value.span),
                    )
                }
            }
            _ => Err(DecodeError::unexpected_spanned(value, "float")),
        }
    }
}

impl<T: FromSpannedFln> FromSpannedFln for Option<T> {
    fn parse_spanned_fln(value: &SpannedValue) -> DecodeResult<Self> {
        match &value.kind {
            SpannedValueKind::Constructor(con)
                if con.path.is_empty() && con.name.get_ref() == "None" =>
            {
                if con.args.is_empty() {
                    Ok(None)
                } else {
                    Err(DecodeError::new("`None` takes no arguments").with_span(value.span))
                }
            }
            SpannedValueKind::Constructor(con)
                if con.path.is_empty() && con.name.get_ref() == "Some" =>
            {
                match con.args.as_slice() {
                    [inner] => T::parse_spanned_fln(inner)
                        .map(Some)
                        .map_err(|e| e.in_arg(0)),
                    _ => {
                        Err(DecodeError::new("`Some` expects exactly 1 argument")
                            .with_span(value.span))
                    }
                }
            }
            SpannedValueKind::Constructor(con) => Err(DecodeError::new(format!(
                "unexpected constructor `{}`",
                con.full_name()
            ))
            .with_expected(["constructor `None`", "constructor `Some`"])
            .with_span(value.span)),
            _ => Err(DecodeError::unexpected_spanned_any(
                value,
                ["constructor `None`", "constructor `Some`"],
            )),
        }
    }

    fn parse_spanned_fln_all(value: &SpannedValue) -> Result<Self, DecodeErrors> {
        if let SpannedValueKind::Constructor(con) = &value.kind
            && con.path.is_empty()
            && con.name.get_ref() == "Some"
        {
            return match con.args.as_slice() {
                [inner] => T::parse_spanned_fln_all(inner)
                    .map(Some)
                    .map_err(|errs| errs.in_arg(0)),
                _ => Err(DecodeErrors::from(
                    DecodeError::new("`Some` expects exactly 1 argument").with_span(value.span),
                )),
            };
        }
        Self::parse_spanned_fln(value).map_err(DecodeErrors::from)
    }
}

impl<T: FromSpannedFln, E: FromSpannedFln> FromSpannedFln for Result<T, E> {
    fn parse_spanned_fln(value: &SpannedValue) -> DecodeResult<Self> {
        match &value.kind {
            SpannedValueKind::Constructor(con)
                if con.path.is_empty() && con.name.get_ref() == "Ok" =>
            {
                match con.args.as_slice() {
                    [inner] => T::parse_spanned_fln(inner).map(Ok).map_err(|e| e.in_arg(0)),
                    _ => {
                        Err(DecodeError::new("`Ok` expects exactly 1 argument")
                            .with_span(value.span))
                    }
                }
            }
            SpannedValueKind::Constructor(con)
                if con.path.is_empty() && con.name.get_ref() == "Err" =>
            {
                match con.args.as_slice() {
                    [inner] => E::parse_spanned_fln(inner)
                        .map(Err)
                        .map_err(|e| e.in_arg(0)),
                    _ => {
                        Err(DecodeError::new("`Err` expects exactly 1 argument")
                            .with_span(value.span))
                    }
                }
            }
            SpannedValueKind::Constructor(con) => Err(DecodeError::new(format!(
                "unexpected constructor `{}`",
                con.full_name()
            ))
            .with_expected(["constructor `Ok`", "constructor `Err`"])
            .with_span(value.span)),
            _ => Err(DecodeError::unexpected_spanned_any(
                value,
                ["constructor `Ok`", "constructor `Err`"],
            )),
        }
    }

    fn parse_spanned_fln_all(value: &SpannedValue) -> Result<Self, DecodeErrors> {
        if let SpannedValueKind::Constructor(con) = &value.kind
            && con.path.is_empty()
        {
            if con.name.get_ref() == "Ok" {
                return match con.args.as_slice() {
                    [inner] => T::parse_spanned_fln_all(inner)
                        .map(Ok)
                        .map_err(|errs| errs.in_arg(0)),
                    _ => Err(DecodeErrors::from(
                        DecodeError::new("`Ok` expects exactly 1 argument").with_span(value.span),
                    )),
                };
            }
            if con.name.get_ref() == "Err" {
                return match con.args.as_slice() {
                    [inner] => E::parse_spanned_fln_all(inner)
                        .map(Err)
                        .map_err(|errs| errs.in_arg(0)),
                    _ => Err(DecodeErrors::from(
                        DecodeError::new("`Err` expects exactly 1 argument").with_span(value.span),
                    )),
                };
            }
        }
        Self::parse_spanned_fln(value).map_err(DecodeErrors::from)
    }
}

fn decode_spanned_list_items_all<T: FromSpannedFln, C: FromIterator<T>>(
    items: &[SpannedValue],
) -> Result<C, DecodeErrors> {
    let mut out = Vec::with_capacity(items.len());
    let mut errs = Vec::new();
    for (i, item) in items.iter().enumerate() {
        match T::parse_spanned_fln_all(item) {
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

fn decode_spanned_list_items<T: FromSpannedFln, C: FromIterator<T>>(
    items: &[SpannedValue],
) -> DecodeResult<C> {
    items
        .iter()
        .enumerate()
        .map(|(i, item)| T::parse_spanned_fln(item).map_err(|e| e.in_index(i)))
        .collect()
}

fn decode_spanned_set<T: FromSpannedFln, C: FromIterator<T>>(
    value: &SpannedValue,
) -> DecodeResult<C> {
    match &value.kind {
        SpannedValueKind::Constructor(con)
            if con.path.is_empty() && con.name.get_ref() == "Set" =>
        {
            match con.args.as_slice() {
                [list] => with_spanned_list(list, decode_spanned_list_items),
                _ => {
                    Err(DecodeError::new("`Set` expects a single list argument")
                        .with_span(value.span))
                }
            }
        }
        SpannedValueKind::List(items) => decode_spanned_list_items(items),
        _ => Err(DecodeError::unexpected_spanned_any(
            value,
            ["constructor `Set`", "list"],
        )),
    }
}

fn decode_spanned_set_all<T: FromSpannedFln, C: FromIterator<T>>(
    value: &SpannedValue,
) -> Result<C, DecodeErrors> {
    if let SpannedValueKind::Constructor(con) = &value.kind
        && con.path.is_empty()
        && con.name.get_ref() == "Set"
    {
        return match con.args.as_slice() {
            [list] => match &list.kind {
                SpannedValueKind::List(items) => decode_spanned_list_items_all(items),
                _ => Err(DecodeErrors::from(DecodeError::unexpected_spanned(
                    list, "list",
                ))),
            },
            _ => Err(DecodeErrors::from(
                DecodeError::new("`Set` expects a single list argument").with_span(value.span),
            )),
        };
    }
    if let SpannedValueKind::List(items) = &value.kind {
        return decode_spanned_list_items_all(items);
    }
    Err(DecodeErrors::from(DecodeError::unexpected_spanned_any(
        value,
        ["constructor `Set`", "list"],
    )))
}

impl<T: FromSpannedFln, const N: usize> FromSpannedFln for [T; N] {
    fn parse_spanned_fln(value: &SpannedValue) -> DecodeResult<Self> {
        with_spanned_list(value, |items| {
            if items.len() != N {
                return Err(DecodeError::new(format!(
                    "expected list of length {N}, got {}",
                    items.len()
                ))
                .with_span(value.span));
            }
            let decoded: Vec<T> = decode_spanned_list_items(items)?;
            decoded.try_into().map_err(|_| {
                DecodeError::new(format!("expected list of length {N}")).with_span(value.span)
            })
        })
    }

    fn parse_spanned_fln_all(value: &SpannedValue) -> Result<Self, DecodeErrors> {
        match &value.kind {
            SpannedValueKind::List(items) => {
                if items.len() != N {
                    return Err(DecodeErrors::from(
                        DecodeError::new(format!(
                            "expected list of length {N}, got {}",
                            items.len()
                        ))
                        .with_span(value.span),
                    ));
                }
                let decoded: Vec<T> = decode_spanned_list_items_all(items)?;
                decoded.try_into().map_err(|_| {
                    DecodeErrors::from(
                        DecodeError::new(format!("expected list of length {N}"))
                            .with_span(value.span),
                    )
                })
            }
            _ => Err(DecodeErrors::from(DecodeError::unexpected_spanned(
                value, "list",
            ))),
        }
    }
}

impl<T: FromSpannedFln> FromSpannedFln for Vec<T> {
    fn parse_spanned_fln(value: &SpannedValue) -> DecodeResult<Self> {
        with_spanned_list(value, decode_spanned_list_items)
    }

    fn parse_spanned_fln_all(value: &SpannedValue) -> Result<Self, DecodeErrors> {
        match &value.kind {
            SpannedValueKind::List(items) => decode_spanned_list_items_all(items),
            _ => Err(DecodeErrors::from(DecodeError::unexpected_spanned(
                value, "list",
            ))),
        }
    }
}

impl<T: FromSpannedFln> FromSpannedFln for LinkedList<T> {
    fn parse_spanned_fln(value: &SpannedValue) -> DecodeResult<Self> {
        with_spanned_list(value, decode_spanned_list_items)
    }

    fn parse_spanned_fln_all(value: &SpannedValue) -> Result<Self, DecodeErrors> {
        match &value.kind {
            SpannedValueKind::List(items) => decode_spanned_list_items_all(items),
            _ => Err(DecodeErrors::from(DecodeError::unexpected_spanned(
                value, "list",
            ))),
        }
    }
}

impl<T: FromSpannedFln> FromSpannedFln for VecDeque<T> {
    fn parse_spanned_fln(value: &SpannedValue) -> DecodeResult<Self> {
        with_spanned_list(value, decode_spanned_list_items)
    }

    fn parse_spanned_fln_all(value: &SpannedValue) -> Result<Self, DecodeErrors> {
        match &value.kind {
            SpannedValueKind::List(items) => decode_spanned_list_items_all(items),
            _ => Err(DecodeErrors::from(DecodeError::unexpected_spanned(
                value, "list",
            ))),
        }
    }
}

impl<T: FromSpannedFln + Ord> FromSpannedFln for BTreeSet<T> {
    fn parse_spanned_fln(value: &SpannedValue) -> DecodeResult<Self> {
        decode_spanned_set(value)
    }

    fn parse_spanned_fln_all(value: &SpannedValue) -> Result<Self, DecodeErrors> {
        decode_spanned_set_all(value)
    }
}

impl<T: FromSpannedFln + Eq + Hash, S: BuildHasher + Default> FromSpannedFln for HashSet<T, S> {
    fn parse_spanned_fln(value: &SpannedValue) -> DecodeResult<Self> {
        decode_spanned_set(value)
    }

    fn parse_spanned_fln_all(value: &SpannedValue) -> Result<Self, DecodeErrors> {
        decode_spanned_set_all(value)
    }
}

fn decode_spanned_pair_list<K: FromSpannedFln, V: FromSpannedFln, C: FromIterator<(K, V)>>(
    value: &SpannedValue,
) -> DecodeResult<C> {
    with_spanned_list(value, decode_spanned_list_items::<(K, V), C>)
}

fn decode_spanned_map_entries<K: FromSpannedFln, V: FromSpannedFln, C: FromIterator<(K, V)>>(
    value: &SpannedValue,
) -> DecodeResult<C> {
    match &value.kind {
        SpannedValueKind::Constructor(con)
            if con.path.is_empty() && con.name.get_ref() == "Map" =>
        {
            match con.args.as_slice() {
                [list] => decode_spanned_pair_list(list),
                _ => {
                    Err(DecodeError::new("`Map` expects a single list argument")
                        .with_span(value.span))
                }
            }
        }
        SpannedValueKind::List(items) => decode_spanned_list_items::<(K, V), C>(items),
        SpannedValueKind::Record(fields) => fields
            .iter()
            .map(|field| {
                let key_val = SpannedValue::new(
                    SpannedValueKind::string(field.name.get_ref().clone()),
                    field.name.span(),
                );
                let k = K::parse_spanned_fln(&key_val).map_err(|e| {
                    e.with_span_if_missing(field.name.span())
                        .in_field(field.name.get_ref().clone())
                })?;
                let v = V::parse_spanned_fln(&field.value).map_err(|e| {
                    e.with_span_if_missing(field.value.span)
                        .in_field(field.name.get_ref().clone())
                })?;
                Ok((k, v))
            })
            .collect(),
        _ => Err(DecodeError::unexpected_spanned_any(
            value,
            ["constructor `Map`", "list", "record"],
        )),
    }
}

fn decode_spanned_map_entries_all<K: FromSpannedFln, V: FromSpannedFln, C: FromIterator<(K, V)>>(
    value: &SpannedValue,
) -> Result<C, DecodeErrors> {
    if let SpannedValueKind::Constructor(con) = &value.kind
        && con.path.is_empty()
        && con.name.get_ref() == "Map"
    {
        return match con.args.as_slice() {
            [list] => match &list.kind {
                SpannedValueKind::List(items) => decode_spanned_list_items_all::<(K, V), C>(items),
                _ => Err(DecodeErrors::from(DecodeError::unexpected_spanned(
                    list, "list",
                ))),
            },
            _ => Err(DecodeErrors::from(
                DecodeError::new("`Map` expects a single list argument").with_span(value.span),
            )),
        };
    }
    if let SpannedValueKind::List(items) = &value.kind {
        return decode_spanned_list_items_all::<(K, V), C>(items);
    }
    if let SpannedValueKind::Record(fields) = &value.kind {
        let mut out = Vec::with_capacity(fields.len());
        let mut errs = Vec::new();
        for field in fields {
            let field_name = field.name.get_ref();
            let key_val = SpannedValue::new(
                SpannedValueKind::string(field_name.clone()),
                field.name.span(),
            );
            let k_res = K::parse_spanned_fln_all(&key_val).map_err(|es| {
                es.with_span_if_missing(field.name.span())
                    .in_field(field_name.clone())
            });
            let v_res = V::parse_spanned_fln_all(&field.value).map_err(|es| {
                es.with_span_if_missing(field.value.span)
                    .in_field(field_name.clone())
            });
            match (k_res, v_res) {
                (Ok(k), Ok(v)) => out.push((k, v)),
                (kr, vr) => {
                    if let Err(es) = kr {
                        errs.extend(es);
                    }
                    if let Err(es) = vr {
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
    decode_spanned_map_entries(value).map_err(DecodeErrors::from)
}

impl<K: FromSpannedFln + Ord, V: FromSpannedFln> FromSpannedFln for BTreeMap<K, V> {
    fn parse_spanned_fln(value: &SpannedValue) -> DecodeResult<Self> {
        decode_spanned_map_entries(value)
    }

    fn parse_spanned_fln_all(value: &SpannedValue) -> Result<Self, DecodeErrors> {
        decode_spanned_map_entries_all(value)
    }
}

impl<K: FromSpannedFln + Eq + Hash, V: FromSpannedFln, S: BuildHasher + Default> FromSpannedFln
    for HashMap<K, V, S>
{
    fn parse_spanned_fln(value: &SpannedValue) -> DecodeResult<Self> {
        decode_spanned_map_entries(value)
    }

    fn parse_spanned_fln_all(value: &SpannedValue) -> Result<Self, DecodeErrors> {
        decode_spanned_map_entries_all(value)
    }
}

macro_rules! impl_tuple_from_spanned_fln {
    ($($len:literal => ($($ty:ident : $var:ident : $idx:literal),+ $(,)?)),+ $(,)?) => {
        $(
            impl<$($ty: FromSpannedFln),+> FromSpannedFln for ($($ty,)+) {
                fn parse_spanned_fln(value: &SpannedValue) -> DecodeResult<Self> {
                    with_spanned_tuple(value, |items| match items {
                        [$($var),+] => Ok(($($ty::parse_spanned_fln($var).map_err(|e| e.in_index($idx))?,)+)),
                        _ => Err(DecodeError::new(concat!("tuple of size ", stringify!($len), " expected")).with_span(value.span)),
                    })
                }

                fn parse_spanned_fln_all(value: &SpannedValue) -> Result<Self, DecodeErrors> {
                    match &value.kind {
                        SpannedValueKind::Tuple(items) => match items.as_slice() {
                            [$($var),+] => {
                                let mut errs = Vec::new();
                                $(
                                    let $var = match $ty::parse_spanned_fln_all($var) {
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
                            _ => Err(DecodeErrors::from(
                                DecodeError::new(concat!("tuple of size ", stringify!($len), " expected"))
                                    .with_span(value.span),
                            )),
                        },
                        _ => Err(DecodeErrors::from(DecodeError::unexpected_spanned(value, "tuple"))),
                    }
                }
            }
        )+
    };
}

impl_tuple_from_spanned_fln!(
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

#[cfg(feature = "uuid")]
impl FromSpannedFln for Uuid {
    fn parse_spanned_fln(value: &SpannedValue) -> DecodeResult<Self> {
        match &value.kind {
            SpannedValueKind::Constructor(con)
                if con.path.is_empty() && con.name.get_ref() == "Uuid" =>
            {
                match con.args.as_slice() {
                    [arg] => match &arg.kind {
                        SpannedValueKind::String { value: s, .. } => {
                            parse_uuid(s).map_err(|e| e.with_span(arg.span).in_arg(0))
                        }
                        _ => Err(DecodeError::unexpected_spanned(arg, "string").in_arg(0)),
                    },
                    _ => Err(DecodeError::new("`Uuid` expects a single string argument")
                        .with_span(value.span)),
                }
            }
            SpannedValueKind::String { value: s, .. } => {
                parse_uuid(s).map_err(|e| e.with_span(value.span))
            }
            _ => Err(DecodeError::unexpected_spanned_any(
                value,
                ["constructor `Uuid`", "string"],
            )),
        }
    }
}

#[cfg(feature = "chrono")]
impl FromSpannedFln for DateTime<Utc> {
    fn parse_spanned_fln(value: &SpannedValue) -> DecodeResult<Self> {
        match &value.kind {
            SpannedValueKind::Constructor(con)
                if con.path.is_empty() && con.name.get_ref() == "Instant" =>
            {
                match con.args.as_slice() {
                    [arg] => match &arg.kind {
                        SpannedValueKind::String { value: s, .. } => {
                            parse_utc_inst(s).map_err(|e| e.with_span(arg.span).in_arg(0))
                        }
                        _ => Err(DecodeError::unexpected_spanned(arg, "string").in_arg(0)),
                    },
                    _ => Err(
                        DecodeError::new("`Instant` expects a single string argument")
                            .with_span(value.span),
                    ),
                }
            }
            SpannedValueKind::String { value: s, .. } => {
                parse_utc_inst(s).map_err(|e| e.with_span(value.span))
            }
            _ => Err(DecodeError::unexpected_spanned_any(
                value,
                ["constructor `Instant`", "string"],
            )),
        }
    }
}

macro_rules! impl_from_spanned_fln_nonzero {
    ($(($nz:ty, $prim:ty)),+ $(,)?) => {
        $(
            impl FromSpannedFln for $nz {
                fn parse_spanned_fln(value: &SpannedValue) -> DecodeResult<Self> {
                    let raw = <$prim>::parse_spanned_fln(value)?;
                    Self::new(raw).ok_or_else(|| {
                        DecodeError::new(concat!("expected non-zero `", stringify!($prim), "`"))
                            .with_span(value.span)
                    })
                }
            }
        )+
    };
}

impl_from_spanned_fln_nonzero!(
    (NonZeroI8, i8),
    (NonZeroI16, i16),
    (NonZeroI32, i32),
    (NonZeroI64, i64),
    (NonZeroI128, i128),
    (NonZeroIsize, isize),
    (NonZeroU8, u8),
    (NonZeroU16, u16),
    (NonZeroU32, u32),
    (NonZeroU64, u64),
    (NonZeroU128, u128),
    (NonZeroUsize, usize),
);

macro_rules! impl_from_spanned_fln_from_str {
    ($(($ty:ty, $label:literal)),+ $(,)?) => {
        $(
            impl FromSpannedFln for $ty {
                fn parse_spanned_fln(value: &SpannedValue) -> DecodeResult<Self> {
                    match &value.kind {
                        SpannedValueKind::String { value: s, .. } => {
                            s.parse::<Self>().map_err(|_| {
                                DecodeError::new(format!("invalid {}: {s:?}", $label))
                                    .with_span(value.span)
                            })
                        }
                        _ => Err(DecodeError::unexpected_spanned(value, "string")),
                    }
                }
            }
        )+
    };
}

impl_from_spanned_fln_from_str!(
    (IpAddr, "IP address"),
    (Ipv4Addr, "IPv4 address"),
    (Ipv6Addr, "IPv6 address"),
    (SocketAddr, "socket address"),
    (SocketAddrV4, "IPv4 socket address"),
    (SocketAddrV6, "IPv6 socket address"),
);

// ---------------------------------------------------------------------------
// Standard FlattenFromSpannedFln implementations
// ---------------------------------------------------------------------------

impl<T: FlattenFromSpannedFln> FlattenFromSpannedFln for Option<T> {
    const DENY_UNKNOWN_FIELDS: bool = false;
    const IS_CATCH_ALL: bool = T::IS_CATCH_ALL;

    fn deny_unknown_fields(&self) -> bool {
        self.as_ref().is_some_and(T::deny_unknown_fields)
    }

    fn has_any_field(dec: &SpannedRecordDecoder<'_>) -> bool {
        T::has_any_field(dec)
    }

    fn parse_flattened_spanned(dec: &mut SpannedRecordDecoder<'_>) -> DecodeResult<Self> {
        if T::has_any_field(dec) {
            T::parse_flattened_spanned(dec).map(Some)
        } else {
            Ok(None)
        }
    }

    fn parse_flattened_spanned_all(
        dec: &mut SpannedRecordDecoder<'_>,
    ) -> Result<Self, DecodeErrors> {
        if T::has_any_field(dec) {
            T::parse_flattened_spanned_all(dec).map(Some)
        } else {
            Ok(None)
        }
    }
}

impl<T: FlattenFromSpannedFln> FlattenFromSpannedFln for Box<T> {
    const DENY_UNKNOWN_FIELDS: bool = T::DENY_UNKNOWN_FIELDS;
    const IS_CATCH_ALL: bool = T::IS_CATCH_ALL;

    fn deny_unknown_fields(&self) -> bool {
        (**self).deny_unknown_fields()
    }

    fn has_any_field(dec: &SpannedRecordDecoder<'_>) -> bool {
        T::has_any_field(dec)
    }

    fn parse_flattened_spanned(dec: &mut SpannedRecordDecoder<'_>) -> DecodeResult<Self> {
        T::parse_flattened_spanned(dec).map(Self::new)
    }

    fn parse_flattened_spanned_all(
        dec: &mut SpannedRecordDecoder<'_>,
    ) -> Result<Self, DecodeErrors> {
        T::parse_flattened_spanned_all(dec).map(Self::new)
    }
}

impl<T: FlattenFromSpannedFln> FlattenFromSpannedFln for Arc<T> {
    const DENY_UNKNOWN_FIELDS: bool = T::DENY_UNKNOWN_FIELDS;
    const IS_CATCH_ALL: bool = T::IS_CATCH_ALL;

    fn deny_unknown_fields(&self) -> bool {
        (**self).deny_unknown_fields()
    }

    fn has_any_field(dec: &SpannedRecordDecoder<'_>) -> bool {
        T::has_any_field(dec)
    }

    fn parse_flattened_spanned(dec: &mut SpannedRecordDecoder<'_>) -> DecodeResult<Self> {
        T::parse_flattened_spanned(dec).map(Self::new)
    }

    fn parse_flattened_spanned_all(
        dec: &mut SpannedRecordDecoder<'_>,
    ) -> Result<Self, DecodeErrors> {
        T::parse_flattened_spanned_all(dec).map(Self::new)
    }
}

impl<T: FlattenFromSpannedFln> FlattenFromSpannedFln for Rc<T> {
    const DENY_UNKNOWN_FIELDS: bool = T::DENY_UNKNOWN_FIELDS;
    const IS_CATCH_ALL: bool = T::IS_CATCH_ALL;

    fn deny_unknown_fields(&self) -> bool {
        (**self).deny_unknown_fields()
    }

    fn has_any_field(dec: &SpannedRecordDecoder<'_>) -> bool {
        T::has_any_field(dec)
    }

    fn parse_flattened_spanned(dec: &mut SpannedRecordDecoder<'_>) -> DecodeResult<Self> {
        T::parse_flattened_spanned(dec).map(Self::new)
    }

    fn parse_flattened_spanned_all(
        dec: &mut SpannedRecordDecoder<'_>,
    ) -> Result<Self, DecodeErrors> {
        T::parse_flattened_spanned_all(dec).map(Self::new)
    }
}

impl<T: FlattenFromSpannedFln> FlattenFromSpannedFln for Spanned<T> {
    const DENY_UNKNOWN_FIELDS: bool = T::DENY_UNKNOWN_FIELDS;
    const IS_CATCH_ALL: bool = T::IS_CATCH_ALL;

    fn deny_unknown_fields(&self) -> bool {
        self.get_ref().deny_unknown_fields()
    }

    fn has_any_field(dec: &SpannedRecordDecoder<'_>) -> bool {
        T::has_any_field(dec)
    }

    fn parse_flattened_spanned(dec: &mut SpannedRecordDecoder<'_>) -> DecodeResult<Self> {
        let span = dec.span();
        T::parse_flattened_spanned(dec).map(|inner| Self::new(inner, span))
    }

    fn parse_flattened_spanned_all(
        dec: &mut SpannedRecordDecoder<'_>,
    ) -> Result<Self, DecodeErrors> {
        let span = dec.span();
        T::parse_flattened_spanned_all(dec).map(|inner| Self::new(inner, span))
    }
}

impl<V: FromSpannedFln> FlattenFromSpannedFln for BTreeMap<String, V> {
    const IS_CATCH_ALL: bool = true;

    fn has_any_field(dec: &SpannedRecordDecoder<'_>) -> bool {
        !dec.remaining_fields().is_empty()
    }

    fn parse_flattened_spanned(dec: &mut SpannedRecordDecoder<'_>) -> DecodeResult<Self> {
        let mut out = Self::new();
        for field in dec.take_remaining_fields() {
            let key = field.name.get_ref();
            let val = V::parse_spanned_fln(&field.value).map_err(|e| {
                e.with_span_if_missing(field.value.span)
                    .in_field(key.clone())
            })?;
            out.insert(key.clone(), val);
        }
        Ok(out)
    }

    fn parse_flattened_spanned_all(
        dec: &mut SpannedRecordDecoder<'_>,
    ) -> Result<Self, DecodeErrors> {
        let mut out = Self::new();
        let mut errs = Vec::new();
        for field in dec.take_remaining_fields() {
            let key = field.name.get_ref();
            match V::parse_spanned_fln_all(&field.value) {
                Ok(val) => {
                    out.insert(key.clone(), val);
                }
                Err(es) => {
                    errs.extend(
                        es.with_span_if_missing(field.value.span)
                            .in_field(key.clone()),
                    );
                }
            }
        }
        if errs.is_empty() {
            Ok(out)
        } else {
            Err(DecodeErrors::new(errs))
        }
    }
}

impl<V: FromSpannedFln, S: BuildHasher + Default> FlattenFromSpannedFln for HashMap<String, V, S> {
    const IS_CATCH_ALL: bool = true;

    fn has_any_field(dec: &SpannedRecordDecoder<'_>) -> bool {
        !dec.remaining_fields().is_empty()
    }

    fn parse_flattened_spanned(dec: &mut SpannedRecordDecoder<'_>) -> DecodeResult<Self> {
        let mut out = Self::default();
        for field in dec.take_remaining_fields() {
            let key = field.name.get_ref();
            let val = V::parse_spanned_fln(&field.value).map_err(|e| {
                e.with_span_if_missing(field.value.span)
                    .in_field(key.clone())
            })?;
            out.insert(key.clone(), val);
        }
        Ok(out)
    }

    fn parse_flattened_spanned_all(
        dec: &mut SpannedRecordDecoder<'_>,
    ) -> Result<Self, DecodeErrors> {
        let mut out = Self::default();
        let mut errs = Vec::new();
        for field in dec.take_remaining_fields() {
            let key = field.name.get_ref();
            match V::parse_spanned_fln_all(&field.value) {
                Ok(val) => {
                    out.insert(key.clone(), val);
                }
                Err(es) => {
                    errs.extend(
                        es.with_span_if_missing(field.value.span)
                            .in_field(key.clone()),
                    );
                }
            }
        }
        if errs.is_empty() {
            Ok(out)
        } else {
            Err(DecodeErrors::new(errs))
        }
    }
}

impl<V: FromSpannedFln> FlattenFromSpannedFln for BTreeMap<Spanned<String>, V> {
    const IS_CATCH_ALL: bool = true;

    fn has_any_field(dec: &SpannedRecordDecoder<'_>) -> bool {
        !dec.remaining_fields().is_empty()
    }

    fn parse_flattened_spanned(dec: &mut SpannedRecordDecoder<'_>) -> DecodeResult<Self> {
        let mut out = Self::new();
        for field in dec.take_remaining_fields() {
            let key = field.name.get_ref();
            let val = V::parse_spanned_fln(&field.value).map_err(|e| {
                e.with_span_if_missing(field.value.span)
                    .in_field(key.clone())
            })?;
            out.insert(field.name.clone(), val);
        }
        Ok(out)
    }

    fn parse_flattened_spanned_all(
        dec: &mut SpannedRecordDecoder<'_>,
    ) -> Result<Self, DecodeErrors> {
        let mut out = Self::new();
        let mut errs = Vec::new();
        for field in dec.take_remaining_fields() {
            let key = field.name.get_ref();
            match V::parse_spanned_fln_all(&field.value) {
                Ok(val) => {
                    out.insert(field.name.clone(), val);
                }
                Err(es) => {
                    errs.extend(
                        es.with_span_if_missing(field.value.span)
                            .in_field(key.clone()),
                    );
                }
            }
        }
        if errs.is_empty() {
            Ok(out)
        } else {
            Err(DecodeErrors::new(errs))
        }
    }
}

impl<V: FromSpannedFln, S: BuildHasher + Default> FlattenFromSpannedFln
    for HashMap<Spanned<String>, V, S>
{
    const IS_CATCH_ALL: bool = true;

    fn has_any_field(dec: &SpannedRecordDecoder<'_>) -> bool {
        !dec.remaining_fields().is_empty()
    }

    fn parse_flattened_spanned(dec: &mut SpannedRecordDecoder<'_>) -> DecodeResult<Self> {
        let mut out = Self::default();
        for field in dec.take_remaining_fields() {
            let key = field.name.get_ref();
            let val = V::parse_spanned_fln(&field.value).map_err(|e| {
                e.with_span_if_missing(field.value.span)
                    .in_field(key.clone())
            })?;
            out.insert(field.name.clone(), val);
        }
        Ok(out)
    }

    fn parse_flattened_spanned_all(
        dec: &mut SpannedRecordDecoder<'_>,
    ) -> Result<Self, DecodeErrors> {
        let mut out = Self::default();
        let mut errs = Vec::new();
        for field in dec.take_remaining_fields() {
            let key = field.name.get_ref();
            match V::parse_spanned_fln_all(&field.value) {
                Ok(val) => {
                    out.insert(field.name.clone(), val);
                }
                Err(es) => {
                    errs.extend(
                        es.with_span_if_missing(field.value.span)
                            .in_field(key.clone()),
                    );
                }
            }
        }
        if errs.is_empty() {
            Ok(out)
        } else {
            Err(DecodeErrors::new(errs))
        }
    }
}

impl FlattenFromSpannedFln for SpannedValue {
    const IS_CATCH_ALL: bool = true;

    fn has_any_field(dec: &SpannedRecordDecoder<'_>) -> bool {
        !dec.remaining_fields().is_empty()
    }

    fn parse_flattened_spanned(dec: &mut SpannedRecordDecoder<'_>) -> DecodeResult<Self> {
        let span = dec.span();
        let fields = dec.take_remaining_fields().into_iter().cloned().collect();
        Ok(Self::new(SpannedValueKind::Record(fields), span))
    }
}

impl FlattenFromSpannedFln for Value {
    const IS_CATCH_ALL: bool = true;

    fn has_any_field(dec: &SpannedRecordDecoder<'_>) -> bool {
        !dec.remaining_fields().is_empty()
    }

    fn parse_flattened_spanned(dec: &mut SpannedRecordDecoder<'_>) -> DecodeResult<Self> {
        let map = dec
            .take_remaining_fields()
            .into_iter()
            .map(|f| (f.name.get_ref().clone(), f.value.to_value()))
            .collect();
        Ok(Self::Record(map))
    }
}
