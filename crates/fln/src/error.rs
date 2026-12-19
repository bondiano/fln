//! Decoding and top-level error types for FLN processing.
//!
//! # Examples
//!
//! [`alt`] merges expected labels across fallback branches:
//!
//! ```
//! use fln::{Value, alt, with_float, with_int};
//!
//! let err = alt(with_int(&Value::Unit, |n| Ok(n as f64)), || {
//!     with_float(&Value::Unit, Ok)
//! })
//! .expect_err("unit is not a number");
//!
//! assert_eq!(err.expected(), &["int", "float"]);
//! assert_eq!(
//!     err.to_string(),
//!     "Unexpected unit\nexpected\n  int, float",
//! );
//! ```

use std::error::Error as StdError;
use std::fmt;
use std::slice::Iter as SliceIter;
use std::vec::IntoIter;

use fln_ast::{
    LineIndex, ParseError, Span, SpannedValue, Value, render_diagnostic,
    render_diagnostic_with_index,
};

/// Result alias returned by [`FromFln`](crate::FromFln),
/// [`FromSpannedFln`](crate::FromSpannedFln), and AST decoder combinators.
pub type DecodeResult<T> = Result<T, DecodeError>;

/// One navigation step in a [`DecodeError`] path from root value to offending leaf.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub enum PathSegment {
    /// Record field access (`field`).
    Field(String),
    /// List or tuple element index (`[0]`).
    Index(usize),
    /// Positional constructor argument index (`#0`).
    Arg(usize),
    /// Constructor name (`App.User`).
    Constructor(String),
}

impl fmt::Display for PathSegment {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Field(name) => write!(f, ".{name}"),
            Self::Index(idx) => write!(f, "[{idx}]"),
            Self::Arg(idx) => write!(f, "#{idx}"),
            Self::Constructor(name) => write!(f, "{name}"),
        }
    }
}

/// Error returned while decoding an FLN AST into a Rust value.
///
/// Carries a primary error message, expected labels accumulated across [`alt`]
/// branches, an optional source [`Span`], and the structural [`PathSegment`]
/// trail from the root document to the failing node.
#[derive(Debug, Clone, PartialEq, Eq)]
#[must_use]
pub struct DecodeError {
    message: String,
    expected: Vec<String>,
    span: Option<Span>,
    path: Vec<PathSegment>,
}

impl DecodeError {
    /// Creates a decoding error with no expected-label list, span, or path.
    pub fn new(message: impl Into<String>) -> Self {
        Self {
            message: message.into(),
            expected: Vec::new(),
            span: None,
            path: Vec::new(),
        }
    }

    /// Creates a decoding error reporting an unexpected AST node kind and one expected label.
    pub fn unexpected(value: &Value, expected_label: impl Into<String>) -> Self {
        Self {
            message: format!("Unexpected {}", value.kind_name()),
            expected: vec![expected_label.into()],
            span: None,
            path: Vec::new(),
        }
    }

    /// Creates a decoding error reporting an unexpected [`SpannedValue`] kind,
    /// attaching its source [`Span`].
    pub fn unexpected_spanned(value: &SpannedValue, expected_label: impl Into<String>) -> Self {
        Self {
            message: format!("Unexpected {}", value.kind_name()),
            expected: vec![expected_label.into()],
            span: Some(value.span),
            path: Vec::new(),
        }
    }

    /// Creates a decoding error reporting an unexpected [`SpannedValue`] kind
    /// and multiple expected labels, attaching its source [`Span`].
    pub fn unexpected_spanned_any<I, S>(value: &SpannedValue, expected_labels: I) -> Self
    where
        I: IntoIterator<Item = S>,
        S: Into<String>,
    {
        Self {
            message: format!("Unexpected {}", value.kind_name()),
            expected: expected_labels.into_iter().map(Into::into).collect(),
            span: Some(value.span),
            path: Vec::new(),
        }
    }

    /// Creates a decoding error reporting an unexpected AST node kind and multiple expected labels.
    pub fn unexpected_any<I, S>(value: &Value, expected_labels: I) -> Self
    where
        I: IntoIterator<Item = S>,
        S: Into<String>,
    {
        Self {
            message: format!("Unexpected {}", value.kind_name()),
            expected: expected_labels.into_iter().map(Into::into).collect(),
            span: None,
            path: Vec::new(),
        }
    }

    /// Returns the primary failure message.
    pub fn message(&self) -> &str {
        &self.message
    }

    /// Returns the accumulated expected labels, if any.
    pub fn expected(&self) -> &[String] {
        &self.expected
    }

    /// Returns the source byte span associated with this error, if decoded from a [`SpannedValue`].
    pub const fn span(&self) -> Option<Span> {
        self.span
    }

    /// Returns the structural path from root to offending node, if recorded.
    pub fn path(&self) -> &[PathSegment] {
        &self.path
    }

    /// Sets or replaces the source byte span on this error.
    pub const fn with_span(mut self, span: Span) -> Self {
        self.span = Some(span);
        self
    }

    /// Sets the source byte span only if none is currently recorded.
    pub const fn with_span_if_missing(mut self, span: Span) -> Self {
        if self.span.is_none() {
            self.span = Some(span);
        }
        self
    }

    /// Prepends a [`PathSegment`] to the error's path (as errors bubble outward).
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

    /// Appends expected labels to this error, deduplicating while preserving order.
    pub fn with_expected<I, S>(mut self, labels: I) -> Self
    where
        I: IntoIterator<Item = S>,
        S: Into<String>,
    {
        for label in labels {
            let text = label.into();
            if !self.expected.contains(&text) {
                self.expected.push(text);
            }
        }
        self
    }

    /// Formats this decoding error with a highlighted source line snippet when a
    /// [`Span`] is attached, including the structural path and expected labels.
    pub fn render(&self, source_name: &str, source: &str) -> String {
        let header = self.render_header();
        render_diagnostic(source_name, source, self.span, &header, &self.expected)
    }

    /// Formats this decoding error with a highlighted source line snippet using a
    /// precomputed [`LineIndex`].
    pub fn render_with_index(&self, source_name: &str, source: &str, index: &LineIndex) -> String {
        let header = self.render_header();
        render_diagnostic_with_index(
            source_name,
            source,
            index,
            self.span,
            &header,
            &self.expected,
        )
    }

    fn render_header(&self) -> String {
        let mut header = String::new();
        if !self.path.is_empty() {
            header.push_str("at ");
            format_path_into(&self.path, &mut header);
            header.push_str(": ");
        }
        header.push_str(&self.message);
        header
    }

    /// Combines two failures from an alternative branch.
    ///
    /// Preserves a deeper inner error (longer structural path) over a shallow
    /// fallback failure, avoids merging expected labels across distinct paths,
    /// and deduplicates accumulated expected labels on matching paths.
    pub fn combine(mut self, other: Self) -> Self {
        if self.path.len() > other.path.len() {
            return self;
        }
        if other.path.len() > self.path.len() || self.path != other.path {
            return other;
        }
        for label in other.expected {
            if !self.expected.contains(&label) {
                self.expected.push(label);
            }
        }
        Self {
            message: other.message,
            expected: self.expected,
            span: other.span.or(self.span),
            path: other.path,
        }
    }
}

pub(crate) fn format_path_into(path: &[PathSegment], out: &mut String) {
    use std::fmt::Write as _;

    for (idx, seg) in path.iter().enumerate() {
        match seg {
            PathSegment::Field(name) if idx == 0 => out.push_str(name),
            PathSegment::Field(name) => {
                let _ = write!(out, ".{name}");
            }
            PathSegment::Index(i) => {
                let _ = write!(out, "[{i}]");
            }
            PathSegment::Arg(i) => {
                let _ = write!(out, "#{i}");
            }
            PathSegment::Constructor(name) if idx == 0 => out.push_str(name),
            PathSegment::Constructor(name) => {
                let _ = write!(out, "::{name}");
            }
        }
    }
}

fn write_path(path: &[PathSegment], f: &mut fmt::Formatter<'_>) -> fmt::Result {
    for (idx, seg) in path.iter().enumerate() {
        match seg {
            PathSegment::Field(name) if idx == 0 => f.write_str(name)?,
            PathSegment::Field(name) => write!(f, ".{name}")?,
            PathSegment::Index(i) => write!(f, "[{i}]")?,
            PathSegment::Arg(i) => write!(f, "#{i}")?,
            PathSegment::Constructor(name) if idx == 0 => f.write_str(name)?,
            PathSegment::Constructor(name) => write!(f, "::{name}")?,
        }
    }
    Ok(())
}

impl fmt::Display for DecodeError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        if !self.path.is_empty() {
            f.write_str("at ")?;
            write_path(&self.path, f)?;
            f.write_str(": ")?;
        }
        if self.expected.is_empty() {
            f.write_str(&self.message)
        } else {
            writeln!(f, "{}", self.message)?;
            writeln!(f, "expected")?;
            write!(f, "  {}", self.expected.join(", "))
        }
    }
}

impl StdError for DecodeError {}

/// Collection of multiple [`DecodeError`] diagnostics gathered across sibling
/// fields or elements.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
#[must_use]
pub struct DecodeErrors {
    errors: Vec<DecodeError>,
}

impl DecodeErrors {
    /// Wraps a list of decoding errors.
    pub const fn new(errors: Vec<DecodeError>) -> Self {
        Self { errors }
    }

    /// Returns the accumulated decoding errors.
    pub fn errors(&self) -> &[DecodeError] {
        &self.errors
    }

    /// Iterates over the accumulated [`DecodeError`]s.
    pub fn iter(&self) -> SliceIter<'_, DecodeError> {
        self.errors.iter()
    }

    /// Consumes this collection and returns the underlying vector.
    pub fn into_vec(self) -> Vec<DecodeError> {
        self.errors
    }

    /// Returns the number of accumulated errors.
    pub fn len(&self) -> usize {
        self.errors.len()
    }

    /// Returns `true` if no errors are present.
    pub fn is_empty(&self) -> bool {
        self.errors.is_empty()
    }

    /// Appends a [`DecodeError`] to this collection.
    pub fn push(&mut self, error: DecodeError) {
        self.errors.push(error);
    }

    /// Prepends an arbitrary [`PathSegment`] to every contained error.
    pub fn push_path(mut self, segment: PathSegment) -> Self {
        if let Some((last, init)) = self.errors.split_last_mut() {
            for err in init {
                err.path.insert(0, segment.clone());
            }
            last.path.insert(0, segment);
        }
        self
    }

    /// Formats every contained error with source line snippets, separated by blank lines.
    pub fn render(&self, source_name: &str, source: &str) -> String {
        if self.errors.is_empty() {
            return String::new();
        }
        let index = LineIndex::new(source);
        self.errors
            .iter()
            .map(|err| err.render_with_index(source_name, source, &index))
            .collect::<Vec<_>>()
            .join("\n\n")
    }

    /// Prepends a [`PathSegment::Field`] to every contained error.
    pub fn in_field(mut self, field: impl Into<String>) -> Self {
        let name = field.into();
        for err in &mut self.errors {
            err.path.insert(0, PathSegment::Field(name.clone()));
        }
        self
    }

    /// Prepends a [`PathSegment::Index`] to every contained error.
    pub fn in_index(mut self, index: usize) -> Self {
        for err in &mut self.errors {
            err.path.insert(0, PathSegment::Index(index));
        }
        self
    }

    /// Prepends a [`PathSegment::Arg`] to every contained error.
    pub fn in_arg(mut self, index: usize) -> Self {
        for err in &mut self.errors {
            err.path.insert(0, PathSegment::Arg(index));
        }
        self
    }

    /// Prepends a [`PathSegment::Constructor`] to every contained error.
    pub fn in_constructor(mut self, name: impl Into<String>) -> Self {
        let label = name.into();
        for err in &mut self.errors {
            err.path.insert(0, PathSegment::Constructor(label.clone()));
        }
        self
    }

    /// Sets `span` on every contained error that does not already carry one.
    pub fn with_span_if_missing(mut self, span: Span) -> Self {
        for err in &mut self.errors {
            if err.span.is_none() {
                err.span = Some(span);
            }
        }
        self
    }
}

impl From<DecodeError> for DecodeErrors {
    fn from(err: DecodeError) -> Self {
        Self::new(vec![err])
    }
}

impl Extend<DecodeError> for DecodeErrors {
    fn extend<T: IntoIterator<Item = DecodeError>>(&mut self, iter: T) {
        self.errors.extend(iter);
    }
}

impl FromIterator<DecodeError> for DecodeErrors {
    fn from_iter<T: IntoIterator<Item = DecodeError>>(iter: T) -> Self {
        Self::new(iter.into_iter().collect())
    }
}

impl IntoIterator for DecodeErrors {
    type Item = DecodeError;
    type IntoIter = IntoIter<DecodeError>;

    fn into_iter(self) -> Self::IntoIter {
        self.errors.into_iter()
    }
}

impl<'a> IntoIterator for &'a DecodeErrors {
    type Item = &'a DecodeError;
    type IntoIter = SliceIter<'a, DecodeError>;

    fn into_iter(self) -> Self::IntoIter {
        self.errors.iter()
    }
}

impl fmt::Display for DecodeErrors {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        for (idx, err) in self.errors.iter().enumerate() {
            if idx > 0 {
                writeln!(f)?;
            }
            write!(f, "{err}")?;
        }
        Ok(())
    }
}

impl StdError for DecodeErrors {}

/// Tries `first`, falling back to `second` and merging expected labels on failure.
pub fn alt<T>(first: DecodeResult<T>, second: impl FnOnce() -> DecodeResult<T>) -> DecodeResult<T> {
    match first {
        Ok(val) => Ok(val),
        Err(first_err) => match second() {
            Ok(val) => Ok(val),
            Err(second_err) => Err(first_err.combine(second_err)),
        },
    }
}

/// Top-level error returned by [`decode_text`](crate::decode_text) and
/// [`decode_spanned`](crate::decode_spanned).
#[derive(Debug, Clone, PartialEq, Eq)]
#[must_use]
pub enum Error {
    /// Syntax error while parsing FLN text into an AST.
    Parse(ParseError),
    /// Type or schema error while decoding an AST into a Rust value.
    Decode(DecodeError),
}

impl Error {
    /// Returns the source [`Span`] associated with this error, if available.
    pub const fn span(&self) -> Option<Span> {
        match self {
            Self::Parse(err) => Some(err.span()),
            Self::Decode(err) => err.span(),
        }
    }

    /// Returns the structural [`PathSegment`] trail if this is a decode error.
    pub fn path(&self) -> Option<&[PathSegment]> {
        match self {
            Self::Parse(_) => None,
            Self::Decode(err) => Some(err.path()),
        }
    }

    /// Returns `true` if this is [`Error::Parse`].
    pub const fn is_parse(&self) -> bool {
        matches!(self, Self::Parse(_))
    }

    /// Returns `true` if this is [`Error::Decode`].
    pub const fn is_decode(&self) -> bool {
        matches!(self, Self::Decode(_))
    }

    /// Borrows the inner [`ParseError`] if this is [`Error::Parse`].
    pub const fn as_parse(&self) -> Option<&ParseError> {
        match self {
            Self::Parse(err) => Some(err),
            Self::Decode(_) => None,
        }
    }

    /// Borrows the inner [`DecodeError`] if this is [`Error::Decode`].
    pub const fn as_decode(&self) -> Option<&DecodeError> {
        match self {
            Self::Parse(_) => None,
            Self::Decode(err) => Some(err),
        }
    }

    /// Formats this error with a highlighted source line snippet.
    pub fn render(&self, source_name: &str, source: &str) -> String {
        match self {
            Self::Parse(err) => err.render(source),
            Self::Decode(err) => err.render(source_name, source),
        }
    }
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Parse(err) => write!(f, "{err}"),
            Self::Decode(err) => write!(f, "{err}"),
        }
    }
}

impl StdError for Error {
    fn source(&self) -> Option<&(dyn StdError + 'static)> {
        match self {
            Self::Parse(err) => Some(err),
            Self::Decode(err) => Some(err),
        }
    }
}

impl From<ParseError> for Error {
    fn from(err: ParseError) -> Self {
        Self::Parse(err)
    }
}

impl From<DecodeError> for Error {
    fn from(err: DecodeError) -> Self {
        Self::Decode(err)
    }
}

/// Top-level multi-error type returned by [`decode_text_all`](crate::decode_text_all)
/// and [`decode_spanned_all`](crate::decode_spanned_all).
#[derive(Debug, Clone, PartialEq, Eq)]
#[must_use]
pub enum Errors {
    /// Syntax or resource-limit error while parsing FLN text into an AST.
    Parse(ParseError),
    /// One or more type or schema errors collected while decoding an AST.
    Decode(DecodeErrors),
}

impl Errors {
    /// Returns `true` if this is [`Errors::Parse`].
    pub const fn is_parse(&self) -> bool {
        matches!(self, Self::Parse(_))
    }

    /// Returns `true` if this is [`Errors::Decode`].
    pub const fn is_decode(&self) -> bool {
        matches!(self, Self::Decode(_))
    }

    /// Borrows the inner [`ParseError`] if this is [`Errors::Parse`].
    pub const fn as_parse(&self) -> Option<&ParseError> {
        match self {
            Self::Parse(err) => Some(err),
            Self::Decode(_) => None,
        }
    }

    /// Borrows the inner [`DecodeErrors`] if this is [`Errors::Decode`].
    pub const fn as_decode(&self) -> Option<&DecodeErrors> {
        match self {
            Self::Parse(_) => None,
            Self::Decode(errs) => Some(errs),
        }
    }

    /// Formats all errors with highlighted source line snippets.
    pub fn render(&self, source_name: &str, source: &str) -> String {
        match self {
            Self::Parse(err) => err.render(source),
            Self::Decode(errs) => errs.render(source_name, source),
        }
    }
}

impl From<Error> for Errors {
    fn from(err: Error) -> Self {
        match err {
            Error::Parse(e) => Self::Parse(e),
            Error::Decode(e) => Self::Decode(DecodeErrors::from(e)),
        }
    }
}

impl fmt::Display for Errors {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Parse(err) => write!(f, "{err}"),
            Self::Decode(errs) => write!(f, "{errs}"),
        }
    }
}

impl StdError for Errors {
    fn source(&self) -> Option<&(dyn StdError + 'static)> {
        match self {
            Self::Parse(err) => Some(err),
            Self::Decode(errs) => Some(errs),
        }
    }
}

impl From<ParseError> for Errors {
    fn from(err: ParseError) -> Self {
        Self::Parse(err)
    }
}

impl From<DecodeError> for Errors {
    fn from(err: DecodeError) -> Self {
        Self::Decode(DecodeErrors::from(err))
    }
}

impl From<DecodeErrors> for Errors {
    fn from(errs: DecodeErrors) -> Self {
        Self::Decode(errs)
    }
}
