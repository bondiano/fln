//! Base functor and recursion schemes for FLN ASTs.
//!
//! [`ValueF<R>`] factors recursive child positions out of [`Value`], enabling
//! single-layer [`project`]/[`embed`] conversions as well as catamorphisms
//! ([`cata`], [`cata_owned`]), paramorphisms ([`para`]), anamorphisms ([`ana`]),
//! and hylomorphisms ([`hylo`]).
//!
//! # Examples
//!
//! Sum every integer in a nested FLN document with [`cata`]:
//!
//! ```
//! use fln::functor::{ValueF, cata};
//! use fln::parse_text;
//!
//! let ast = parse_text("nums", "Box (1, [2, 3], { a = 4 })")?;
//! let sum: i128 = cata(&ast, &mut |layer| match layer {
//!     ValueF::Int(i) => i,
//!     ValueF::Tuple(xs) | ValueF::List(xs) => xs.into_iter().sum(),
//!     ValueF::Record(fields) => fields.into_iter().map(|(_, v)| v).sum(),
//!     ValueF::Constructor { args, .. } => args.into_iter().sum(),
//!     _ => 0,
//! });
//! assert_eq!(sum, 10);
//! # Ok::<(), fln::ParseError>(())
//! ```

use fln_ast::{BigInt, Constructor, Float, Value};

/// Non-recursive base functor for [`Value`], parameterized over child positions `R`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ValueF<R> {
    /// `()`
    Unit,
    /// `true` or `false`
    Bool(bool),
    /// Signed integer literal
    Int(i128),
    /// Arbitrary-precision `BigInt` literal
    BigInt(BigInt),
    /// Floating-point literal
    Float(Float),
    /// String literal
    String(String),
    /// `(a, b, ...)`
    Tuple(Vec<R>),
    /// `[a, b, ...]`
    List(Vec<R>),
    /// `{ field = val; ... }`
    Record(Vec<(String, R)>),
    /// `Mod.Con arg1 arg2`
    Constructor {
        /// Module qualification path segments.
        path: Vec<String>,
        /// Constructor name.
        name: String,
        /// Positional child arguments.
        args: Vec<R>,
    },
}

impl<R> ValueF<R> {
    /// Maps a function over every direct child position (`Functor::fmap`).
    pub fn map<B>(self, mut f: impl FnMut(R) -> B) -> ValueF<B> {
        match self {
            Self::Unit => ValueF::Unit,
            Self::Bool(b) => ValueF::Bool(b),
            Self::Int(i) => ValueF::Int(i),
            Self::BigInt(big) => ValueF::BigInt(big),
            Self::Float(d) => ValueF::Float(d),
            Self::String(s) => ValueF::String(s),
            Self::Tuple(xs) => ValueF::Tuple(xs.into_iter().map(f).collect()),
            Self::List(xs) => ValueF::List(xs.into_iter().map(f).collect()),
            Self::Record(fields) => {
                ValueF::Record(fields.into_iter().map(|(k, v)| (k, f(v))).collect())
            }
            Self::Constructor { path, name, args } => ValueF::Constructor {
                path,
                name,
                args: args.into_iter().map(f).collect(),
            },
        }
    }

    /// Maps a fallible function over every direct child position (`Traversable::traverse`).
    pub fn try_map<B, E>(self, mut f: impl FnMut(R) -> Result<B, E>) -> Result<ValueF<B>, E> {
        match self {
            Self::Unit => Ok(ValueF::Unit),
            Self::Bool(b) => Ok(ValueF::Bool(b)),
            Self::Int(i) => Ok(ValueF::Int(i)),
            Self::BigInt(big) => Ok(ValueF::BigInt(big)),
            Self::Float(d) => Ok(ValueF::Float(d)),
            Self::String(s) => Ok(ValueF::String(s)),
            Self::Tuple(xs) => Ok(ValueF::Tuple(
                xs.into_iter().map(f).collect::<Result<Vec<_>, _>>()?,
            )),
            Self::List(xs) => Ok(ValueF::List(
                xs.into_iter().map(f).collect::<Result<Vec<_>, _>>()?,
            )),
            Self::Record(fields) => Ok(ValueF::Record(
                fields
                    .into_iter()
                    .map(|(k, v)| Ok((k, f(v)?)))
                    .collect::<Result<Vec<_>, _>>()?,
            )),
            Self::Constructor { path, name, args } => Ok(ValueF::Constructor {
                path,
                name,
                args: args.into_iter().map(f).collect::<Result<Vec<_>, _>>()?,
            }),
        }
    }
}

/// Projects one layer of an owned [`Value`] into [`ValueF`].
pub fn project(value: Value) -> ValueF<Value> {
    match value {
        Value::Unit => ValueF::Unit,
        Value::Bool(b) => ValueF::Bool(b),
        Value::Int(i) => ValueF::Int(i),
        Value::BigInt(big) => ValueF::BigInt(big),
        Value::Float(d) => ValueF::Float(d),
        Value::String(s) => ValueF::String(s),
        Value::Tuple(xs) => ValueF::Tuple(xs),
        Value::List(xs) => ValueF::List(xs),
        Value::Record(fields) => ValueF::Record(fields.into_iter().collect()),
        Value::Constructor(Constructor { path, name, args }) => {
            ValueF::Constructor { path, name, args }
        }
    }
}

/// Projects one layer of a borrowed [`Value`] without cloning nested children.
pub fn project_ref(value: &Value) -> ValueF<&Value> {
    match value {
        Value::Unit => ValueF::Unit,
        Value::Bool(b) => ValueF::Bool(*b),
        Value::Int(i) => ValueF::Int(*i),
        Value::BigInt(big) => ValueF::BigInt(big.clone()),
        Value::Float(d) => ValueF::Float(*d),
        Value::String(s) => ValueF::String(s.clone()),
        Value::Tuple(xs) => ValueF::Tuple(xs.iter().collect()),
        Value::List(xs) => ValueF::List(xs.iter().collect()),
        Value::Record(fields) => {
            ValueF::Record(fields.iter().map(|(k, v)| (k.clone(), v)).collect())
        }
        Value::Constructor(Constructor { path, name, args }) => ValueF::Constructor {
            path: path.clone(),
            name: name.clone(),
            args: args.iter().collect(),
        },
    }
}

/// Embeds one [`ValueF`] layer back into a [`Value`].
pub fn embed(layer: ValueF<Value>) -> Value {
    match layer {
        ValueF::Unit => Value::Unit,
        ValueF::Bool(b) => Value::Bool(b),
        ValueF::Int(i) => Value::Int(i),
        ValueF::BigInt(big) => Value::BigInt(big),
        ValueF::Float(d) => Value::Float(d),
        ValueF::String(s) => Value::String(s),
        ValueF::Tuple(xs) => Value::Tuple(xs),
        ValueF::List(xs) => Value::List(xs),
        ValueF::Record(fields) => Value::Record(fields.into_iter().collect()),
        ValueF::Constructor { path, name, args } => {
            Value::Constructor(Constructor { path, name, args })
        }
    }
}

/// Bottom-up fold (catamorphism) over a borrowed [`Value`].
pub fn cata<A>(value: &Value, alg: &mut impl FnMut(ValueF<A>) -> A) -> A {
    let layer = project_ref(value).map(|child| cata(child, alg));
    alg(layer)
}

/// Consuming bottom-up fold (catamorphism) over an owned [`Value`].
pub fn cata_owned<A>(value: Value, alg: &mut impl FnMut(ValueF<A>) -> A) -> A {
    let layer = project(value).map(|child| cata_owned(child, alg));
    alg(layer)
}

/// Bottom-up fold (paramorphism) giving the algebra both each original child and its folded result.
pub fn para<'a, A>(value: &'a Value, alg: &mut impl FnMut(ValueF<(&'a Value, A)>) -> A) -> A {
    let layer = project_ref(value).map(|child| (child, para(child, alg)));
    alg(layer)
}

/// Top-down unfold (anamorphism) building a [`Value`] from a seed and coalgebra.
pub fn ana<S>(seed: S, coalg: &mut impl FnMut(S) -> ValueF<S>) -> Value {
    let layer = coalg(seed).map(|next_seed| ana(next_seed, coalg));
    embed(layer)
}

/// Fused unfold-then-fold (hylomorphism) avoiding allocation of an intermediate [`Value`].
pub fn hylo<S, A>(
    seed: S,
    coalg: &mut impl FnMut(S) -> ValueF<S>,
    alg: &mut impl FnMut(ValueF<A>) -> A,
) -> A {
    let layer = coalg(seed).map(|next_seed| hylo(next_seed, coalg, alg));
    alg(layer)
}
