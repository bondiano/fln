//! Core FLN AST value types and collection constructors.

use alloc::borrow::ToOwned as _;
use alloc::collections::BTreeMap;
use alloc::string::String;
use alloc::vec::Vec;
use core::fmt;
use core::mem;
use core::str::FromStr;

use crate::bigint::BigInt;
use crate::float::{Float, NonFiniteFloatError};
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
    /// Character literal (`'a'`, `'\n'`, `'\u{1F642}'`)
    Char(char),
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

    /// Constructs a [`Value::Float`] if `value` is finite.
    ///
    /// # Errors
    ///
    /// Returns [`NonFiniteFloatError`] for `NaN`, `+inf`, and `-inf`.
    pub fn try_floating(value: f64) -> Result<Self, NonFiniteFloatError> {
        Float::try_new(value).map(Self::Float)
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
            Self::Char(_) => "char",
            Self::String(_) => "string",
            Self::Tuple(_) => "tuple",
            Self::List(_) => "list",
            Self::Record(_) => "record",
            Self::Constructor(_) => "constructor",
        }
    }

    /// Returns `true` if this value is [`Value::Unit`].
    pub const fn is_unit(&self) -> bool {
        matches!(self, Self::Unit)
    }

    /// Returns the inner `bool` if this value is [`Value::Bool`].
    pub const fn as_bool(&self) -> Option<bool> {
        match self {
            Self::Bool(b) => Some(*b),
            _ => None,
        }
    }

    /// Returns the inner `i128` if this value is [`Value::Int`].
    pub const fn as_int(&self) -> Option<i128> {
        match self {
            Self::Int(n) => Some(*n),
            _ => None,
        }
    }

    /// Borrows the inner [`BigInt`] if this value is [`Value::BigInt`].
    pub const fn as_bigint(&self) -> Option<&BigInt> {
        match self {
            Self::BigInt(b) => Some(b),
            _ => None,
        }
    }

    /// Returns the inner `f64` if this value is [`Value::Float`].
    pub const fn as_float(&self) -> Option<f64> {
        match self {
            Self::Float(f) => Some(f.into_inner()),
            _ => None,
        }
    }

    /// Returns the inner `char` if this value is [`Value::Char`].
    pub const fn as_char(&self) -> Option<char> {
        match self {
            Self::Char(c) => Some(*c),
            _ => None,
        }
    }

    /// Borrows the inner `&str` if this value is [`Value::String`].
    pub fn as_str(&self) -> Option<&str> {
        match self {
            Self::String(s) => Some(s.as_str()),
            _ => None,
        }
    }

    /// Borrows the element slice if this value is [`Value::Tuple`].
    pub fn as_tuple(&self) -> Option<&[Self]> {
        match self {
            Self::Tuple(items) => Some(items.as_slice()),
            _ => None,
        }
    }

    /// Borrows the element slice if this value is [`Value::List`].
    pub fn as_list(&self) -> Option<&[Self]> {
        match self {
            Self::List(items) => Some(items.as_slice()),
            _ => None,
        }
    }

    /// Borrows the field map if this value is [`Value::Record`].
    pub const fn as_record(&self) -> Option<&FlnRecord> {
        match self {
            Self::Record(fields) => Some(fields),
            _ => None,
        }
    }

    /// Borrows the inner [`Constructor`] if this value is [`Value::Constructor`].
    pub const fn as_constructor(&self) -> Option<&Constructor> {
        match self {
            Self::Constructor(con) => Some(con),
            _ => None,
        }
    }

    /// Looks up a record field by name, returning `None` if this value is not a
    /// [`Value::Record`] or does not contain `field`.
    pub fn get(&self, field: &str) -> Option<&Self> {
        self.as_record()?.get(field)
    }

    /// Replaces `self` with [`Value::Unit`] and returns the previous value.
    #[must_use]
    pub fn take(&mut self) -> Self {
        mem::replace(self, Self::Unit)
    }

    /// Extracts the inner [`BigInt`] if this value is [`Value::BigInt`].
    pub fn into_bigint(mut self) -> Option<BigInt> {
        match &mut self {
            Self::BigInt(big) => Some(mem::take(big)),
            _ => None,
        }
    }

    /// Extracts the inner `String` if this value is [`Value::String`].
    pub fn into_string(mut self) -> Option<String> {
        match &mut self {
            Self::String(s) => Some(mem::take(s)),
            _ => None,
        }
    }

    /// Extracts the inner [`FlnTuple`] if this value is [`Value::Tuple`].
    pub fn into_tuple(mut self) -> Option<FlnTuple> {
        match &mut self {
            Self::Tuple(items) => Some(mem::take(items)),
            _ => None,
        }
    }

    /// Extracts the inner [`FlnList`] if this value is [`Value::List`].
    pub fn into_list(mut self) -> Option<FlnList> {
        match &mut self {
            Self::List(items) => Some(mem::take(items)),
            _ => None,
        }
    }

    /// Extracts the inner [`FlnRecord`] if this value is [`Value::Record`].
    pub fn into_record(mut self) -> Option<FlnRecord> {
        match &mut self {
            Self::Record(fields) => Some(mem::take(fields)),
            _ => None,
        }
    }

    /// Extracts the inner [`Constructor`] if this value is [`Value::Constructor`].
    pub fn into_constructor(mut self) -> Option<Constructor> {
        match &mut self {
            Self::Constructor(con) => Some(mem::replace(con, Constructor::unit(String::new()))),
            _ => None,
        }
    }
}

impl Drop for Value {
    fn drop(&mut self) {
        if !matches!(
            self,
            Self::Tuple(_) | Self::List(_) | Self::Record(_) | Self::Constructor(_)
        ) {
            return;
        }
        let mut stack = Vec::new();
        push_value_children(self, &mut stack);
        while let Some(mut node) = stack.pop() {
            push_value_children(&mut node, &mut stack);
        }
    }
}

fn push_value_children(value: &mut Value, stack: &mut Vec<Value>) {
    match value {
        Value::Tuple(items) | Value::List(items) => stack.extend(mem::take(items)),
        Value::Record(fields) => stack.extend(mem::take(fields).into_values()),
        Value::Constructor(con) => stack.extend(mem::take(&mut con.args)),
        Value::Unit
        | Value::Bool(_)
        | Value::Int(_)
        | Value::BigInt(_)
        | Value::Float(_)
        | Value::Char(_)
        | Value::String(_) => {}
    }
}

impl From<()> for Value {
    fn from((): ()) -> Self {
        Self::Unit
    }
}

impl From<bool> for Value {
    fn from(value: bool) -> Self {
        Self::Bool(value)
    }
}

impl From<i64> for Value {
    fn from(value: i64) -> Self {
        Self::Int(i128::from(value))
    }
}

impl From<i128> for Value {
    fn from(value: i128) -> Self {
        Self::Int(value)
    }
}

impl From<BigInt> for Value {
    fn from(value: BigInt) -> Self {
        Self::BigInt(value)
    }
}

impl From<Float> for Value {
    fn from(value: Float) -> Self {
        Self::Float(value)
    }
}

impl From<char> for Value {
    fn from(value: char) -> Self {
        Self::Char(value)
    }
}

impl From<String> for Value {
    fn from(value: String) -> Self {
        Self::String(value)
    }
}

impl From<&str> for Value {
    fn from(value: &str) -> Self {
        Self::String(value.to_owned())
    }
}

impl From<Constructor> for Value {
    fn from(value: Constructor) -> Self {
        Self::Constructor(value)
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
