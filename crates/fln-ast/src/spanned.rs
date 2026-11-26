//! Source-spanned FLN AST preserving byte ranges, numeric suffixes, and record field order.

use std::collections::BTreeMap;

use fln_literals::NumSuffix;

use crate::bigint::BigInt;
use crate::float::Float;
use crate::span::{Span, Spanned};
use crate::value::{Constructor, Value};

/// A single `name = value` field inside a [`SpannedValueKind::Record`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SpannedField {
    /// Field label together with its source span.
    pub name: Spanned<String>,
    /// Field value together with its source span.
    pub value: SpannedValue,
    /// Full span covering `name = value`.
    pub span: Span,
}

/// A module-qualified or unqualified constructor application with spans on every segment.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SpannedConstructor {
    /// Spanned module qualification path segments (for example `["App", "Auth"]`).
    pub path: Vec<Spanned<String>>,
    /// Spanned constructor name (for example `"User"`).
    pub name: Spanned<String>,
    /// Positional arguments applied to the constructor.
    pub args: Vec<SpannedValue>,
}

impl SpannedConstructor {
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
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SpannedValueKind {
    /// `()`
    Unit,
    /// `true` or `false`
    Bool(bool),
    /// Signed integer literal with optional Flick width suffix (`i8`..`u64`).
    Int {
        /// Decoded signed integer value.
        value: i128,
        /// Explicit Flick integer suffix, if present in source.
        suffix: Option<NumSuffix>,
    },
    /// Arbitrary-precision integer literal (`10n`, `-10n`).
    BigInt(BigInt),
    /// Floating-point literal with optional `f32` suffix.
    Float {
        /// Decoded floating-point value.
        value: Float,
        /// Explicit `f32` suffix, if present in source.
        suffix: Option<NumSuffix>,
    },
    /// String literal (`"..."`, `r#"..."#`, `"""..."""`).
    String(String),
    /// Tuple `(a,)` or `(a, b, ...)`.
    Tuple(Vec<SpannedValue>),
    /// List `[a, b, c]`.
    List(Vec<SpannedValue>),
    /// Record `{ a = 1; b = "x" }` preserving source field order.
    Record(Vec<SpannedField>),
    /// Constructor / ADT variant (`None`, `Some 42`, `App.User { name = "Ada" }`).
    Constructor(SpannedConstructor),
}

/// An FLN AST node retaining its source [`Span`], numeric suffixes, and record field order.
#[derive(Debug, Clone, PartialEq, Eq)]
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
            SpannedValueKind::BigInt(_) => "bigint",
            SpannedValueKind::Float { .. } => "float",
            SpannedValueKind::String(_) => "string",
            SpannedValueKind::Tuple(_) => "tuple",
            SpannedValueKind::List(_) => "list",
            SpannedValueKind::Record(_) => "record",
            SpannedValueKind::Constructor(_) => "constructor",
        }
    }

    /// Converts this spanned tree into an unspanned [`Value`].
    pub fn into_value(self) -> Value {
        match self.kind {
            SpannedValueKind::Unit => Value::Unit,
            SpannedValueKind::Bool(b) => Value::Bool(b),
            SpannedValueKind::Int { value, .. } => Value::Int(value),
            SpannedValueKind::BigInt(big) => Value::BigInt(big),
            SpannedValueKind::Float { value, .. } => Value::Float(value),
            SpannedValueKind::String(s) => Value::String(s),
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
            SpannedValueKind::BigInt(big) => Value::BigInt(big.clone()),
            SpannedValueKind::Float { value, .. } => Value::Float(*value),
            SpannedValueKind::String(s) => Value::String(s.clone()),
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

impl From<SpannedValue> for Value {
    fn from(value: SpannedValue) -> Self {
        value.into_value()
    }
}
