//! Optional `serde` implementations for core FLN AST types.

use alloc::borrow::ToOwned as _;
use alloc::collections::{BTreeMap, BTreeSet};
use alloc::string::String;
use alloc::vec;
use alloc::vec::Vec;
use core::fmt;
use core::marker::PhantomData;
use core::mem;

use fln_literals::is_valid_record_field;
use serde::de::{
    Deserialize, Deserializer, Error as DeError, IgnoredAny, MapAccess, SeqAccess, Visitor,
};
use serde::ser::{
    Error as SerError, Serialize, SerializeMap, SerializeSeq, SerializeStruct, SerializeTuple,
    Serializer,
};

use crate::bigint::BigInt;
use crate::float::Float;
use crate::span::{Span, Spanned};
use crate::value::{Constructor, Value};

/// Internal struct marker used by `Spanned<T>` and `fln::serde` to carry source byte spans.
#[doc(hidden)]
pub const SPANNED_NAME: &str = "$__fln_private_Spanned";

/// Internal field name for [`Span::start`] inside [`SPANNED_NAME`].
#[doc(hidden)]
pub const SPANNED_START: &str = "$__fln_private_start";

/// Internal field name for [`Span::end`] inside [`SPANNED_NAME`].
#[doc(hidden)]
pub const SPANNED_END: &str = "$__fln_private_end";

/// Internal field name for the wrapped value inside [`SPANNED_NAME`].
#[doc(hidden)]
pub const SPANNED_VALUE: &str = "$__fln_private_value";

/// Internal newtype marker allowing `BigInt` to round-trip through `fln::serde` as `Value::BigInt`.
#[doc(hidden)]
pub const BIGINT_NEWTYPE: &str = "$__fln_private_BigInt";

impl Serialize for Span {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        let mut st = serializer.serialize_struct("Span", 2)?;
        st.serialize_field("start", &self.start)?;
        st.serialize_field("end", &self.end)?;
        st.end()
    }
}

impl<'de> Deserialize<'de> for Span {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        struct SpanVisitor;

        impl<'de> Visitor<'de> for SpanVisitor {
            type Value = Span;

            fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                f.write_str("a Span record `{ start = ..., end = ... }` or 2-tuple `(start, end)`")
            }

            fn visit_seq<A: SeqAccess<'de>>(self, mut seq: A) -> Result<Self::Value, A::Error> {
                let start = seq
                    .next_element()?
                    .ok_or_else(|| DeError::invalid_length(0, &self))?;
                let end = seq
                    .next_element()?
                    .ok_or_else(|| DeError::invalid_length(1, &self))?;
                if seq.next_element::<IgnoredAny>()?.is_some() {
                    return Err(DeError::invalid_length(3, &self));
                }
                Ok(Span::new(start, end))
            }

            fn visit_map<A: MapAccess<'de>>(self, mut map: A) -> Result<Self::Value, A::Error> {
                let mut start = None;
                let mut end = None;
                while let Some(key) = map.next_key::<String>()? {
                    match key.as_str() {
                        "start" => {
                            if start.is_some() {
                                return Err(DeError::duplicate_field("start"));
                            }
                            start = Some(map.next_value()?);
                        }
                        "end" => {
                            if end.is_some() {
                                return Err(DeError::duplicate_field("end"));
                            }
                            end = Some(map.next_value()?);
                        }
                        other => return Err(DeError::unknown_field(other, &["start", "end"])),
                    }
                }
                let start = start.ok_or_else(|| DeError::missing_field("start"))?;
                let end = end.ok_or_else(|| DeError::missing_field("end"))?;
                Ok(Span::new(start, end))
            }
        }

        deserializer.deserialize_struct("Span", &["start", "end"], SpanVisitor)
    }
}

impl<T: Serialize> Serialize for Spanned<T> {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        self.get_ref().serialize(serializer)
    }
}

impl<'de, T: Deserialize<'de>> Deserialize<'de> for Spanned<T> {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        struct SpannedVisitor<T>(PhantomData<T>);

        impl<'de, T: Deserialize<'de>> Visitor<'de> for SpannedVisitor<T> {
            type Value = Spanned<T>;

            fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                f.write_str("a spanned FLN value from `fln::serde::from_spanned_str` or `from_spanned_value`")
            }

            fn visit_map<A: MapAccess<'de>>(self, mut map: A) -> Result<Self::Value, A::Error> {
                let mut start = None;
                let mut end = None;
                let mut value = None;
                while let Some(key) = map.next_key::<String>()? {
                    match key.as_str() {
                        SPANNED_START => start = Some(map.next_value::<usize>()?),
                        SPANNED_END => end = Some(map.next_value::<usize>()?),
                        SPANNED_VALUE => value = Some(map.next_value::<T>()?),
                        _ => {
                            return Err(DeError::custom(
                                "`Spanned<T>` requires a spanned FLN deserializer (`fln::serde::from_spanned_str` or `from_spanned_value`)",
                            ));
                        }
                    }
                }
                match (start, end, value) {
                    (Some(start), Some(end), Some(value)) => {
                        Ok(Spanned::new(value, Span::new(start, end)))
                    }
                    _ => Err(DeError::custom(
                        "`Spanned<T>` requires a spanned FLN deserializer (`fln::serde::from_spanned_str` or `from_spanned_value`)",
                    )),
                }
            }
        }

        deserializer.deserialize_struct(
            SPANNED_NAME,
            &[SPANNED_START, SPANNED_END, SPANNED_VALUE],
            SpannedVisitor(PhantomData),
        )
    }
}

impl Serialize for BigInt {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.serialize_newtype_struct(BIGINT_NEWTYPE, self.as_str())
    }
}

impl<'de> Deserialize<'de> for BigInt {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        struct BigIntVisitor;

        impl<'de> Visitor<'de> for BigIntVisitor {
            type Value = BigInt;

            fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                f.write_str("an integer or decimal BigInt string")
            }

            fn visit_i64<E: DeError>(self, v: i64) -> Result<Self::Value, E> {
                Ok(BigInt::from(v))
            }

            fn visit_i128<E: DeError>(self, v: i128) -> Result<Self::Value, E> {
                Ok(BigInt::from(v))
            }

            fn visit_u64<E: DeError>(self, v: u64) -> Result<Self::Value, E> {
                Ok(BigInt::from(v))
            }

            fn visit_u128<E: DeError>(self, v: u128) -> Result<Self::Value, E> {
                Ok(BigInt::from(v))
            }

            fn visit_str<E: DeError>(self, v: &str) -> Result<Self::Value, E> {
                BigInt::parse(v).map_err(DeError::custom)
            }

            fn visit_newtype_struct<D: Deserializer<'de>>(
                self,
                deserializer: D,
            ) -> Result<Self::Value, D::Error> {
                deserializer.deserialize_any(BigIntInnerVisitor)
            }
        }

        struct BigIntInnerVisitor;

        impl Visitor<'_> for BigIntInnerVisitor {
            type Value = BigInt;

            fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                f.write_str("an integer or decimal BigInt string")
            }

            fn visit_i64<E: DeError>(self, v: i64) -> Result<Self::Value, E> {
                Ok(BigInt::from(v))
            }

            fn visit_i128<E: DeError>(self, v: i128) -> Result<Self::Value, E> {
                Ok(BigInt::from(v))
            }

            fn visit_u64<E: DeError>(self, v: u64) -> Result<Self::Value, E> {
                Ok(BigInt::from(v))
            }

            fn visit_u128<E: DeError>(self, v: u128) -> Result<Self::Value, E> {
                Ok(BigInt::from(v))
            }

            fn visit_str<E: DeError>(self, v: &str) -> Result<Self::Value, E> {
                BigInt::parse(v).map_err(DeError::custom)
            }
        }

        deserializer.deserialize_newtype_struct(BIGINT_NEWTYPE, BigIntVisitor)
    }
}

impl Serialize for Float {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        if !self.is_finite() {
            return Err(SerError::custom(
                "cannot serialize non-finite float (`NaN`/`inf`) as FLN/Flick literal",
            ));
        }
        serializer.serialize_f64(self.into_inner())
    }
}

impl<'de> Deserialize<'de> for Float {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let raw = f64::deserialize(deserializer)?;
        Self::try_new(raw).map_err(DeError::custom)
    }
}

impl Serialize for Value {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        match self {
            Self::Unit => serializer.serialize_unit(),
            Self::Bool(b) => serializer.serialize_bool(*b),
            Self::Int(n) => serialize_i128(*n, serializer),
            Self::BigInt(big) => big.serialize(serializer),
            Self::Float(f) => f.serialize(serializer),
            Self::Char(c) => serializer.serialize_char(*c),
            Self::String(s) => serializer.serialize_str(s),
            Self::Tuple(items) => {
                if items.is_empty() {
                    serializer.serialize_unit()
                } else {
                    let mut tup = serializer.serialize_tuple(items.len())?;
                    for item in items {
                        tup.serialize_element(item)?;
                    }
                    tup.end()
                }
            }
            Self::List(items) => {
                let mut seq = serializer.serialize_seq(Some(items.len()))?;
                for item in items {
                    seq.serialize_element(item)?;
                }
                seq.end()
            }
            Self::Record(fields) => {
                let mut map = serializer.serialize_map(Some(fields.len()))?;
                for (k, v) in fields {
                    map.serialize_entry(k, v)?;
                }
                map.end()
            }
            Self::Constructor(con) => serialize_constructor(con, serializer),
        }
    }
}

fn serialize_i128<S: Serializer>(n: i128, serializer: S) -> Result<S::Ok, S::Error> {
    if let Ok(v) = i64::try_from(n) {
        serializer.serialize_i64(v)
    } else if let Ok(v) = u64::try_from(n) {
        serializer.serialize_u64(v)
    } else {
        serializer.serialize_i128(n)
    }
}

fn serialize_constructor<S: Serializer>(
    con: &Constructor,
    serializer: S,
) -> Result<S::Ok, S::Error> {
    if con.path.is_empty() && con.name == "None" && con.args.is_empty() {
        return serializer.serialize_none();
    }
    if con.path.is_empty()
        && con.name == "Some"
        && let [inner] = con.args.as_slice()
    {
        return serializer.serialize_some(inner);
    }
    if con.path.is_empty()
        && con.name == "Map"
        && let [Value::List(entries)] = con.args.as_slice()
        && entries
            .iter()
            .all(|item| matches!(item, Value::Tuple(pair) if pair.len() == 2))
    {
        let mut map = serializer.serialize_map(Some(entries.len()))?;
        for item in entries {
            if let Value::Tuple(pair) = item {
                map.serialize_entry(&pair[0], &pair[1])?;
            }
        }
        return map.end();
    }

    if con.path.is_empty()
        && con.name == "Set"
        && let [Value::List(items)] = con.args.as_slice()
    {
        let mut seq = serializer.serialize_seq(Some(items.len()))?;
        for item in items {
            seq.serialize_element(item)?;
        }
        return seq.end();
    }

    let full = con.full_name();
    match con.args.as_slice() {
        [] => serializer.serialize_str(&full),
        [only] => {
            let mut map = serializer.serialize_map(Some(1))?;
            map.serialize_entry(&full, only)?;
            map.end()
        }
        many => {
            let mut map = serializer.serialize_map(Some(1))?;
            map.serialize_entry(&full, &TupleSlice(many))?;
            map.end()
        }
    }
}

struct TupleSlice<'a>(&'a [Value]);

impl Serialize for TupleSlice<'_> {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        let mut tup = serializer.serialize_tuple(self.0.len())?;
        for item in self.0 {
            tup.serialize_element(item)?;
        }
        tup.end()
    }
}

impl<'de> Deserialize<'de> for Value {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        deserializer.deserialize_any(ValueVisitor)
    }
}

struct ValueVisitor;

impl<'de> Visitor<'de> for ValueVisitor {
    type Value = Value;

    fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("any FLN value")
    }

    fn visit_bool<E: DeError>(self, v: bool) -> Result<Self::Value, E> {
        Ok(Value::Bool(v))
    }

    fn visit_i64<E: DeError>(self, v: i64) -> Result<Self::Value, E> {
        Ok(Value::Int(i128::from(v)))
    }

    fn visit_i128<E: DeError>(self, v: i128) -> Result<Self::Value, E> {
        Ok(Value::Int(v))
    }

    fn visit_u64<E: DeError>(self, v: u64) -> Result<Self::Value, E> {
        Ok(Value::Int(i128::from(v)))
    }

    fn visit_u128<E: DeError>(self, v: u128) -> Result<Self::Value, E> {
        match i128::try_from(v) {
            Ok(n) => Ok(Value::Int(n)),
            Err(_) => Ok(Value::BigInt(BigInt::from(v))),
        }
    }

    fn visit_f64<E: DeError>(self, v: f64) -> Result<Self::Value, E> {
        Float::try_new(v).map(Value::Float).map_err(DeError::custom)
    }

    fn visit_char<E: DeError>(self, v: char) -> Result<Self::Value, E> {
        Ok(Value::Char(v))
    }

    fn visit_str<E: DeError>(self, v: &str) -> Result<Self::Value, E> {
        Ok(Value::String(v.to_owned()))
    }

    fn visit_string<E: DeError>(self, v: String) -> Result<Self::Value, E> {
        Ok(Value::String(v))
    }

    fn visit_bytes<E: DeError>(self, v: &[u8]) -> Result<Self::Value, E> {
        Ok(Value::List(
            v.iter().map(|&b| Value::Int(i128::from(b))).collect(),
        ))
    }

    fn visit_none<E: DeError>(self) -> Result<Self::Value, E> {
        Ok(Value::unit_constructor("None"))
    }

    fn visit_some<D: Deserializer<'de>>(self, deserializer: D) -> Result<Self::Value, D::Error> {
        let inner = Value::deserialize(deserializer)?;
        Ok(Value::constructor("Some", [inner]))
    }

    fn visit_newtype_struct<D: Deserializer<'de>>(
        self,
        deserializer: D,
    ) -> Result<Self::Value, D::Error> {
        BigInt::deserialize(deserializer).map(Value::BigInt)
    }

    fn visit_unit<E: DeError>(self) -> Result<Self::Value, E> {
        Ok(Value::Unit)
    }

    fn visit_seq<A: SeqAccess<'de>>(self, mut seq: A) -> Result<Self::Value, A::Error> {
        let mut items = Vec::with_capacity(seq.size_hint().unwrap_or(0).min(1024));
        while let Some(elem) = seq.next_element()? {
            items.push(elem);
        }
        Ok(Value::List(items))
    }

    fn visit_map<A: MapAccess<'de>>(self, mut map: A) -> Result<Self::Value, A::Error> {
        let mut entries: Vec<(Value, Value)> =
            Vec::with_capacity(map.size_hint().unwrap_or(0).min(1024));
        while let Some((k, v)) = map.next_entry()? {
            entries.push((k, v));
        }
        Ok(entries_to_record_or_map(entries))
    }
}

fn entries_to_record_or_map(entries: Vec<(Value, Value)>) -> Value {
    let mut all_valid_record_keys = true;
    {
        let mut seen = BTreeSet::new();
        for (k, _) in &entries {
            match k {
                Value::String(s) if is_valid_record_field(s) && seen.insert(s.as_str()) => {}
                _ => {
                    all_valid_record_keys = false;
                    break;
                }
            }
        }
    }
    if all_valid_record_keys {
        let mut record = BTreeMap::new();
        for (mut k, v) in entries {
            if let Value::String(ref mut s) = k {
                record.insert(mem::take(s), v);
            }
        }
        Value::Record(record)
    } else {
        let pairs = entries
            .into_iter()
            .map(|(k, v)| Value::Tuple(vec![k, v]))
            .collect();
        Value::constructor("Map", [Value::List(pairs)])
    }
}
