//! Optional `serde` integration for FLN (`feature = "serde"`).
//!
//! Converts any `serde::Serialize` / `serde::Deserialize` Rust value to and from
//! FLN ASTs ([`Value`], [`SpannedValue`]) and FLN text.
//!
//! # Data model mapping
//!
//! - Primitives map directly to FLN `()`, `bool`, integers, finite `Float`,
//!   `char` literals (`'c'`, while decoding also accepts legacy 1-character
//!   strings), and strings (`&[u8]` encodes as a list of byte integers, `u128`
//!   beyond `u64::MAX` as `BigInt`).
//! - `Option<T>` encodes as `None` / `Some x`; deserialization accepts `None`,
//!   `Some x`, and bare `x` values (allowing TOML-style optional config fields).
//! - Structs encode as FLN records `{ field = value; ... }` (validating each
//!   field name against Flick record label rules).
//! - Maps encode as FLN records when all keys are unique valid record field
//!   names (so `#[serde(flatten)]` and string-keyed config tables render as
//!   records), and fall back to `Map [(k, v), ...]` for arbitrary or non-string
//!   keys.
//! - Enums with `PascalCase` (or `Mod.Variant`) names encode as native Flick
//!   constructors (`Unit`, `Newtype x`, `Tuple a b`, `Struct { ... }`);
//!   lowercase/kebab-case renamed variants encode as strings or single-entry
//!   records/maps.
//! - Deserializing with [`from_spanned_str`] or [`from_spanned_value`] attaches
//!   source byte [`Span`]s and [`PathSegment`] trails to errors and populates
//!   [`Spanned<T>`](crate::Spanned) fields and map keys.
//!
//! # Examples
//!
//! ```
//! use fln::Spanned;
//! use fln::serde::{from_spanned_str, to_string};
//! use serde::{Deserialize, Serialize};
//!
//! #[derive(Debug, PartialEq, Eq, Serialize, Deserialize)]
//! #[serde(deny_unknown_fields)]
//! struct Config {
//!     host: Spanned<String>,
//!     port: u16,
//! }
//!
//! let src = r#"{ host = "localhost"; port = 8080 }"#;
//! let cfg: Config = from_spanned_str("config.fln", src)?;
//! assert_eq!(cfg.host.get_ref(), "localhost");
//! assert_eq!(&src[cfg.host.span().range()], "\"localhost\"");
//! assert_eq!(to_string(&cfg)?, src);
//! # Ok::<(), fln::Error>(())
//! ```

mod de;
mod de_spanned;
mod ser;

use std::error::Error as StdError;
use std::fmt;

use fln_ast::{
    LayoutOptions, ParseLimits, RenderMode, Span, SpannedValue, Value, parse_spanned,
    parse_spanned_with_limits, parse_text, parse_text_with_limits, render_diagnostic,
    try_pretty_text, try_render_text,
};
use serde::Serialize;
use serde::de::{Deserialize, DeserializeOwned, Error as DeError};
use serde::ser::Error as SerError;

use crate::error::{DecodeError, Error, Errors, PathSegment, format_path_into};

pub use de::ValueDeserializer;
pub use de_spanned::SpannedValueDeserializer;
pub use ser::Serializer;

/// Error returned when serializing or deserializing via [`crate::serde`].
///
/// Carries the failure message together with an optional source [`Span`] (when
/// deserializing from [`SpannedValue`]) and a [`PathSegment`] trail from the
/// root value to the failing node.
#[derive(Debug, Clone, PartialEq, Eq)]
#[must_use]
pub struct SerdeError {
    message: String,
    span: Option<Span>,
    path: Vec<PathSegment>,
}

impl SerdeError {
    /// Creates a new `SerdeError` with no span or path.
    pub fn new(message: impl Into<String>) -> Self {
        Self {
            message: message.into(),
            span: None,
            path: Vec::new(),
        }
    }

    /// Returns the primary error message.
    pub fn message(&self) -> &str {
        &self.message
    }

    /// Returns the source byte span, if deserialized from a [`SpannedValue`].
    pub const fn span(&self) -> Option<Span> {
        self.span
    }

    /// Returns the structural path from root to offending node.
    pub fn path(&self) -> &[PathSegment] {
        &self.path
    }

    /// Sets or replaces the source span on this error.
    pub const fn with_span(mut self, span: Span) -> Self {
        self.span = Some(span);
        self
    }

    /// Sets the source span only if none is currently recorded.
    pub const fn with_span_if_missing(mut self, span: Span) -> Self {
        if self.span.is_none() {
            self.span = Some(span);
        }
        self
    }

    /// Prepends an arbitrary [`PathSegment`] to the error's path.
    pub fn push_path(mut self, segment: PathSegment) -> Self {
        self.path.insert(0, segment);
        self
    }

    /// Prepends a [`PathSegment::Field`] to the error's path.
    pub fn in_field(self, field: impl Into<String>) -> Self {
        self.push_path(PathSegment::Field(field.into()))
    }

    /// Prepends a [`PathSegment::Index`] to the error's path.
    pub fn in_index(self, index: usize) -> Self {
        self.push_path(PathSegment::Index(index))
    }

    /// Prepends a [`PathSegment::Arg`] to the error's path.
    pub fn in_arg(self, index: usize) -> Self {
        self.push_path(PathSegment::Arg(index))
    }

    /// Prepends a [`PathSegment::Constructor`] to the error's path.
    pub fn in_constructor(self, name: impl Into<String>) -> Self {
        self.push_path(PathSegment::Constructor(name.into()))
    }

    /// Formats this serde error with a highlighted source line snippet when a [`Span`] is present.
    pub fn render(&self, source_name: &str, source: &str) -> String {
        let mut header = String::new();
        if !self.path.is_empty() {
            header.push_str("at ");
            format_path_into(&self.path, &mut header);
            header.push_str(": ");
        }
        header.push_str(&self.message);
        render_diagnostic(source_name, source, self.span, &header, &[])
    }
}

impl fmt::Display for SerdeError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        if !self.path.is_empty() {
            f.write_str("at ")?;
            for (idx, seg) in self.path.iter().enumerate() {
                match seg {
                    PathSegment::Field(name) if idx == 0 => f.write_str(name)?,
                    PathSegment::Field(name) => write!(f, ".{name}")?,
                    PathSegment::Index(i) => write!(f, "[{i}]")?,
                    PathSegment::Arg(i) => write!(f, "#{i}")?,
                    PathSegment::Constructor(name) if idx == 0 => f.write_str(name)?,
                    PathSegment::Constructor(name) => write!(f, "::{name}")?,
                }
            }
            f.write_str(": ")?;
        }
        f.write_str(&self.message)
    }
}

impl StdError for SerdeError {}

impl SerError for SerdeError {
    fn custom<T: fmt::Display>(msg: T) -> Self {
        Self::new(msg.to_string())
    }
}

impl DeError for SerdeError {
    fn custom<T: fmt::Display>(msg: T) -> Self {
        Self::new(msg.to_string())
    }
}

impl From<SerdeError> for DecodeError {
    fn from(err: SerdeError) -> Self {
        let mut out = Self::new(err.message);
        if let Some(span) = err.span {
            out = out.with_span(span);
        }
        for seg in err.path.into_iter().rev() {
            out = out.push_path(seg);
        }
        out
    }
}

impl From<SerdeError> for Error {
    fn from(err: SerdeError) -> Self {
        Self::Decode(DecodeError::from(err))
    }
}

impl From<SerdeError> for Errors {
    fn from(err: SerdeError) -> Self {
        Self::from(DecodeError::from(err))
    }
}

/// Serializes any `T: Serialize` into an FLN [`Value`].
pub fn to_value<T: Serialize + ?Sized>(value: &T) -> Result<Value, SerdeError> {
    value.serialize(Serializer)
}

/// Deserializes any `T: Deserialize<'de>` from an FLN [`Value`], allowing
/// zero-copy borrowing (such as `&'de str`) directly from `value`.
pub fn from_value<'de, T: Deserialize<'de>>(value: &'de Value) -> Result<T, SerdeError> {
    T::deserialize(ValueDeserializer::new(value))
}

/// Deserializes any `T: Deserialize<'de>` from a [`SpannedValue`], populating
/// [`Spanned<U>`](crate::Spanned) fields/keys, allowing zero-copy borrowing,
/// and attaching source [`Span`]s to errors.
pub fn from_spanned_value<'de, T: Deserialize<'de>>(
    value: &'de SpannedValue,
) -> Result<T, SerdeError> {
    T::deserialize(SpannedValueDeserializer::new(value))
}

/// Serializes any `T: Serialize` into single-line FLN text.
pub fn to_string<T: Serialize + ?Sized>(value: &T) -> Result<String, SerdeError> {
    let ast = to_value(value)?;
    try_render_text(&ast, RenderMode::Fln).map_err(|err| SerdeError::new(err.to_string()))
}

/// Serializes any `T: Serialize` into pretty-printed FLN text (80-column default).
pub fn to_string_pretty<T: Serialize + ?Sized>(value: &T) -> Result<String, SerdeError> {
    to_string_with_options(value, LayoutOptions::default())
}

/// Serializes any `T: Serialize` into pretty-printed FLN text with custom [`LayoutOptions`].
pub fn to_string_with_options<T: Serialize + ?Sized>(
    value: &T,
    options: LayoutOptions,
) -> Result<String, SerdeError> {
    let ast = to_value(value)?;
    try_pretty_text(&ast, options, RenderMode::Fln).map_err(|err| SerdeError::new(err.to_string()))
}

/// Serializes any `T: Serialize` into FLN text under [`RenderMode::StrictFlick`],
/// rejecting integers outside `i64::MIN..=u64::MAX` (which require `BigInt`).
pub fn to_string_strict<T: Serialize + ?Sized>(
    value: &T,
    options: LayoutOptions,
) -> Result<String, SerdeError> {
    let ast = to_value(value)?;
    try_pretty_text(&ast, options, RenderMode::StrictFlick)
        .map_err(|err| SerdeError::new(err.to_string()))
}

/// Parses FLN text and deserializes it into `T` via `serde`.
pub fn from_str<T: DeserializeOwned>(source_name: &str, source: &str) -> Result<T, Error> {
    let ast = parse_text(source_name, source)?;
    from_value(&ast).map_err(Error::from)
}

/// Parses FLN text under custom [`ParseLimits`] and deserializes it into `T` via `serde`.
pub fn from_str_with_limits<T: DeserializeOwned>(
    source_name: &str,
    source: &str,
    limits: ParseLimits,
) -> Result<T, Error> {
    let ast = parse_text_with_limits(source_name, source, limits)?;
    from_value(&ast).map_err(Error::from)
}

/// Parses FLN text into a [`SpannedValue`] and deserializes it into `T` via `serde`,
/// populating [`Spanned<U>`](crate::Spanned) fields/keys and attaching source [`Span`]s to errors.
pub fn from_spanned_str<T: DeserializeOwned>(source_name: &str, source: &str) -> Result<T, Error> {
    let ast = parse_spanned(source_name, source)?;
    from_spanned_value(&ast).map_err(Error::from)
}

/// Parses FLN text into a [`SpannedValue`] under custom [`ParseLimits`] and
/// deserializes it into `T` via `serde`.
pub fn from_spanned_str_with_limits<T: DeserializeOwned>(
    source_name: &str,
    source: &str,
    limits: ParseLimits,
) -> Result<T, Error> {
    let ast = parse_spanned_with_limits(source_name, source, limits)?;
    from_spanned_value(&ast).map_err(Error::from)
}
