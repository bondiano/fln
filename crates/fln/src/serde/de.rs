//! `serde::Deserializer` implementation over unspanned FLN [`Value`]s.

use std::borrow::Cow;
use std::collections::BTreeMap;
use std::collections::btree_map::Iter as BTreeMapIter;
use std::slice::Iter as SliceIter;
use std::str::FromStr;

use fln_ast::{BIGINT_NEWTYPE, BigInt, Constructor, SPANNED_NAME, Value};
use fln_literals::{is_valid_con, is_valid_module_name, is_valid_record_field};
use serde::de::value::BorrowedStrDeserializer;
use serde::de::{
    self, DeserializeSeed, Deserializer, EnumAccess, IntoDeserializer, MapAccess, SeqAccess,
    VariantAccess, Visitor,
};
use serde::forward_to_deserialize_any;

use super::SerdeError;

/// Serde deserializer borrowing an FLN [`Value`].
#[derive(Debug, Clone, Copy)]
pub struct ValueDeserializer<'de> {
    value: &'de Value,
}

impl<'de> ValueDeserializer<'de> {
    /// Creates a new deserializer over `value`.
    pub const fn new(value: &'de Value) -> Self {
        Self { value }
    }

    fn unexpected(self, expected: &str) -> SerdeError {
        SerdeError::new(format!(
            "unexpected {}, expected {expected}",
            self.value.kind_name()
        ))
    }

    fn decode_int<T>(self, type_name: &str) -> Result<T, SerdeError>
    where
        T: TryFrom<i128> + FromStr,
    {
        match self.value {
            Value::Int(n) => T::try_from(*n).map_err(|_| {
                SerdeError::new(format!("integer {n} out of range for `{type_name}`"))
            }),
            Value::BigInt(big) => big.as_str().parse::<T>().map_err(|_| {
                SerdeError::new(format!("BigInt {big} out of range for `{type_name}`"))
            }),
            _ => Err(self.unexpected(type_name)),
        }
    }
}

impl<'de> de::Deserializer<'de> for ValueDeserializer<'de> {
    type Error = SerdeError;

    fn is_human_readable(&self) -> bool {
        true
    }

    fn deserialize_any<V: Visitor<'de>>(self, visitor: V) -> Result<V::Value, Self::Error> {
        match self.value {
            Value::Unit => visitor.visit_unit(),
            Value::Bool(b) => visitor.visit_bool(*b),
            Value::Int(n) => visit_i128(*n, visitor),
            Value::BigInt(big) => visit_bigint(big, visitor),
            Value::Float(f) => {
                let raw = f.into_inner();
                if !raw.is_finite() {
                    return Err(SerdeError::new(format!(
                        "non-finite float `{raw}` is not allowed in FLN"
                    )));
                }
                visitor.visit_f64(raw)
            }
            Value::Char(c) => visitor.visit_char(*c),
            Value::String(s) => visitor.visit_borrowed_str(s),
            Value::Tuple(items) | Value::List(items) => {
                visitor.visit_seq(ValueSeqAccess::new(items))
            }
            Value::Record(fields) => visitor.visit_map(RecordMapAccess::new(fields)),
            Value::Constructor(con) => deserialize_con_any(con, visitor),
        }
    }

    fn deserialize_bool<V: Visitor<'de>>(self, visitor: V) -> Result<V::Value, Self::Error> {
        match self.value {
            Value::Bool(b) => visitor.visit_bool(*b),
            _ => Err(self.unexpected("bool")),
        }
    }

    fn deserialize_i8<V: Visitor<'de>>(self, visitor: V) -> Result<V::Value, Self::Error> {
        visitor.visit_i8(self.decode_int("i8")?)
    }

    fn deserialize_i16<V: Visitor<'de>>(self, visitor: V) -> Result<V::Value, Self::Error> {
        visitor.visit_i16(self.decode_int("i16")?)
    }

    fn deserialize_i32<V: Visitor<'de>>(self, visitor: V) -> Result<V::Value, Self::Error> {
        visitor.visit_i32(self.decode_int("i32")?)
    }

    fn deserialize_i64<V: Visitor<'de>>(self, visitor: V) -> Result<V::Value, Self::Error> {
        visitor.visit_i64(self.decode_int("i64")?)
    }

    fn deserialize_i128<V: Visitor<'de>>(self, visitor: V) -> Result<V::Value, Self::Error> {
        visitor.visit_i128(self.decode_int("i128")?)
    }

    fn deserialize_u8<V: Visitor<'de>>(self, visitor: V) -> Result<V::Value, Self::Error> {
        visitor.visit_u8(self.decode_int("u8")?)
    }

    fn deserialize_u16<V: Visitor<'de>>(self, visitor: V) -> Result<V::Value, Self::Error> {
        visitor.visit_u16(self.decode_int("u16")?)
    }

    fn deserialize_u32<V: Visitor<'de>>(self, visitor: V) -> Result<V::Value, Self::Error> {
        visitor.visit_u32(self.decode_int("u32")?)
    }

    fn deserialize_u64<V: Visitor<'de>>(self, visitor: V) -> Result<V::Value, Self::Error> {
        visitor.visit_u64(self.decode_int("u64")?)
    }

    fn deserialize_u128<V: Visitor<'de>>(self, visitor: V) -> Result<V::Value, Self::Error> {
        visitor.visit_u128(self.decode_int("u128")?)
    }

    fn deserialize_f32<V: Visitor<'de>>(self, visitor: V) -> Result<V::Value, Self::Error> {
        match self.value {
            Value::Float(f) => {
                let raw = f.into_inner();
                #[expect(
                    clippy::cast_possible_truncation,
                    reason = "explicit overflow check guarantees finite f32"
                )]
                let narrow = raw as f32;
                if !narrow.is_finite() {
                    return Err(SerdeError::new(format!(
                        "float {raw} out of range for `f32`"
                    )));
                }
                visitor.visit_f32(narrow)
            }
            _ => Err(self.unexpected("f32")),
        }
    }

    fn deserialize_f64<V: Visitor<'de>>(self, visitor: V) -> Result<V::Value, Self::Error> {
        match self.value {
            Value::Float(f) => {
                let raw = f.into_inner();
                if !raw.is_finite() {
                    return Err(SerdeError::new(format!(
                        "non-finite float `{raw}` is not allowed in FLN"
                    )));
                }
                visitor.visit_f64(raw)
            }
            _ => Err(self.unexpected("f64")),
        }
    }

    fn deserialize_char<V: Visitor<'de>>(self, visitor: V) -> Result<V::Value, Self::Error> {
        match self.value {
            Value::Char(ch) => visitor.visit_char(*ch),
            Value::String(s) => {
                let mut chars = s.chars();
                match (chars.next(), chars.next()) {
                    (Some(ch), None) => visitor.visit_char(ch),
                    _ => Err(SerdeError::new(format!(
                        "expected single character, got {s:?}"
                    ))),
                }
            }
            _ => Err(self.unexpected("char")),
        }
    }

    fn deserialize_str<V: Visitor<'de>>(self, visitor: V) -> Result<V::Value, Self::Error> {
        match self.value {
            Value::String(s) => visitor.visit_borrowed_str(s),
            _ => Err(self.unexpected("string")),
        }
    }

    fn deserialize_string<V: Visitor<'de>>(self, visitor: V) -> Result<V::Value, Self::Error> {
        self.deserialize_str(visitor)
    }

    fn deserialize_bytes<V: Visitor<'de>>(self, visitor: V) -> Result<V::Value, Self::Error> {
        self.deserialize_byte_buf(visitor)
    }

    fn deserialize_byte_buf<V: Visitor<'de>>(self, visitor: V) -> Result<V::Value, Self::Error> {
        match self.value {
            Value::List(items) => {
                let mut bytes = Vec::with_capacity(items.len());
                for (idx, item) in items.iter().enumerate() {
                    let b: u8 = Self::new(item)
                        .decode_int("u8")
                        .map_err(|e| e.in_index(idx))?;
                    bytes.push(b);
                }
                visitor.visit_byte_buf(bytes)
            }
            _ => Err(self.unexpected("byte list")),
        }
    }

    fn deserialize_option<V: Visitor<'de>>(self, visitor: V) -> Result<V::Value, Self::Error> {
        if let Value::Constructor(con) = self.value
            && con.path.is_empty()
        {
            if con.name == "None" && con.args.is_empty() {
                return visitor.visit_none();
            }
            if con.name == "Some"
                && let [inner] = con.args.as_slice()
            {
                return visitor.visit_some(Self::new(inner));
            }
        }
        visitor.visit_some(self)
    }

    fn deserialize_unit<V: Visitor<'de>>(self, visitor: V) -> Result<V::Value, Self::Error> {
        match self.value {
            Value::Unit => visitor.visit_unit(),
            _ => Err(self.unexpected("unit `()`")),
        }
    }

    fn deserialize_unit_struct<V: Visitor<'de>>(
        self,
        name: &'static str,
        visitor: V,
    ) -> Result<V::Value, Self::Error> {
        match self.value {
            Value::Unit => visitor.visit_unit(),
            Value::Constructor(con) if con.args.is_empty() && con.full_name() == name => {
                visitor.visit_unit()
            }
            _ => Err(self.unexpected(&format!("unit struct `{name}`"))),
        }
    }

    fn deserialize_newtype_struct<V: Visitor<'de>>(
        self,
        name: &'static str,
        visitor: V,
    ) -> Result<V::Value, Self::Error> {
        if name == BIGINT_NEWTYPE
            && let Value::BigInt(big) = self.value
        {
            return visitor.visit_newtype_struct(BigIntPayloadDeserializer(big.as_str()));
        }
        visitor.visit_newtype_struct(self)
    }

    fn deserialize_seq<V: Visitor<'de>>(self, visitor: V) -> Result<V::Value, Self::Error> {
        match self.value {
            Value::List(items) => visitor.visit_seq(ValueSeqAccess::new(items)),
            Value::Constructor(con)
                if con.path.is_empty()
                    && con.name == "Set"
                    && let [Value::List(items)] = con.args.as_slice() =>
            {
                visitor.visit_seq(ValueSeqAccess::new(items))
            }
            _ => Err(self.unexpected("list")),
        }
    }

    fn deserialize_tuple<V: Visitor<'de>>(
        self,
        len: usize,
        visitor: V,
    ) -> Result<V::Value, Self::Error> {
        match self.value {
            Value::Unit if len == 0 => visitor.visit_seq(ValueSeqAccess::new(&[])),
            Value::Tuple(items) | Value::List(items) => {
                if items.len() != len {
                    return Err(de::Error::invalid_length(items.len(), &visitor));
                }
                visitor.visit_seq(ValueSeqAccess::new(items))
            }
            _ => Err(self.unexpected("tuple")),
        }
    }

    fn deserialize_tuple_struct<V: Visitor<'de>>(
        self,
        _name: &'static str,
        len: usize,
        visitor: V,
    ) -> Result<V::Value, Self::Error> {
        self.deserialize_tuple(len, visitor)
    }

    fn deserialize_map<V: Visitor<'de>>(self, visitor: V) -> Result<V::Value, Self::Error> {
        match self.value {
            Value::Record(fields) => visitor.visit_map(RecordMapAccess::new(fields)),
            Value::Constructor(con) => {
                if let Some(pairs) = extract_map_pairs(con) {
                    visitor.visit_map(PairListMapAccess::new(pairs))
                } else {
                    Err(self.unexpected("record or `Map [...]`"))
                }
            }
            Value::List(pairs) if is_pair_list(pairs) => {
                visitor.visit_map(PairListMapAccess::new(pairs))
            }
            _ => Err(self.unexpected("record or map")),
        }
    }

    fn deserialize_struct<V: Visitor<'de>>(
        self,
        name: &'static str,
        fields: &'static [&'static str],
        visitor: V,
    ) -> Result<V::Value, Self::Error> {
        if name == SPANNED_NAME {
            return Err(SerdeError::new(
                "`Spanned<T>` requires a spanned FLN deserializer (`fln::serde::from_spanned_str` or `from_spanned_value`)",
            ));
        }
        match self.value {
            Value::Record(fields) => visitor.visit_map(RecordMapAccess::new(fields)),
            Value::Tuple(items) if name == "Span" && fields == ["start", "end"] => {
                visitor.visit_seq(ValueSeqAccess::new(items))
            }
            Value::Constructor(con) => {
                if let Some(pairs) = extract_map_pairs(con) {
                    visitor.visit_map(PairListMapAccess::new(pairs))
                } else {
                    Err(self.unexpected("record"))
                }
            }
            _ => Err(self.unexpected("record")),
        }
    }

    fn deserialize_enum<V: Visitor<'de>>(
        self,
        _name: &'static str,
        variants: &'static [&'static str],
        visitor: V,
    ) -> Result<V::Value, Self::Error> {
        match self.value {
            Value::Constructor(con) => {
                if let Some(pairs) = extract_map_pairs(con)
                    && let [Value::Tuple(pair)] = pairs
                    && let [Value::String(key), val] = pair.as_slice()
                    && should_unwrap_map_enum(key, variants)
                {
                    return visitor.visit_enum(RecordEnumAccess { key, value: val });
                }
                visitor.visit_enum(ConEnumAccess { con })
            }
            Value::String(s) => visitor.visit_enum(BorrowedStrDeserializer::new(s.as_str())),
            Value::Record(fields) if fields.len() == 1 => {
                let (key, val) = fields.iter().next().expect("single field");
                visitor.visit_enum(RecordEnumAccess { key, value: val })
            }
            _ => Err(self.unexpected("constructor, string, or single-field record")),
        }
    }

    fn deserialize_identifier<V: Visitor<'de>>(self, visitor: V) -> Result<V::Value, Self::Error> {
        match self.value {
            Value::String(s) => visitor.visit_borrowed_str(s),
            Value::Constructor(con) if con.args.is_empty() => {
                if con.path.is_empty() {
                    visitor.visit_borrowed_str(&con.name)
                } else {
                    visitor.visit_str(&con.full_name())
                }
            }
            _ => Err(self.unexpected("identifier")),
        }
    }

    fn deserialize_ignored_any<V: Visitor<'de>>(self, visitor: V) -> Result<V::Value, Self::Error> {
        visitor.visit_unit()
    }
}

fn visit_i128<'de, V: Visitor<'de>>(n: i128, visitor: V) -> Result<V::Value, SerdeError> {
    if let Ok(v) = i64::try_from(n) {
        visitor.visit_i64(v)
    } else if let Ok(v) = u64::try_from(n) {
        visitor.visit_u64(v)
    } else {
        visitor.visit_i128(n)
    }
}

fn should_unwrap_map_enum(key: &str, variants: &'static [&'static str]) -> bool {
    if variants.contains(&key) {
        return true;
    }
    if variants.contains(&"Map") {
        return false;
    }
    let is_qualified_con = key.contains('.') && is_valid_module_name(key);
    !is_valid_con(key) && !is_qualified_con && !is_valid_record_field(key)
}

fn visit_bigint<'de, V: Visitor<'de>>(
    big: &'de BigInt,
    visitor: V,
) -> Result<V::Value, SerdeError> {
    if let Some(v) = big.to_i64() {
        visitor.visit_i64(v)
    } else if let Some(v) = big.to_u64() {
        visitor.visit_u64(v)
    } else if let Some(v) = big.to_i128() {
        visitor.visit_i128(v)
    } else if let Ok(v) = big.as_str().parse::<u128>() {
        visitor.visit_u128(v)
    } else {
        visitor.visit_newtype_struct(BigIntPayloadDeserializer(big.as_str()))
    }
}

struct BigIntPayloadDeserializer<'de>(&'de str);

impl<'de> de::Deserializer<'de> for BigIntPayloadDeserializer<'de> {
    type Error = SerdeError;

    fn deserialize_any<V: Visitor<'de>>(self, visitor: V) -> Result<V::Value, Self::Error> {
        visitor.visit_borrowed_str(self.0)
    }

    fn deserialize_newtype_struct<V: Visitor<'de>>(
        self,
        name: &'static str,
        visitor: V,
    ) -> Result<V::Value, Self::Error> {
        if name == BIGINT_NEWTYPE {
            visitor.visit_newtype_struct(BorrowedStrDeserializer::new(self.0))
        } else {
            visitor.visit_borrowed_str(self.0)
        }
    }

    forward_to_deserialize_any! {
        bool i8 i16 i32 i64 i128 u8 u16 u32 u64 u128 f32 f64 char str string
        bytes byte_buf option unit unit_struct seq tuple tuple_struct map
        struct enum identifier ignored_any
    }
}

fn is_pair_list(items: &[Value]) -> bool {
    items
        .iter()
        .all(|item| matches!(item, Value::Tuple(pair) if pair.len() == 2))
}

fn extract_map_pairs(con: &Constructor) -> Option<&[Value]> {
    if con.path.is_empty()
        && con.name == "Map"
        && let [Value::List(items)] = con.args.as_slice()
        && is_pair_list(items)
    {
        return Some(items);
    }
    None
}

fn deserialize_con_any<'de, V: Visitor<'de>>(
    con: &'de Constructor,
    visitor: V,
) -> Result<V::Value, SerdeError> {
    if con.path.is_empty() && con.name == "None" && con.args.is_empty() {
        return visitor.visit_none();
    }
    if con.path.is_empty()
        && con.name == "Some"
        && let [inner] = con.args.as_slice()
    {
        return visitor.visit_some(ValueDeserializer::new(inner));
    }
    if let Some(pairs) = extract_map_pairs(con) {
        return visitor.visit_map(PairListMapAccess::new(pairs));
    }
    if con.path.is_empty()
        && con.name == "Set"
        && let [Value::List(items)] = con.args.as_slice()
    {
        return visitor.visit_seq(ValueSeqAccess::new(items));
    }
    let key: Cow<'de, str> = if con.path.is_empty() {
        Cow::Borrowed(con.name.as_str())
    } else {
        Cow::Owned(con.full_name())
    };
    match con.args.as_slice() {
        [] => match key {
            Cow::Borrowed(s) => visitor.visit_borrowed_str(s),
            Cow::Owned(s) => visitor.visit_str(&s),
        },
        [only] => visitor.visit_map(SingleEntryMapAccess {
            key: Some(key),
            value: SingleEntryValue::One(only),
        }),
        many => visitor.visit_map(SingleEntryMapAccess {
            key: Some(key),
            value: SingleEntryValue::Tuple(many),
        }),
    }
}

struct ValueSeqAccess<'de> {
    iter: SliceIter<'de, Value>,
    index: usize,
}

impl<'de> ValueSeqAccess<'de> {
    fn new(items: &'de [Value]) -> Self {
        Self {
            iter: items.iter(),
            index: 0,
        }
    }
}

impl<'de> SeqAccess<'de> for ValueSeqAccess<'de> {
    type Error = SerdeError;

    fn next_element_seed<T: DeserializeSeed<'de>>(
        &mut self,
        seed: T,
    ) -> Result<Option<T::Value>, Self::Error> {
        let Some(item) = self.iter.next() else {
            return Ok(None);
        };
        let idx = self.index;
        self.index += 1;
        seed.deserialize(ValueDeserializer::new(item))
            .map(Some)
            .map_err(|e| e.in_index(idx))
    }

    fn size_hint(&self) -> Option<usize> {
        Some(self.iter.len())
    }
}

struct RecordMapAccess<'de> {
    iter: BTreeMapIter<'de, String, Value>,
    current: Option<(&'de str, &'de Value)>,
}

impl<'de> RecordMapAccess<'de> {
    fn new(fields: &'de BTreeMap<String, Value>) -> Self {
        Self {
            iter: fields.iter(),
            current: None,
        }
    }
}

impl<'de> MapAccess<'de> for RecordMapAccess<'de> {
    type Error = SerdeError;

    fn next_key_seed<K: DeserializeSeed<'de>>(
        &mut self,
        seed: K,
    ) -> Result<Option<K::Value>, Self::Error> {
        let Some((key, value)) = self.iter.next() else {
            return Ok(None);
        };
        self.current = Some((key.as_str(), value));
        seed.deserialize(RecordKeyDeserializer(key.as_str()))
            .map(Some)
            .map_err(|e| e.in_field(key.as_str()))
    }

    fn next_value_seed<V: DeserializeSeed<'de>>(
        &mut self,
        seed: V,
    ) -> Result<V::Value, Self::Error> {
        let (key, value) = self
            .current
            .take()
            .ok_or_else(|| SerdeError::new("next_value_seed called before next_key_seed"))?;
        seed.deserialize(ValueDeserializer::new(value))
            .map_err(|e| e.in_field(key))
    }

    fn size_hint(&self) -> Option<usize> {
        Some(self.iter.len())
    }
}

struct RecordKeyDeserializer<'de>(&'de str);

impl<'de> de::Deserializer<'de> for RecordKeyDeserializer<'de> {
    type Error = SerdeError;

    fn deserialize_any<V: Visitor<'de>>(self, visitor: V) -> Result<V::Value, Self::Error> {
        visitor.visit_borrowed_str(self.0)
    }

    fn deserialize_newtype_struct<V: Visitor<'de>>(
        self,
        _name: &'static str,
        visitor: V,
    ) -> Result<V::Value, Self::Error> {
        visitor.visit_newtype_struct(self)
    }

    fn deserialize_struct<V: Visitor<'de>>(
        self,
        name: &'static str,
        _fields: &'static [&'static str],
        visitor: V,
    ) -> Result<V::Value, Self::Error> {
        if name == SPANNED_NAME {
            return Err(SerdeError::new(
                "`Spanned<T>` requires a spanned FLN deserializer (`fln::serde::from_spanned_str` or `from_spanned_value`)",
            ));
        }
        self.deserialize_any(visitor)
    }

    fn deserialize_enum<V: Visitor<'de>>(
        self,
        _name: &'static str,
        _variants: &'static [&'static str],
        visitor: V,
    ) -> Result<V::Value, Self::Error> {
        visitor.visit_enum(BorrowedStrDeserializer::new(self.0))
    }

    forward_to_deserialize_any! {
        bool i8 i16 i32 i64 i128 u8 u16 u32 u64 u128 f32 f64 char str string
        bytes byte_buf option unit unit_struct seq tuple tuple_struct map
        identifier ignored_any
    }
}

struct PairListMapAccess<'de> {
    iter: SliceIter<'de, Value>,
    current_value: Option<&'de Value>,
    index: usize,
}

impl<'de> PairListMapAccess<'de> {
    fn new(pairs: &'de [Value]) -> Self {
        Self {
            iter: pairs.iter(),
            current_value: None,
            index: 0,
        }
    }
}

impl<'de> MapAccess<'de> for PairListMapAccess<'de> {
    type Error = SerdeError;

    fn next_key_seed<K: DeserializeSeed<'de>>(
        &mut self,
        seed: K,
    ) -> Result<Option<K::Value>, Self::Error> {
        let Some(Value::Tuple(pair)) = self.iter.next() else {
            return Ok(None);
        };
        let idx = self.index;
        self.index += 1;
        self.current_value = Some(&pair[1]);
        seed.deserialize(ValueDeserializer::new(&pair[0]))
            .map(Some)
            .map_err(|e| e.in_index(idx))
    }

    fn next_value_seed<V: DeserializeSeed<'de>>(
        &mut self,
        seed: V,
    ) -> Result<V::Value, Self::Error> {
        let value = self
            .current_value
            .take()
            .ok_or_else(|| SerdeError::new("next_value_seed called before next_key_seed"))?;
        let idx = self.index.saturating_sub(1);
        seed.deserialize(ValueDeserializer::new(value))
            .map_err(|e| e.in_index(idx))
    }

    fn size_hint(&self) -> Option<usize> {
        Some(self.iter.len())
    }
}

enum SingleEntryValue<'de> {
    One(&'de Value),
    Tuple(&'de [Value]),
}

struct SingleEntryMapAccess<'de> {
    key: Option<Cow<'de, str>>,
    value: SingleEntryValue<'de>,
}

impl<'de> MapAccess<'de> for SingleEntryMapAccess<'de> {
    type Error = SerdeError;

    fn next_key_seed<K: DeserializeSeed<'de>>(
        &mut self,
        seed: K,
    ) -> Result<Option<K::Value>, Self::Error> {
        let Some(key) = self.key.take() else {
            return Ok(None);
        };
        match key {
            Cow::Borrowed(s) => seed.deserialize(BorrowedStrDeserializer::new(s)).map(Some),
            Cow::Owned(s) => seed.deserialize(s.into_deserializer()).map(Some),
        }
    }

    fn next_value_seed<V: DeserializeSeed<'de>>(
        &mut self,
        seed: V,
    ) -> Result<V::Value, Self::Error> {
        match self.value {
            SingleEntryValue::One(v) => seed.deserialize(ValueDeserializer::new(v)),
            SingleEntryValue::Tuple(items) => seed.deserialize(SliceSeqDeserializer(items)),
        }
    }
}

struct SliceSeqDeserializer<'de>(&'de [Value]);

impl<'de> de::Deserializer<'de> for SliceSeqDeserializer<'de> {
    type Error = SerdeError;

    fn deserialize_any<V: Visitor<'de>>(self, visitor: V) -> Result<V::Value, Self::Error> {
        visitor.visit_seq(ValueSeqAccess::new(self.0))
    }

    forward_to_deserialize_any! {
        bool i8 i16 i32 i64 i128 u8 u16 u32 u64 u128 f32 f64 char str string
        bytes byte_buf option unit unit_struct newtype_struct seq tuple
        tuple_struct map struct enum identifier ignored_any
    }
}

struct ConEnumAccess<'de> {
    con: &'de Constructor,
}

impl<'de> EnumAccess<'de> for ConEnumAccess<'de> {
    type Error = SerdeError;
    type Variant = ConVariantAccess<'de>;

    fn variant_seed<V: DeserializeSeed<'de>>(
        self,
        seed: V,
    ) -> Result<(V::Value, Self::Variant), Self::Error> {
        let full = self.con.full_name();
        let val = if self.con.path.is_empty() {
            seed.deserialize(BorrowedStrDeserializer::new(self.con.name.as_str()))?
        } else {
            seed.deserialize(full.clone().into_deserializer())?
        };
        Ok((
            val,
            ConVariantAccess {
                con: self.con,
                full,
            },
        ))
    }
}

struct ConVariantAccess<'de> {
    con: &'de Constructor,
    full: String,
}

impl<'de> VariantAccess<'de> for ConVariantAccess<'de> {
    type Error = SerdeError;

    fn unit_variant(self) -> Result<(), Self::Error> {
        if self.con.args.is_empty() {
            Ok(())
        } else {
            Err(SerdeError::new(format!(
                "unit variant `{}` does not accept arguments",
                self.full
            )))
        }
    }

    fn newtype_variant_seed<T: DeserializeSeed<'de>>(
        self,
        seed: T,
    ) -> Result<T::Value, Self::Error> {
        match self.con.args.as_slice() {
            [arg] => seed
                .deserialize(ValueDeserializer::new(arg))
                .map_err(|e| e.in_constructor(self.full)),
            _ => Err(SerdeError::new(format!(
                "newtype variant `{}` expects 1 argument, got {}",
                self.full,
                self.con.args.len()
            ))),
        }
    }

    fn tuple_variant<V: Visitor<'de>>(
        self,
        len: usize,
        visitor: V,
    ) -> Result<V::Value, Self::Error> {
        if self.con.args.len() == len {
            return visitor
                .visit_seq(ValueSeqAccess::new(&self.con.args))
                .map_err(|e| e.in_constructor(self.full));
        }
        if let [Value::Tuple(items) | Value::List(items)] = self.con.args.as_slice()
            && items.len() == len
        {
            return visitor
                .visit_seq(ValueSeqAccess::new(items))
                .map_err(|e| e.in_constructor(self.full));
        }
        Err(SerdeError::new(format!(
            "tuple variant `{}` expects {len} arguments, got {}",
            self.full,
            self.con.args.len()
        )))
    }

    fn struct_variant<V: Visitor<'de>>(
        self,
        fields: &'static [&'static str],
        visitor: V,
    ) -> Result<V::Value, Self::Error> {
        match self.con.args.as_slice() {
            [arg] => ValueDeserializer::new(arg)
                .deserialize_struct("", fields, visitor)
                .map_err(|e| e.in_constructor(self.full)),
            _ => Err(SerdeError::new(format!(
                "struct variant `{}` expects 1 record argument, got {}",
                self.full,
                self.con.args.len()
            ))),
        }
    }
}

struct RecordEnumAccess<'de> {
    key: &'de str,
    value: &'de Value,
}

impl<'de> EnumAccess<'de> for RecordEnumAccess<'de> {
    type Error = SerdeError;
    type Variant = RecordVariantAccess<'de>;

    fn variant_seed<V: DeserializeSeed<'de>>(
        self,
        seed: V,
    ) -> Result<(V::Value, Self::Variant), Self::Error> {
        let val = seed.deserialize(BorrowedStrDeserializer::new(self.key))?;
        Ok((
            val,
            RecordVariantAccess {
                key: self.key,
                value: self.value,
            },
        ))
    }
}

struct RecordVariantAccess<'de> {
    key: &'de str,
    value: &'de Value,
}

impl<'de> VariantAccess<'de> for RecordVariantAccess<'de> {
    type Error = SerdeError;

    fn unit_variant(self) -> Result<(), Self::Error> {
        if matches!(self.value, Value::Unit) {
            Ok(())
        } else {
            Err(SerdeError::new(format!(
                "unit variant `{}` expects `()`, got {}",
                self.key,
                self.value.kind_name()
            ))
            .in_field(self.key))
        }
    }

    fn newtype_variant_seed<T: DeserializeSeed<'de>>(
        self,
        seed: T,
    ) -> Result<T::Value, Self::Error> {
        seed.deserialize(ValueDeserializer::new(self.value))
            .map_err(|e| e.in_field(self.key))
    }

    fn tuple_variant<V: Visitor<'de>>(
        self,
        len: usize,
        visitor: V,
    ) -> Result<V::Value, Self::Error> {
        ValueDeserializer::new(self.value)
            .deserialize_tuple(len, visitor)
            .map_err(|e| e.in_field(self.key))
    }

    fn struct_variant<V: Visitor<'de>>(
        self,
        fields: &'static [&'static str],
        visitor: V,
    ) -> Result<V::Value, Self::Error> {
        ValueDeserializer::new(self.value)
            .deserialize_struct("", fields, visitor)
            .map_err(|e| e.in_field(self.key))
    }
}
