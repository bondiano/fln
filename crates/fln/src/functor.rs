//! Base functors and recursion schemes for unspanned and spanned FLN ASTs.
//!
//! [`ValueF<R>`] factors recursive child positions out of [`Value`], enabling
//! single-layer [`project`]/[`embed`] conversions as well as catamorphisms
//! ([`cata`], [`cata_owned`], [`try_cata`], [`try_cata_owned`]), paramorphisms
//! ([`para`], [`try_para`]), anamorphisms ([`ana`], [`try_ana`]), and
//! hylomorphisms ([`hylo`], [`try_hylo`]).
//!
//! [`SpannedValueF<R>`] provides the same single-layer projection and fold
//! schemes over [`SpannedValue`] trees while retaining byte [`Span`]s, numeric
//! suffixes, string styles, raw literal spellings, and field spans.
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

use std::convert::Infallible;
use std::mem;

use fln_ast::{
    BigInt, Constructor, Float, NumSuffix, Span, Spanned, SpannedConstructor, SpannedField,
    SpannedValue, SpannedValueKind, StringStyle, Value,
};

/// Non-recursive base functor for [`Value`], parameterized over child positions `R`.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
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
    /// Character literal
    Char(char),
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
            Self::Char(c) => ValueF::Char(c),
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
            Self::Char(c) => Ok(ValueF::Char(c)),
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
pub fn project(mut value: Value) -> ValueF<Value> {
    match &mut value {
        Value::Unit => ValueF::Unit,
        Value::Bool(b) => ValueF::Bool(*b),
        Value::Int(i) => ValueF::Int(*i),
        Value::BigInt(big) => ValueF::BigInt(mem::take(big)),
        Value::Float(d) => ValueF::Float(*d),
        Value::Char(c) => ValueF::Char(*c),
        Value::String(s) => ValueF::String(mem::take(s)),
        Value::Tuple(xs) => ValueF::Tuple(mem::take(xs)),
        Value::List(xs) => ValueF::List(mem::take(xs)),
        Value::Record(fields) => ValueF::Record(mem::take(fields).into_iter().collect()),
        Value::Constructor(con) => ValueF::Constructor {
            path: mem::take(&mut con.path),
            name: mem::take(&mut con.name),
            args: mem::take(&mut con.args),
        },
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
        Value::Char(c) => ValueF::Char(*c),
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
        ValueF::Char(c) => Value::Char(c),
        ValueF::String(s) => Value::String(s),
        ValueF::Tuple(xs) => Value::Tuple(xs),
        ValueF::List(xs) => Value::List(xs),
        ValueF::Record(fields) => Value::Record(fields.into_iter().collect()),
        ValueF::Constructor { path, name, args } => {
            Value::Constructor(Constructor { path, name, args })
        }
    }
}

fn unwrap_infallible<T>(res: Result<T, Infallible>) -> T {
    match res {
        Ok(v) => v,
        Err(never) => match never {},
    }
}

enum HyloFrame<S, A> {
    Tuple {
        remaining: Vec<S>,
        built: Vec<A>,
    },
    List {
        remaining: Vec<S>,
        built: Vec<A>,
    },
    Record {
        remaining: Vec<(String, S)>,
        built: Vec<(String, A)>,
        pending_key: Option<String>,
    },
    Constructor {
        path: Vec<String>,
        name: String,
        remaining: Vec<S>,
        built: Vec<A>,
    },
}

enum HyloStep<S, A> {
    Descend(S),
    Finished(A),
}

impl<S, A> HyloFrame<S, A> {
    fn push_child(&mut self, val: A) {
        match self {
            Self::Tuple { built, .. }
            | Self::List { built, .. }
            | Self::Constructor { built, .. } => built.push(val),
            Self::Record {
                built, pending_key, ..
            } => {
                if let Some(key) = pending_key.take() {
                    built.push((key, val));
                }
            }
        }
    }
}

fn push_hylo_layer<S, A, E>(
    layer: ValueF<S>,
    stack: &mut Vec<HyloFrame<S, A>>,
    alg: &mut impl FnMut(ValueF<A>) -> Result<A, E>,
) -> Result<Option<A>, E> {
    match layer {
        ValueF::Unit => alg(ValueF::Unit).map(Some),
        ValueF::Bool(b) => alg(ValueF::Bool(b)).map(Some),
        ValueF::Int(i) => alg(ValueF::Int(i)).map(Some),
        ValueF::BigInt(big) => alg(ValueF::BigInt(big)).map(Some),
        ValueF::Float(d) => alg(ValueF::Float(d)).map(Some),
        ValueF::Char(c) => alg(ValueF::Char(c)).map(Some),
        ValueF::String(s) => alg(ValueF::String(s)).map(Some),
        ValueF::Tuple(mut xs) => {
            let cap = xs.len();
            xs.reverse();
            stack.push(HyloFrame::Tuple {
                remaining: xs,
                built: Vec::with_capacity(cap),
            });
            Ok(None)
        }
        ValueF::List(mut xs) => {
            let cap = xs.len();
            xs.reverse();
            stack.push(HyloFrame::List {
                remaining: xs,
                built: Vec::with_capacity(cap),
            });
            Ok(None)
        }
        ValueF::Record(mut fields) => {
            let cap = fields.len();
            fields.reverse();
            stack.push(HyloFrame::Record {
                remaining: fields,
                built: Vec::with_capacity(cap),
                pending_key: None,
            });
            Ok(None)
        }
        ValueF::Constructor {
            path,
            name,
            mut args,
        } => {
            let cap = args.len();
            args.reverse();
            stack.push(HyloFrame::Constructor {
                path,
                name,
                remaining: args,
                built: Vec::with_capacity(cap),
            });
            Ok(None)
        }
    }
}

fn advance_hylo_stack<S, A, E>(
    stack: &mut Vec<HyloFrame<S, A>>,
    alg: &mut impl FnMut(ValueF<A>) -> Result<A, E>,
) -> Result<HyloStep<S, A>, E> {
    let Some(top) = stack.last_mut() else {
        unreachable!("hylo stack must be non-empty");
    };
    match top {
        HyloFrame::Tuple { remaining, .. }
        | HyloFrame::List { remaining, .. }
        | HyloFrame::Constructor { remaining, .. } => {
            if let Some(next) = remaining.pop() {
                return Ok(HyloStep::Descend(next));
            }
            let layer = match stack.pop().expect("non-empty stack") {
                HyloFrame::Tuple { built, .. } => ValueF::Tuple(built),
                HyloFrame::List { built, .. } => ValueF::List(built),
                HyloFrame::Constructor {
                    path, name, built, ..
                } => ValueF::Constructor {
                    path,
                    name,
                    args: built,
                },
                HyloFrame::Record { .. } => unreachable!(),
            };
            alg(layer).map(HyloStep::Finished)
        }
        HyloFrame::Record {
            remaining,
            pending_key,
            ..
        } => {
            if let Some((k, next)) = remaining.pop() {
                *pending_key = Some(k);
                return Ok(HyloStep::Descend(next));
            }
            let Some(HyloFrame::Record { built, .. }) = stack.pop() else {
                unreachable!();
            };
            alg(ValueF::Record(built)).map(HyloStep::Finished)
        }
    }
}

struct ParaFrame<'a, A> {
    pending_child: Option<&'a Value>,
    kind: ParaKind<'a, A>,
}

enum ParaKind<'a, A> {
    Tuple {
        remaining: Vec<&'a Value>,
        built: Vec<(&'a Value, A)>,
    },
    List {
        remaining: Vec<&'a Value>,
        built: Vec<(&'a Value, A)>,
    },
    Record {
        remaining: Vec<(String, &'a Value)>,
        built: Vec<(String, (&'a Value, A))>,
        pending_key: Option<String>,
    },
    Constructor {
        path: Vec<String>,
        name: String,
        remaining: Vec<&'a Value>,
        built: Vec<(&'a Value, A)>,
    },
}

fn push_para_layer<'a, A, E>(
    layer: ValueF<&'a Value>,
    stack: &mut Vec<ParaFrame<'a, A>>,
    alg: &mut impl FnMut(ValueF<(&'a Value, A)>) -> Result<A, E>,
) -> Result<Option<A>, E> {
    let kind = match layer {
        ValueF::Unit => return alg(ValueF::Unit).map(Some),
        ValueF::Bool(b) => return alg(ValueF::Bool(b)).map(Some),
        ValueF::Int(i) => return alg(ValueF::Int(i)).map(Some),
        ValueF::BigInt(big) => return alg(ValueF::BigInt(big)).map(Some),
        ValueF::Float(d) => return alg(ValueF::Float(d)).map(Some),
        ValueF::Char(c) => return alg(ValueF::Char(c)).map(Some),
        ValueF::String(s) => return alg(ValueF::String(s)).map(Some),
        ValueF::Tuple(mut xs) => {
            let cap = xs.len();
            xs.reverse();
            ParaKind::Tuple {
                remaining: xs,
                built: Vec::with_capacity(cap),
            }
        }
        ValueF::List(mut xs) => {
            let cap = xs.len();
            xs.reverse();
            ParaKind::List {
                remaining: xs,
                built: Vec::with_capacity(cap),
            }
        }
        ValueF::Record(mut fields) => {
            let cap = fields.len();
            fields.reverse();
            ParaKind::Record {
                remaining: fields,
                built: Vec::with_capacity(cap),
                pending_key: None,
            }
        }
        ValueF::Constructor {
            path,
            name,
            mut args,
        } => {
            let cap = args.len();
            args.reverse();
            ParaKind::Constructor {
                path,
                name,
                remaining: args,
                built: Vec::with_capacity(cap),
            }
        }
    };
    stack.push(ParaFrame {
        pending_child: None,
        kind,
    });
    Ok(None)
}

fn advance_para_stack<'a, A, E>(
    stack: &mut Vec<ParaFrame<'a, A>>,
    alg: &mut impl FnMut(ValueF<(&'a Value, A)>) -> Result<A, E>,
) -> Result<HyloStep<&'a Value, A>, E> {
    let Some(top) = stack.last_mut() else {
        unreachable!("para stack must be non-empty");
    };
    match &mut top.kind {
        ParaKind::Tuple { remaining, .. }
        | ParaKind::List { remaining, .. }
        | ParaKind::Constructor { remaining, .. } => {
            if let Some(next) = remaining.pop() {
                top.pending_child = Some(next);
                return Ok(HyloStep::Descend(next));
            }
            let layer = match stack.pop().expect("non-empty stack").kind {
                ParaKind::Tuple { built, .. } => ValueF::Tuple(built),
                ParaKind::List { built, .. } => ValueF::List(built),
                ParaKind::Constructor {
                    path, name, built, ..
                } => ValueF::Constructor {
                    path,
                    name,
                    args: built,
                },
                ParaKind::Record { .. } => unreachable!(),
            };
            alg(layer).map(HyloStep::Finished)
        }
        ParaKind::Record {
            remaining,
            pending_key,
            ..
        } => {
            if let Some((k, next)) = remaining.pop() {
                *pending_key = Some(k);
                top.pending_child = Some(next);
                return Ok(HyloStep::Descend(next));
            }
            let Some(ParaFrame {
                kind: ParaKind::Record { built, .. },
                ..
            }) = stack.pop()
            else {
                unreachable!();
            };
            alg(ValueF::Record(built)).map(HyloStep::Finished)
        }
    }
}

/// Bottom-up fold (catamorphism) over a borrowed [`Value`].
pub fn cata<A>(value: &Value, alg: &mut impl FnMut(ValueF<A>) -> A) -> A {
    unwrap_infallible(try_cata(value, &mut |layer| Ok(alg(layer))))
}

/// Fallible bottom-up fold over a borrowed [`Value`], short-circuiting on the first error.
pub fn try_cata<A, E>(
    value: &Value,
    alg: &mut impl FnMut(ValueF<A>) -> Result<A, E>,
) -> Result<A, E> {
    try_hylo(value, &mut |v| Ok(project_ref(v)), alg)
}

/// Consuming bottom-up fold (catamorphism) over an owned [`Value`].
pub fn cata_owned<A>(value: Value, alg: &mut impl FnMut(ValueF<A>) -> A) -> A {
    unwrap_infallible(try_cata_owned(value, &mut |layer| Ok(alg(layer))))
}

/// Fallible consuming bottom-up fold over an owned [`Value`], short-circuiting on the first error.
pub fn try_cata_owned<A, E>(
    value: Value,
    alg: &mut impl FnMut(ValueF<A>) -> Result<A, E>,
) -> Result<A, E> {
    try_hylo(value, &mut |v| Ok(project(v)), alg)
}

/// Bottom-up fold (paramorphism) giving the algebra both each original child and its folded result.
pub fn para<'a, A>(value: &'a Value, alg: &mut impl FnMut(ValueF<(&'a Value, A)>) -> A) -> A {
    unwrap_infallible(try_para(value, &mut |layer| Ok(alg(layer))))
}

/// Fallible bottom-up paramorphism over a borrowed [`Value`].
pub fn try_para<'a, A, E>(
    value: &'a Value,
    alg: &mut impl FnMut(ValueF<(&'a Value, A)>) -> Result<A, E>,
) -> Result<A, E> {
    let mut stack: Vec<ParaFrame<'a, A>> = Vec::new();
    let mut current = Some(value);
    let mut finished: Option<A> = None;

    loop {
        if let Some(node) = current.take() {
            finished = push_para_layer(project_ref(node), &mut stack, alg)?;
        }
        if let Some(val) = finished.take() {
            let Some(top) = stack.last_mut() else {
                return Ok(val);
            };
            let child = top.pending_child.take().expect("active child");
            match &mut top.kind {
                ParaKind::Tuple { built, .. }
                | ParaKind::List { built, .. }
                | ParaKind::Constructor { built, .. } => built.push((child, val)),
                ParaKind::Record {
                    built, pending_key, ..
                } => {
                    if let Some(key) = pending_key.take() {
                        built.push((key, (child, val)));
                    }
                }
            }
        }
        match advance_para_stack(&mut stack, alg)? {
            HyloStep::Descend(next) => current = Some(next),
            HyloStep::Finished(val) => finished = Some(val),
        }
    }
}

/// Top-down unfold (anamorphism) building a [`Value`] from a seed and coalgebra.
pub fn ana<S>(seed: S, coalg: &mut impl FnMut(S) -> ValueF<S>) -> Value {
    unwrap_infallible(try_ana(seed, &mut |s| Ok(coalg(s))))
}

/// Fallible top-down unfold building a [`Value`] from a seed and fallible coalgebra.
pub fn try_ana<S, E>(
    seed: S,
    coalg: &mut impl FnMut(S) -> Result<ValueF<S>, E>,
) -> Result<Value, E> {
    try_hylo(seed, coalg, &mut |layer| Ok(embed(layer)))
}

/// Fused unfold-then-fold (hylomorphism) avoiding allocation of an intermediate [`Value`].
pub fn hylo<S, A>(
    seed: S,
    coalg: &mut impl FnMut(S) -> ValueF<S>,
    alg: &mut impl FnMut(ValueF<A>) -> A,
) -> A {
    unwrap_infallible(try_hylo(seed, &mut |s| Ok(coalg(s)), &mut |layer| {
        Ok(alg(layer))
    }))
}

/// Fallible fused unfold-then-fold (hylomorphism) short-circuiting on either coalgebra or algebra errors.
pub fn try_hylo<S, A, E>(
    seed: S,
    coalg: &mut impl FnMut(S) -> Result<ValueF<S>, E>,
    alg: &mut impl FnMut(ValueF<A>) -> Result<A, E>,
) -> Result<A, E> {
    let mut stack: Vec<HyloFrame<S, A>> = Vec::new();
    let mut current = Some(seed);
    let mut finished: Option<A> = None;

    loop {
        if let Some(s) = current.take() {
            let layer = coalg(s)?;
            finished = push_hylo_layer(layer, &mut stack, alg)?;
        }
        if let Some(val) = finished.take() {
            let Some(top) = stack.last_mut() else {
                return Ok(val);
            };
            top.push_child(val);
        }
        match advance_hylo_stack(&mut stack, alg)? {
            HyloStep::Descend(next) => current = Some(next),
            HyloStep::Finished(val) => finished = Some(val),
        }
    }
}

// ---------------------------------------------------------------------------
// Spanned base functor and recursion schemes
// ---------------------------------------------------------------------------

/// One field inside [`SpannedValueKindF::Record`], parameterized over child position `R`.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct SpannedFieldF<R> {
    /// Field label together with its source span.
    pub name: Spanned<String>,
    /// Mapped child value.
    pub value: R,
    /// Full span covering `name = value`.
    pub span: Span,
}

/// Non-recursive payload of [`SpannedValueF<R>`], parameterized over child positions `R`.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub enum SpannedValueKindF<R> {
    /// `()`
    Unit,
    /// `true` or `false`
    Bool(bool),
    /// Signed integer literal with optional suffix and raw spelling.
    Int {
        /// Decoded integer value.
        value: i128,
        /// Optional Flick integer suffix.
        suffix: Option<NumSuffix>,
        /// Optional preserved raw literal spelling.
        raw: Option<String>,
    },
    /// Arbitrary-precision `BigInt` literal.
    BigInt {
        /// Decoded `BigInt` value.
        value: BigInt,
        /// Optional preserved raw literal spelling.
        raw: Option<String>,
    },
    /// Floating-point literal with optional suffix and raw spelling.
    Float {
        /// Decoded floating-point value.
        value: Float,
        /// Optional `f32` suffix.
        suffix: Option<NumSuffix>,
        /// Optional preserved raw literal spelling.
        raw: Option<String>,
    },
    /// Character literal with optional preserved raw spelling.
    Char {
        /// Decoded character scalar.
        value: char,
        /// Optional preserved raw literal spelling.
        raw: Option<String>,
    },
    /// String literal with preserved style and optional raw spelling.
    String {
        /// Decoded string content.
        value: String,
        /// Lexical form of the string literal.
        style: StringStyle,
        /// Optional preserved raw token.
        raw: Option<String>,
    },
    /// `(a,)` or `(a, b, ...)`
    Tuple(Vec<R>),
    /// `[a, b, ...]`
    List(Vec<R>),
    /// `{ f = v; ... }` preserving source field order and spans.
    Record(Vec<SpannedFieldF<R>>),
    /// `Mod.Con arg1 arg2` preserving spans on every segment.
    Constructor {
        /// Spanned module qualification path segments.
        path: Vec<Spanned<String>>,
        /// Spanned constructor name.
        name: Spanned<String>,
        /// Positional child arguments.
        args: Vec<R>,
    },
}

/// Non-recursive base functor for [`SpannedValue`], pairing [`SpannedValueKindF<R>`] with its [`Span`].
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct SpannedValueF<R> {
    /// Non-recursive payload with child positions parameterized by `R`.
    pub kind: SpannedValueKindF<R>,
    /// Source byte span of this expression.
    pub span: Span,
}

impl<R> SpannedValueF<R> {
    /// Maps a function over every direct child position while retaining all spans.
    pub fn map<B>(self, mut f: impl FnMut(R) -> B) -> SpannedValueF<B> {
        let kind = match self.kind {
            SpannedValueKindF::Unit => SpannedValueKindF::Unit,
            SpannedValueKindF::Bool(b) => SpannedValueKindF::Bool(b),
            SpannedValueKindF::Int { value, suffix, raw } => {
                SpannedValueKindF::Int { value, suffix, raw }
            }
            SpannedValueKindF::BigInt { value, raw } => SpannedValueKindF::BigInt { value, raw },
            SpannedValueKindF::Float { value, suffix, raw } => {
                SpannedValueKindF::Float { value, suffix, raw }
            }
            SpannedValueKindF::Char { value, raw } => SpannedValueKindF::Char { value, raw },
            SpannedValueKindF::String { value, style, raw } => {
                SpannedValueKindF::String { value, style, raw }
            }
            SpannedValueKindF::Tuple(xs) => {
                SpannedValueKindF::Tuple(xs.into_iter().map(f).collect())
            }
            SpannedValueKindF::List(xs) => SpannedValueKindF::List(xs.into_iter().map(f).collect()),
            SpannedValueKindF::Record(fields) => SpannedValueKindF::Record(
                fields
                    .into_iter()
                    .map(|field| SpannedFieldF {
                        name: field.name,
                        value: f(field.value),
                        span: field.span,
                    })
                    .collect(),
            ),
            SpannedValueKindF::Constructor { path, name, args } => SpannedValueKindF::Constructor {
                path,
                name,
                args: args.into_iter().map(f).collect(),
            },
        };
        SpannedValueF {
            kind,
            span: self.span,
        }
    }

    /// Maps a fallible function over every direct child position while retaining all spans.
    pub fn try_map<B, E>(
        self,
        mut f: impl FnMut(R) -> Result<B, E>,
    ) -> Result<SpannedValueF<B>, E> {
        let kind = match self.kind {
            SpannedValueKindF::Unit => SpannedValueKindF::Unit,
            SpannedValueKindF::Bool(b) => SpannedValueKindF::Bool(b),
            SpannedValueKindF::Int { value, suffix, raw } => {
                SpannedValueKindF::Int { value, suffix, raw }
            }
            SpannedValueKindF::BigInt { value, raw } => SpannedValueKindF::BigInt { value, raw },
            SpannedValueKindF::Float { value, suffix, raw } => {
                SpannedValueKindF::Float { value, suffix, raw }
            }
            SpannedValueKindF::Char { value, raw } => SpannedValueKindF::Char { value, raw },
            SpannedValueKindF::String { value, style, raw } => {
                SpannedValueKindF::String { value, style, raw }
            }
            SpannedValueKindF::Tuple(xs) => {
                SpannedValueKindF::Tuple(xs.into_iter().map(f).collect::<Result<Vec<_>, _>>()?)
            }
            SpannedValueKindF::List(xs) => {
                SpannedValueKindF::List(xs.into_iter().map(f).collect::<Result<Vec<_>, _>>()?)
            }
            SpannedValueKindF::Record(fields) => SpannedValueKindF::Record(
                fields
                    .into_iter()
                    .map(|field| {
                        Ok(SpannedFieldF {
                            name: field.name,
                            value: f(field.value)?,
                            span: field.span,
                        })
                    })
                    .collect::<Result<Vec<_>, _>>()?,
            ),
            SpannedValueKindF::Constructor { path, name, args } => SpannedValueKindF::Constructor {
                path,
                name,
                args: args.into_iter().map(f).collect::<Result<Vec<_>, _>>()?,
            },
        };
        Ok(SpannedValueF {
            kind,
            span: self.span,
        })
    }
}

/// Projects one layer of an owned [`SpannedValue`] into [`SpannedValueF`].
pub fn project_spanned(value: SpannedValue) -> SpannedValueF<SpannedValue> {
    let (kind, span) = value.into_parts();
    let mapped = match kind {
        SpannedValueKind::Unit => SpannedValueKindF::Unit,
        SpannedValueKind::Bool(b) => SpannedValueKindF::Bool(b),
        SpannedValueKind::Int { value, suffix, raw } => {
            SpannedValueKindF::Int { value, suffix, raw }
        }
        SpannedValueKind::BigInt { value, raw } => SpannedValueKindF::BigInt { value, raw },
        SpannedValueKind::Float { value, suffix, raw } => {
            SpannedValueKindF::Float { value, suffix, raw }
        }
        SpannedValueKind::Char { value, raw } => SpannedValueKindF::Char { value, raw },
        SpannedValueKind::String { value, style, raw } => {
            SpannedValueKindF::String { value, style, raw }
        }
        SpannedValueKind::Tuple(xs) => SpannedValueKindF::Tuple(xs),
        SpannedValueKind::List(xs) => SpannedValueKindF::List(xs),
        SpannedValueKind::Record(fields) => SpannedValueKindF::Record(
            fields
                .into_iter()
                .map(|field| SpannedFieldF {
                    name: field.name,
                    value: field.value,
                    span: field.span,
                })
                .collect(),
        ),
        SpannedValueKind::Constructor(SpannedConstructor { path, name, args }) => {
            SpannedValueKindF::Constructor { path, name, args }
        }
    };
    SpannedValueF { kind: mapped, span }
}

/// Projects one layer of a borrowed [`SpannedValue`] without cloning nested children.
pub fn project_spanned_ref(value: &SpannedValue) -> SpannedValueF<&SpannedValue> {
    let mapped = match &value.kind {
        SpannedValueKind::Unit => SpannedValueKindF::Unit,
        SpannedValueKind::Bool(b) => SpannedValueKindF::Bool(*b),
        SpannedValueKind::Int { value, suffix, raw } => SpannedValueKindF::Int {
            value: *value,
            suffix: *suffix,
            raw: raw.clone(),
        },
        SpannedValueKind::BigInt { value, raw } => SpannedValueKindF::BigInt {
            value: value.clone(),
            raw: raw.clone(),
        },
        SpannedValueKind::Float { value, suffix, raw } => SpannedValueKindF::Float {
            value: *value,
            suffix: *suffix,
            raw: raw.clone(),
        },
        SpannedValueKind::Char { value, raw } => SpannedValueKindF::Char {
            value: *value,
            raw: raw.clone(),
        },
        SpannedValueKind::String { value, style, raw } => SpannedValueKindF::String {
            value: value.clone(),
            style: *style,
            raw: raw.clone(),
        },
        SpannedValueKind::Tuple(xs) => SpannedValueKindF::Tuple(xs.iter().collect()),
        SpannedValueKind::List(xs) => SpannedValueKindF::List(xs.iter().collect()),
        SpannedValueKind::Record(fields) => SpannedValueKindF::Record(
            fields
                .iter()
                .map(|field| SpannedFieldF {
                    name: field.name.clone(),
                    value: &field.value,
                    span: field.span,
                })
                .collect(),
        ),
        SpannedValueKind::Constructor(SpannedConstructor { path, name, args }) => {
            SpannedValueKindF::Constructor {
                path: path.clone(),
                name: name.clone(),
                args: args.iter().collect(),
            }
        }
    };
    SpannedValueF {
        kind: mapped,
        span: value.span,
    }
}

/// Embeds one [`SpannedValueF`] layer back into a [`SpannedValue`].
pub fn embed_spanned(layer: SpannedValueF<SpannedValue>) -> SpannedValue {
    let kind = match layer.kind {
        SpannedValueKindF::Unit => SpannedValueKind::Unit,
        SpannedValueKindF::Bool(b) => SpannedValueKind::Bool(b),
        SpannedValueKindF::Int { value, suffix, raw } => {
            SpannedValueKind::Int { value, suffix, raw }
        }
        SpannedValueKindF::BigInt { value, raw } => SpannedValueKind::BigInt { value, raw },
        SpannedValueKindF::Float { value, suffix, raw } => {
            SpannedValueKind::Float { value, suffix, raw }
        }
        SpannedValueKindF::Char { value, raw } => SpannedValueKind::Char { value, raw },
        SpannedValueKindF::String { value, style, raw } => {
            SpannedValueKind::String { value, style, raw }
        }
        SpannedValueKindF::Tuple(xs) => SpannedValueKind::Tuple(xs),
        SpannedValueKindF::List(xs) => SpannedValueKind::List(xs),
        SpannedValueKindF::Record(fields) => SpannedValueKind::Record(
            fields
                .into_iter()
                .map(|field| SpannedField {
                    name: field.name,
                    value: field.value,
                    span: field.span,
                })
                .collect(),
        ),
        SpannedValueKindF::Constructor { path, name, args } => {
            SpannedValueKind::Constructor(SpannedConstructor { path, name, args })
        }
    };
    SpannedValue::new(kind, layer.span)
}

struct SpannedFoldFrame<'a, B> {
    span: Span,
    pending_child: Option<&'a SpannedValue>,
    kind: SpannedFoldKind<'a, B>,
}

enum SpannedFoldKind<'a, B> {
    Tuple {
        remaining: Vec<&'a SpannedValue>,
        built: Vec<B>,
    },
    List {
        remaining: Vec<&'a SpannedValue>,
        built: Vec<B>,
    },
    Record {
        remaining: Vec<SpannedFieldF<&'a SpannedValue>>,
        built: Vec<SpannedFieldF<B>>,
        pending_field: Option<(Spanned<String>, Span)>,
    },
    Constructor {
        path: Vec<Spanned<String>>,
        name: Spanned<String>,
        remaining: Vec<&'a SpannedValue>,
        built: Vec<B>,
    },
}

fn push_spanned_layer<'a, A, B, E>(
    layer: SpannedValueF<&'a SpannedValue>,
    stack: &mut Vec<SpannedFoldFrame<'a, B>>,
    alg: &mut impl FnMut(SpannedValueF<B>) -> Result<A, E>,
) -> Result<Option<A>, E> {
    let span = layer.span;
    let leaf = |kind: SpannedValueKindF<B>| SpannedValueF { kind, span };
    let kind = match layer.kind {
        SpannedValueKindF::Unit => return alg(leaf(SpannedValueKindF::Unit)).map(Some),
        SpannedValueKindF::Bool(b) => return alg(leaf(SpannedValueKindF::Bool(b))).map(Some),
        SpannedValueKindF::Int { value, suffix, raw } => {
            return alg(leaf(SpannedValueKindF::Int { value, suffix, raw })).map(Some);
        }
        SpannedValueKindF::BigInt { value, raw } => {
            return alg(leaf(SpannedValueKindF::BigInt { value, raw })).map(Some);
        }
        SpannedValueKindF::Float { value, suffix, raw } => {
            return alg(leaf(SpannedValueKindF::Float { value, suffix, raw })).map(Some);
        }
        SpannedValueKindF::Char { value, raw } => {
            return alg(leaf(SpannedValueKindF::Char { value, raw })).map(Some);
        }
        SpannedValueKindF::String { value, style, raw } => {
            return alg(leaf(SpannedValueKindF::String { value, style, raw })).map(Some);
        }
        SpannedValueKindF::Tuple(mut xs) => {
            let cap = xs.len();
            xs.reverse();
            SpannedFoldKind::Tuple {
                remaining: xs,
                built: Vec::with_capacity(cap),
            }
        }
        SpannedValueKindF::List(mut xs) => {
            let cap = xs.len();
            xs.reverse();
            SpannedFoldKind::List {
                remaining: xs,
                built: Vec::with_capacity(cap),
            }
        }
        SpannedValueKindF::Record(mut fields) => {
            let cap = fields.len();
            fields.reverse();
            SpannedFoldKind::Record {
                remaining: fields,
                built: Vec::with_capacity(cap),
                pending_field: None,
            }
        }
        SpannedValueKindF::Constructor {
            path,
            name,
            mut args,
        } => {
            let cap = args.len();
            args.reverse();
            SpannedFoldKind::Constructor {
                path,
                name,
                remaining: args,
                built: Vec::with_capacity(cap),
            }
        }
    };
    stack.push(SpannedFoldFrame {
        span,
        pending_child: None,
        kind,
    });
    Ok(None)
}

fn advance_spanned_stack<'a, A, B, E>(
    stack: &mut Vec<SpannedFoldFrame<'a, B>>,
    alg: &mut impl FnMut(SpannedValueF<B>) -> Result<A, E>,
) -> Result<HyloStep<&'a SpannedValue, A>, E> {
    let Some(top) = stack.last_mut() else {
        unreachable!("spanned fold stack must be non-empty");
    };
    match &mut top.kind {
        SpannedFoldKind::Tuple { remaining, .. }
        | SpannedFoldKind::List { remaining, .. }
        | SpannedFoldKind::Constructor { remaining, .. } => {
            if let Some(next) = remaining.pop() {
                top.pending_child = Some(next);
                return Ok(HyloStep::Descend(next));
            }
            let frame = stack.pop().expect("non-empty stack");
            let kind = match frame.kind {
                SpannedFoldKind::Tuple { built, .. } => SpannedValueKindF::Tuple(built),
                SpannedFoldKind::List { built, .. } => SpannedValueKindF::List(built),
                SpannedFoldKind::Constructor {
                    path, name, built, ..
                } => SpannedValueKindF::Constructor {
                    path,
                    name,
                    args: built,
                },
                SpannedFoldKind::Record { .. } => unreachable!(),
            };
            alg(SpannedValueF {
                kind,
                span: frame.span,
            })
            .map(HyloStep::Finished)
        }
        SpannedFoldKind::Record {
            remaining,
            pending_field,
            ..
        } => {
            if let Some(field) = remaining.pop() {
                *pending_field = Some((field.name, field.span));
                top.pending_child = Some(field.value);
                return Ok(HyloStep::Descend(field.value));
            }
            let Some(SpannedFoldFrame {
                span,
                kind: SpannedFoldKind::Record { built, .. },
                ..
            }) = stack.pop()
            else {
                unreachable!();
            };
            alg(SpannedValueF {
                kind: SpannedValueKindF::Record(built),
                span,
            })
            .map(HyloStep::Finished)
        }
    }
}

fn try_fold_spanned_ref<'a, A, B, E>(
    value: &'a SpannedValue,
    alg: &mut impl FnMut(SpannedValueF<B>) -> Result<A, E>,
    wrap: &mut impl FnMut(&'a SpannedValue, A) -> B,
) -> Result<A, E> {
    let mut stack: Vec<SpannedFoldFrame<'a, B>> = Vec::new();
    let mut current = Some(value);
    let mut finished: Option<A> = None;

    loop {
        if let Some(node) = current.take() {
            finished = push_spanned_layer(project_spanned_ref(node), &mut stack, alg)?;
        }
        if let Some(val) = finished.take() {
            let Some(top) = stack.last_mut() else {
                return Ok(val);
            };
            let child = top.pending_child.take().expect("active child");
            let wrapped = wrap(child, val);
            match &mut top.kind {
                SpannedFoldKind::Tuple { built, .. }
                | SpannedFoldKind::List { built, .. }
                | SpannedFoldKind::Constructor { built, .. } => built.push(wrapped),
                SpannedFoldKind::Record {
                    built,
                    pending_field,
                    ..
                } => {
                    if let Some((name, span)) = pending_field.take() {
                        built.push(SpannedFieldF {
                            name,
                            value: wrapped,
                            span,
                        });
                    }
                }
            }
        }
        match advance_spanned_stack(&mut stack, alg)? {
            HyloStep::Descend(next) => current = Some(next),
            HyloStep::Finished(val) => finished = Some(val),
        }
    }
}

/// Bottom-up fold (catamorphism) over a borrowed [`SpannedValue`].
pub fn cata_spanned<A>(value: &SpannedValue, alg: &mut impl FnMut(SpannedValueF<A>) -> A) -> A {
    unwrap_infallible(try_cata_spanned(value, &mut |layer| Ok(alg(layer))))
}

/// Fallible bottom-up fold over a borrowed [`SpannedValue`].
pub fn try_cata_spanned<A, E>(
    value: &SpannedValue,
    alg: &mut impl FnMut(SpannedValueF<A>) -> Result<A, E>,
) -> Result<A, E> {
    try_fold_spanned_ref(value, alg, &mut |_, res| res)
}

/// Bottom-up paramorphism over a borrowed [`SpannedValue`].
pub fn para_spanned<'a, A>(
    value: &'a SpannedValue,
    alg: &mut impl FnMut(SpannedValueF<(&'a SpannedValue, A)>) -> A,
) -> A {
    unwrap_infallible(try_para_spanned(value, &mut |layer| Ok(alg(layer))))
}

/// Fallible bottom-up paramorphism over a borrowed [`SpannedValue`].
pub fn try_para_spanned<'a, A, E>(
    value: &'a SpannedValue,
    alg: &mut impl FnMut(SpannedValueF<(&'a SpannedValue, A)>) -> Result<A, E>,
) -> Result<A, E> {
    try_fold_spanned_ref(value, alg, &mut |node, res| (node, res))
}
