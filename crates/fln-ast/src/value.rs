//! Core FLN AST value types and collection constructors.

use std::collections::BTreeMap;
use std::fmt;
use std::str::FromStr;

use crate::bigint::BigInt;
use crate::float::Float;
use crate::parser::{ParseError, parse_text};
use crate::printer::render_text;

/// Sequence of elements inside an FLN list `[...]`.
pub type FlnList = Vec<Value>;

/// Sequence of elements inside an FLN tuple `(a, b, ...)`.
pub type FlnTuple = Vec<Value>;

/// Ordered map of field names to values inside an FLN record `{ f = v; ... }`.
pub type FlnRecord = BTreeMap<String, Value>;

/// An algebraic data type constructor application (`None`, `Some 42`, `App.User { name = "Ada" }`).
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct Constructor {
    /// Module qualification segments (for example `["App", "Auth"]` for `App.Auth.User`).
    pub path: Vec<String>,
    /// Unqualified uppercase constructor name (for example `"User"`).
    pub name: String,
    /// Positional arguments applied to the constructor.
    pub args: Vec<Value>,
}

impl Constructor {
    /// Creates an unqualified constructor application.
    pub fn new(name: impl Into<String>, args: impl IntoIterator<Item = Value>) -> Self {
        Self {
            path: Vec::new(),
            name: name.into(),
            args: args.into_iter().collect(),
        }
    }

    /// Creates an unqualified nullary constructor (such as `None`).
    pub fn unit(name: impl Into<String>) -> Self {
        Self {
            path: Vec::new(),
            name: name.into(),
            args: Vec::new(),
        }
    }

    /// Creates a module-qualified constructor application (such as `App.User "Ada"`).
    pub fn qualified<P, S>(
        path: P,
        name: impl Into<String>,
        args: impl IntoIterator<Item = Value>,
    ) -> Self
    where
        P: IntoIterator<Item = S>,
        S: Into<String>,
    {
        Self {
            path: path.into_iter().map(Into::into).collect(),
            name: name.into(),
            args: args.into_iter().collect(),
        }
    }

    /// Returns the dot-joined qualified name (for example `"App.User"` or `"User"`).
    pub fn full_name(&self) -> String {
        if self.path.is_empty() {
            return self.name.clone();
        }
        let mut out = self.path.join(".");
        out.push('.');
        out.push_str(&self.name);
        out
    }
}

/// An FLN value (a strict data subset of Flick expressions).
///
/// Variant declaration order defines the canonical [`Ord`] ordering across
/// heterogeneous values.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Value {
    /// `()`
    Unit,
    /// `true` or `false`
    Bool(bool),
    /// Signed integer literal (`42`, `-7`, `0xFF`, `1_000`)
    Int(i128),
    /// Arbitrary-precision integer literal (`10n`, `-10n`)
    BigInt(BigInt),
    /// Floating-point literal (`3.14`, `-1.5e-3`, `42.0`)
    Float(Float),
    /// String literal (`"hello"`, `r#"raw"#`, `"""multi-line"""`)
    String(String),
    /// Tuple `(a,)` or `(a, b, ...)` (valid FLN tuples have at least 1 element)
    Tuple(FlnTuple),
    /// List `[a, b, c]`
    List(FlnList),
    /// Record `{ a = 1; b = "x" }`
    Record(FlnRecord),
    /// Constructor / ADT variant (`None`, `Some 42`, `App.User { name = "Ada" }`)
    Constructor(Constructor),
}

impl Value {
    /// Constructs a [`Value::String`].
    pub fn string(text: impl Into<String>) -> Self {
        Self::String(text.into())
    }

    /// Constructs a [`Value::Float`].
    pub const fn floating(value: f64) -> Self {
        Self::Float(Float::new(value))
    }

    /// Constructs a [`Value::BigInt`] from anything convertible into [`BigInt`].
    pub fn bigint(value: impl Into<BigInt>) -> Self {
        Self::BigInt(value.into())
    }

    /// Constructs an unqualified [`Value::Constructor`].
    pub fn constructor(name: impl Into<String>, args: impl IntoIterator<Item = Self>) -> Self {
        Self::Constructor(Constructor::new(name, args))
    }

    /// Constructs an unqualified nullary [`Value::Constructor`].
    pub fn unit_constructor(name: impl Into<String>) -> Self {
        Self::Constructor(Constructor::unit(name))
    }

    /// Constructs a qualified [`Value::Constructor`].
    pub fn qualified_constructor<P, S>(
        path: P,
        name: impl Into<String>,
        args: impl IntoIterator<Item = Self>,
    ) -> Self
    where
        P: IntoIterator<Item = S>,
        S: Into<String>,
    {
        Self::Constructor(Constructor::qualified(path, name, args))
    }

    /// Returns the human-readable kind name used in decoding error messages.
    pub const fn kind_name(&self) -> &'static str {
        match self {
            Self::Unit => "unit",
            Self::Bool(_) => "bool",
            Self::Int(_) => "int",
            Self::BigInt(_) => "bigint",
            Self::Float(_) => "float",
            Self::String(_) => "string",
            Self::Tuple(_) => "tuple",
            Self::List(_) => "list",
            Self::Record(_) => "record",
            Self::Constructor(_) => "constructor",
        }
    }
}

impl fmt::Display for Value {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&render_text(self))
    }
}

impl FromStr for Value {
    type Err = ParseError;

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        parse_text("<str>", s)
    }
}

/// Builds a [`Value::List`] from any iterable of [`Value`] items.
pub fn mk_list(items: impl IntoIterator<Item = Value>) -> Value {
    Value::List(items.into_iter().collect())
}

/// Builds a [`Value::Tuple`] from any iterable of [`Value`] items.
pub fn mk_tuple(items: impl IntoIterator<Item = Value>) -> Value {
    Value::Tuple(items.into_iter().collect())
}

/// Builds a [`Value::Record`] from any iterable of `(field_name, value)` pairs.
pub fn mk_record<K>(fields: impl IntoIterator<Item = (K, Value)>) -> Value
where
    K: Into<String>,
{
    Value::Record(fields.into_iter().map(|(k, v)| (k.into(), v)).collect())
}
