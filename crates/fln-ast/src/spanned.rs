//! Source-spanned FLN AST preserving byte ranges, literal styles, numeric suffixes, and record field order.

use alloc::collections::BTreeMap;
use alloc::string::String;
use alloc::vec::Vec;
use core::fmt;
use core::mem;
use core::str::FromStr;

use fln_literals::{NumSuffix, StringStyle};

use crate::bigint::BigInt;
use crate::float::Float;
use crate::parser::{ParseError, parse_spanned};
use crate::printer::render_spanned_text;
use crate::span::{Span, Spanned};
use crate::value::{Constructor, Value};

/// A single `name = value` field inside a [`SpannedValueKind::Record`].
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct SpannedField {
    /// Field label together with its source span.
    pub name: Spanned<String>,
    /// Field value together with its source span.
    pub value: SpannedValue,
    /// Full span covering `name = value`.
    pub span: Span,
}

/// A module-qualified or unqualified constructor application with spans on every segment.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct SpannedConstructor {
    /// Spanned module qualification path segments (for example `["App", "Auth"]`).
    pub path: Vec<Spanned<String>>,
    /// Spanned constructor name (for example `"User"`).
    pub name: Spanned<String>,
    /// Positional arguments applied to the constructor.
    pub args: Vec<SpannedValue>,
}

impl SpannedConstructor {
    /// Creates an unqualified spanned constructor application.
    pub fn new(name: Spanned<String>, args: impl IntoIterator<Item = SpannedValue>) -> Self {
        Self {
            path: Vec::new(),
            name,
            args: args.into_iter().collect(),
        }
    }

    /// Creates an unqualified nullary spanned constructor (such as `None`).
    pub const fn unit(name: Spanned<String>) -> Self {
        Self {
            path: Vec::new(),
            name,
            args: Vec::new(),
        }
    }

    /// Creates a module-qualified spanned constructor application.
    pub fn qualified(
        path: impl IntoIterator<Item = Spanned<String>>,
        name: Spanned<String>,
        args: impl IntoIterator<Item = SpannedValue>,
    ) -> Self {
        Self {
            path: path.into_iter().collect(),
            name,
            args: args.into_iter().collect(),
        }
    }

    /// Returns the dot-joined qualified name (for example `"App.User"` or `"User"`).
    pub fn full_name(&self) -> String {
        if self.path.is_empty() {
            return self.name.get_ref().clone();
        }
        let mut out = String::new();
        for seg in &self.path {
            out.push_str(seg.get_ref());
            out.push('.');
        }
        out.push_str(self.name.get_ref());
        out
    }

    /// Converts this spanned constructor into an unspanned [`Constructor`].
    pub fn into_constructor(self) -> Constructor {
        Constructor {
            path: self.path.into_iter().map(Spanned::into_inner).collect(),
            name: self.name.into_inner(),
            args: self
                .args
                .into_iter()
                .map(SpannedValue::into_value)
                .collect(),
        }
    }

    /// Clones this spanned constructor into an unspanned [`Constructor`].
    pub fn to_constructor(&self) -> Constructor {
        Constructor {
            path: self.path.iter().map(|s| s.get_ref().clone()).collect(),
            name: self.name.get_ref().clone(),
            args: self.args.iter().map(SpannedValue::to_value).collect(),
        }
    }
}

/// Payload of a [`SpannedValue`].
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub enum SpannedValueKind {
    /// `()`
    Unit,
    /// `true` or `false`
    Bool(bool),
    /// Signed integer literal with optional Flick width suffix (`i8`..`u64`) and
    /// optional preserved non-canonical source spelling (`0xFF`, `1_000`, `-0`).
    Int {
        /// Decoded signed integer value.
        value: i128,
        /// Explicit Flick integer suffix, if present in source.
        suffix: Option<NumSuffix>,
        /// Preserved non-canonical source literal (including `-`, radix prefix,
        /// `_` separators, and suffix), or `None` when canonical decimal.
        raw: Option<String>,
    },
    /// Arbitrary-precision integer literal (`10n`, `-10n`, `10_000n`, `0xFFn`).
    BigInt {
        /// Canonical decoded arbitrary-precision integer.
        value: BigInt,
        /// Preserved non-canonical source literal (including `-`, radix prefix,
        /// `_` separators, and `n`), or `None` when canonical decimal.
        raw: Option<String>,
    },
    /// Floating-point literal with optional `f32` suffix and optional preserved
    /// non-canonical source spelling (`1.5e-3`, `1_000.5`, `0.1f32`).
    Float {
        /// Decoded floating-point value.
        value: Float,
        /// Explicit `f32` suffix, if present in source.
        suffix: Option<NumSuffix>,
        /// Preserved non-canonical source literal (including `-`, `_` separators,
        /// exponent, and suffix), or `None` when canonical decimal.
        raw: Option<String>,
    },
    /// Character literal (`'a'`, `'\n'`, `'\u{1F642}'`) with optional preserved raw spelling.
    Char {
        /// Decoded Unicode scalar value.
        value: char,
        /// Preserved non-canonical source token (such as `'\u{41}'`), if available.
        raw: Option<String>,
    },
    /// String literal (`"..."`, `r#"..."#`, `"""..."""`) with preserved lexical style.
    String {
        /// Decoded string content.
        value: String,
        /// Lexical form of the string literal.
        style: StringStyle,
        /// Preserved source literal token for raw or multi-line strings, if available.
        raw: Option<String>,
    },
    /// Tuple `(a,)` or `(a, b, ...)`.
    Tuple(Vec<SpannedValue>),
    /// List `[a, b, c]`.
    List(Vec<SpannedValue>),
    /// Record `{ a = 1; b = "x" }` preserving source field order.
    Record(Vec<SpannedField>),
    /// Constructor / ADT variant (`None`, `Some 42`, `App.User { name = "Ada" }`).
    Constructor(SpannedConstructor),
}

impl SpannedValueKind {
    /// Constructs a canonical un-suffixed integer [`SpannedValueKind::Int`].
    pub const fn int(value: i128) -> Self {
        Self::Int {
            value,
            suffix: None,
            raw: None,
        }
    }

    /// Constructs a canonical integer [`SpannedValueKind::Int`] with an explicit suffix.
    pub const fn int_with_suffix(value: i128, suffix: NumSuffix) -> Self {
        Self::Int {
            value,
            suffix: Some(suffix),
            raw: None,
        }
    }

    /// Constructs a canonical [`SpannedValueKind::BigInt`].
    pub fn bigint(value: impl Into<BigInt>) -> Self {
        Self::BigInt {
            value: value.into(),
            raw: None,
        }
    }

    /// Constructs a canonical un-suffixed [`SpannedValueKind::Float`].
    pub const fn float(value: f64) -> Self {
        Self::Float {
            value: Float::new(value),
            suffix: None,
            raw: None,
        }
    }

    /// Constructs a canonical [`SpannedValueKind::Float`] with an explicit suffix (`f32`).
    pub const fn float_with_suffix(value: f64, suffix: NumSuffix) -> Self {
        Self::Float {
            value: Float::new(value),
            suffix: Some(suffix),
            raw: None,
        }
    }

    /// Constructs a canonical [`SpannedValueKind::Char`].
    pub const fn char(value: char) -> Self {
        Self::Char { value, raw: None }
    }

    /// Constructs a standard `"..."` [`SpannedValueKind::String`].
    pub fn string(value: impl Into<String>) -> Self {
        Self::String {
            value: value.into(),
            style: StringStyle::Standard,
            raw: None,
        }
    }

    /// Constructs a raw `r#"..."#` [`SpannedValueKind::String`].
    pub fn raw_string(value: impl Into<String>, hashes: usize) -> Self {
        Self::String {
            value: value.into(),
            style: StringStyle::Raw { hashes },
            raw: None,
        }
    }

    /// Constructs a multi-line `"""..."""` [`SpannedValueKind::String`].
    pub fn multiline_string(value: impl Into<String>) -> Self {
        Self::String {
            value: value.into(),
            style: StringStyle::Multiline,
            raw: None,
        }
    }
}

/// An FLN AST node retaining its source [`Span`], literal styles, numeric suffixes, and record field order.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct SpannedValue {
    /// Underlying FLN value variant.
    pub kind: SpannedValueKind,
    /// Source byte span of this expression.
    pub span: Span,
}

impl SpannedValue {
    /// Creates a new [`SpannedValue`].
    pub const fn new(kind: SpannedValueKind, span: Span) -> Self {
        Self { kind, span }
    }

    /// Returns the human-readable kind name used in decoding error messages.
    pub const fn kind_name(&self) -> &'static str {
        match self.kind {
            SpannedValueKind::Unit => "unit",
            SpannedValueKind::Bool(_) => "bool",
            SpannedValueKind::Int { .. } => "int",
            SpannedValueKind::BigInt { .. } => "bigint",
            SpannedValueKind::Float { .. } => "float",
            SpannedValueKind::Char { .. } => "char",
            SpannedValueKind::String { .. } => "string",
            SpannedValueKind::Tuple(_) => "tuple",
            SpannedValueKind::List(_) => "list",
            SpannedValueKind::Record(_) => "record",
            SpannedValueKind::Constructor(_) => "constructor",
        }
    }

    /// Returns `true` if this value is [`SpannedValueKind::Unit`].
    pub const fn is_unit(&self) -> bool {
        matches!(self.kind, SpannedValueKind::Unit)
    }

    /// Returns the inner `bool` if this value is [`SpannedValueKind::Bool`].
    pub const fn as_bool(&self) -> Option<bool> {
        match self.kind {
            SpannedValueKind::Bool(b) => Some(b),
            _ => None,
        }
    }

    /// Returns the inner `i128` if this value is [`SpannedValueKind::Int`].
    pub const fn as_int(&self) -> Option<i128> {
        match self.kind {
            SpannedValueKind::Int { value, .. } => Some(value),
            _ => None,
        }
    }

    /// Borrows the inner [`BigInt`] if this value is [`SpannedValueKind::BigInt`].
    pub const fn as_bigint(&self) -> Option<&BigInt> {
        match &self.kind {
            SpannedValueKind::BigInt { value, .. } => Some(value),
            _ => None,
        }
    }

    /// Returns the inner `f64` if this value is [`SpannedValueKind::Float`].
    pub const fn as_float(&self) -> Option<f64> {
        match self.kind {
            SpannedValueKind::Float { value, .. } => Some(value.into_inner()),
            _ => None,
        }
    }

    /// Returns the inner `char` if this value is [`SpannedValueKind::Char`].
    pub const fn as_char(&self) -> Option<char> {
        match self.kind {
            SpannedValueKind::Char { value, .. } => Some(value),
            _ => None,
        }
    }

    /// Borrows the inner `&str` if this value is [`SpannedValueKind::String`].
    pub fn as_str(&self) -> Option<&str> {
        match &self.kind {
            SpannedValueKind::String { value, .. } => Some(value.as_str()),
            _ => None,
        }
    }

    /// Borrows the element slice if this value is [`SpannedValueKind::Tuple`].
    pub fn as_tuple(&self) -> Option<&[Self]> {
        match &self.kind {
            SpannedValueKind::Tuple(items) => Some(items.as_slice()),
            _ => None,
        }
    }

    /// Borrows the element slice if this value is [`SpannedValueKind::List`].
    pub fn as_list(&self) -> Option<&[Self]> {
        match &self.kind {
            SpannedValueKind::List(items) => Some(items.as_slice()),
            _ => None,
        }
    }

    /// Borrows the record fields in source order if this value is [`SpannedValueKind::Record`].
    pub fn as_record(&self) -> Option<&[SpannedField]> {
        match &self.kind {
            SpannedValueKind::Record(fields) => Some(fields.as_slice()),
            _ => None,
        }
    }

    /// Borrows the inner [`SpannedConstructor`] if this value is [`SpannedValueKind::Constructor`].
    pub const fn as_constructor(&self) -> Option<&SpannedConstructor> {
        match &self.kind {
            SpannedValueKind::Constructor(con) => Some(con),
            _ => None,
        }
    }

    /// Looks up a [`SpannedField`] by name if this value is [`SpannedValueKind::Record`].
    pub fn field(&self, name: &str) -> Option<&SpannedField> {
        self.as_record()?
            .iter()
            .find(|field| field.name.get_ref() == name)
    }

    /// Looks up a record field's value by name if this value is [`SpannedValueKind::Record`].
    pub fn get(&self, name: &str) -> Option<&Self> {
        self.field(name).map(|field| &field.value)
    }

    /// Consumes this [`SpannedValue`] and returns its `(kind, span)` parts without cloning.
    pub fn into_parts(mut self) -> (SpannedValueKind, Span) {
        let kind = mem::replace(&mut self.kind, SpannedValueKind::Unit);
        (kind, self.span)
    }

    /// Replaces `self.kind` with [`SpannedValueKind::Unit`] and returns the previous kind.
    #[must_use]
    pub fn take_kind(&mut self) -> SpannedValueKind {
        mem::replace(&mut self.kind, SpannedValueKind::Unit)
    }

    /// Converts this spanned tree into an unspanned [`Value`].
    pub fn into_value(mut self) -> Value {
        let kind = mem::replace(&mut self.kind, SpannedValueKind::Unit);
        match kind {
            SpannedValueKind::Unit => Value::Unit,
            SpannedValueKind::Bool(b) => Value::Bool(b),
            SpannedValueKind::Int { value, .. } => Value::Int(value),
            SpannedValueKind::BigInt { value, .. } => Value::BigInt(value),
            SpannedValueKind::Float { value, .. } => Value::Float(value),
            SpannedValueKind::Char { value, .. } => Value::Char(value),
            SpannedValueKind::String { value, .. } => Value::String(value),
            SpannedValueKind::Tuple(items) => {
                Value::Tuple(items.into_iter().map(Self::into_value).collect())
            }
            SpannedValueKind::List(items) => {
                Value::List(items.into_iter().map(Self::into_value).collect())
            }
            SpannedValueKind::Record(fields) => {
                let mut map = BTreeMap::new();
                for field in fields {
                    map.insert(field.name.into_inner(), field.value.into_value());
                }
                Value::Record(map)
            }
            SpannedValueKind::Constructor(con) => Value::Constructor(con.into_constructor()),
        }
    }

    /// Clones this spanned tree into an unspanned [`Value`].
    pub fn to_value(&self) -> Value {
        match &self.kind {
            SpannedValueKind::Unit => Value::Unit,
            SpannedValueKind::Bool(b) => Value::Bool(*b),
            SpannedValueKind::Int { value, .. } => Value::Int(*value),
            SpannedValueKind::BigInt { value, .. } => Value::BigInt(value.clone()),
            SpannedValueKind::Float { value, .. } => Value::Float(*value),
            SpannedValueKind::Char { value, .. } => Value::Char(*value),
            SpannedValueKind::String { value, .. } => Value::String(value.clone()),
            SpannedValueKind::Tuple(items) => {
                Value::Tuple(items.iter().map(Self::to_value).collect())
            }
            SpannedValueKind::List(items) => {
                Value::List(items.iter().map(Self::to_value).collect())
            }
            SpannedValueKind::Record(fields) => {
                let mut map = BTreeMap::new();
                for field in fields {
                    map.insert(field.name.get_ref().clone(), field.value.to_value());
                }
                Value::Record(map)
            }
            SpannedValueKind::Constructor(con) => Value::Constructor(con.to_constructor()),
        }
    }
}

impl Drop for SpannedValue {
    fn drop(&mut self) {
        if !matches!(
            self.kind,
            SpannedValueKind::Tuple(_)
                | SpannedValueKind::List(_)
                | SpannedValueKind::Record(_)
                | SpannedValueKind::Constructor(_)
        ) {
            return;
        }
        let mut stack = Vec::new();
        push_spanned_children(&mut self.kind, &mut stack);
        while let Some(mut node) = stack.pop() {
            push_spanned_children(&mut node.kind, &mut stack);
        }
    }
}

fn push_spanned_children(kind: &mut SpannedValueKind, stack: &mut Vec<SpannedValue>) {
    match kind {
        SpannedValueKind::Tuple(items) | SpannedValueKind::List(items) => {
            stack.extend(mem::take(items));
        }
        SpannedValueKind::Record(fields) => {
            stack.extend(mem::take(fields).into_iter().map(|f| f.value));
        }
        SpannedValueKind::Constructor(con) => stack.extend(mem::take(&mut con.args)),
        SpannedValueKind::Unit
        | SpannedValueKind::Bool(_)
        | SpannedValueKind::Int { .. }
        | SpannedValueKind::BigInt { .. }
        | SpannedValueKind::Float { .. }
        | SpannedValueKind::Char { .. }
        | SpannedValueKind::String { .. } => {}
    }
}

impl From<SpannedValue> for Value {
    fn from(value: SpannedValue) -> Self {
        value.into_value()
    }
}

impl fmt::Display for SpannedValue {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&render_spanned_text(self))
    }
}

impl FromStr for SpannedValue {
    type Err = ParseError;

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        parse_spanned("<str>", s)
    }
}
