//! `serde::Deserializer` implementation over [`SpannedValue`] with source byte spans.

use std::borrow::Cow;
use std::slice::Iter as SliceIter;
use std::str::FromStr;

use fln_ast::{
    BIGINT_NEWTYPE, BigInt, SPANNED_END, SPANNED_NAME, SPANNED_START, SPANNED_VALUE, Span, Spanned,
    SpannedConstructor, SpannedField, SpannedValue, SpannedValueKind,
};
use fln_literals::{is_valid_con, is_valid_module_name, is_valid_record_field};
use serde::de::value::BorrowedStrDeserializer;
use serde::de::{
    self, DeserializeSeed, Deserializer, EnumAccess, IntoDeserializer, MapAccess, SeqAccess,
    VariantAccess, Visitor,
};
use serde::forward_to_deserialize_any;

use super::SerdeError;

fn with_span<T>(res: Result<T, SerdeError>, span: Span) -> Result<T, SerdeError> {
    res.map_err(|e| e.with_span_if_missing(span))
}

/// Serde deserializer borrowing an FLN [`SpannedValue`].
///
/// Attaches exact source [`Span`]s to errors and populates [`Spanned<T>`]
/// struct fields and map keys.
#[derive(Debug, Clone, Copy)]
pub struct SpannedValueDeserializer<'de> {
    value: &'de SpannedValue,
}

impl<'de> SpannedValueDeserializer<'de> {
    /// Creates a new spanned deserializer over `value`.
    pub const fn new(value: &'de SpannedValue) -> Self {
        Self { value }
    }

    fn unexpected(self, expected: &str) -> SerdeError {
        SerdeError::new(format!(
            "unexpected {}, expected {expected}",
            self.value.kind_name()
        ))
        .with_span(self.value.span)
    }

    fn decode_int<T>(self, type_name: &str) -> Result<T, SerdeError>
    where
        T: TryFrom<i128> + FromStr,
    {
        match &self.value.kind {
            SpannedValueKind::Int { value, .. } => T::try_from(*value).map_err(|_| {
                SerdeError::new(format!("integer {value} out of range for `{type_name}`"))
                    .with_span(self.value.span)
            }),
            SpannedValueKind::BigInt { value: big, .. } => {
                big.as_str().parse::<T>().map_err(|_| {
                    SerdeError::new(format!("BigInt {big} out of range for `{type_name}`"))
                        .with_span(self.value.span)
                })
            }
            _ => Err(self.unexpected(type_name)),
        }
    }
}

impl<'de> de::Deserializer<'de> for SpannedValueDeserializer<'de> {
    type Error = SerdeError;

    fn is_human_readable(&self) -> bool {
        true
    }

    fn deserialize_any<V: Visitor<'de>>(self, visitor: V) -> Result<V::Value, Self::Error> {
        let span = self.value.span;
        let res = match &self.value.kind {
            SpannedValueKind::Unit => visitor.visit_unit(),
            SpannedValueKind::Bool(b) => visitor.visit_bool(*b),
            SpannedValueKind::Int { value, .. } => visit_i128(*value, visitor),
            SpannedValueKind::BigInt { value: big, .. } => visit_bigint(big, visitor),
            SpannedValueKind::Float { value, .. } => {
                let raw = value.into_inner();
                if !raw.is_finite() {
                    return Err(SerdeError::new(format!(
                        "non-finite float `{raw}` is not allowed in FLN"
                    ))
                    .with_span(span));
                }
                visitor.visit_f64(raw)
            }
            SpannedValueKind::Char { value, .. } => visitor.visit_char(*value),
            SpannedValueKind::String { value: s, .. } => visitor.visit_borrowed_str(s),
            SpannedValueKind::Tuple(items) | SpannedValueKind::List(items) => {
                visitor.visit_seq(SpannedSeqAccess::new(items))
            }
            SpannedValueKind::Record(fields) => {
                visitor.visit_map(SpannedRecordMapAccess::new(fields))
            }
            SpannedValueKind::Constructor(con) => deserialize_con_any(con, span, visitor),
        };
        res.map_err(|e| e.with_span_if_missing(span))
    }

    fn deserialize_bool<V: Visitor<'de>>(self, visitor: V) -> Result<V::Value, Self::Error> {
        match &self.value.kind {
            SpannedValueKind::Bool(b) => with_span(visitor.visit_bool(*b), self.value.span),
            _ => Err(self.unexpected("bool")),
        }
    }

    fn deserialize_i8<V: Visitor<'de>>(self, visitor: V) -> Result<V::Value, Self::Error> {
        with_span(visitor.visit_i8(self.decode_int("i8")?), self.value.span)
    }

    fn deserialize_i16<V: Visitor<'de>>(self, visitor: V) -> Result<V::Value, Self::Error> {
        with_span(visitor.visit_i16(self.decode_int("i16")?), self.value.span)
    }

    fn deserialize_i32<V: Visitor<'de>>(self, visitor: V) -> Result<V::Value, Self::Error> {
        with_span(visitor.visit_i32(self.decode_int("i32")?), self.value.span)
    }

    fn deserialize_i64<V: Visitor<'de>>(self, visitor: V) -> Result<V::Value, Self::Error> {
        with_span(visitor.visit_i64(self.decode_int("i64")?), self.value.span)
    }

    fn deserialize_i128<V: Visitor<'de>>(self, visitor: V) -> Result<V::Value, Self::Error> {
        with_span(
            visitor.visit_i128(self.decode_int("i128")?),
            self.value.span,
        )
    }

    fn deserialize_u8<V: Visitor<'de>>(self, visitor: V) -> Result<V::Value, Self::Error> {
        with_span(visitor.visit_u8(self.decode_int("u8")?), self.value.span)
    }

    fn deserialize_u16<V: Visitor<'de>>(self, visitor: V) -> Result<V::Value, Self::Error> {
        with_span(visitor.visit_u16(self.decode_int("u16")?), self.value.span)
    }

    fn deserialize_u32<V: Visitor<'de>>(self, visitor: V) -> Result<V::Value, Self::Error> {
        with_span(visitor.visit_u32(self.decode_int("u32")?), self.value.span)
    }

    fn deserialize_u64<V: Visitor<'de>>(self, visitor: V) -> Result<V::Value, Self::Error> {
        with_span(visitor.visit_u64(self.decode_int("u64")?), self.value.span)
    }

    fn deserialize_u128<V: Visitor<'de>>(self, visitor: V) -> Result<V::Value, Self::Error> {
        with_span(
            visitor.visit_u128(self.decode_int("u128")?),
            self.value.span,
        )
    }

    fn deserialize_f32<V: Visitor<'de>>(self, visitor: V) -> Result<V::Value, Self::Error> {
        match &self.value.kind {
            SpannedValueKind::Float { value, .. } => {
                let raw = value.into_inner();
                #[expect(
                    clippy::cast_possible_truncation,
                    reason = "explicit overflow check guarantees finite f32"
                )]
                let narrow = raw as f32;
                if !narrow.is_finite() {
                    return Err(
                        SerdeError::new(format!("float {raw} out of range for `f32`"))
                            .with_span(self.value.span),
                    );
                }
                with_span(visitor.visit_f32(narrow), self.value.span)
            }
            _ => Err(self.unexpected("f32")),
        }
    }

    fn deserialize_f64<V: Visitor<'de>>(self, visitor: V) -> Result<V::Value, Self::Error> {
        match &self.value.kind {
            SpannedValueKind::Float { value, .. } => {
                let raw = value.into_inner();
                if !raw.is_finite() {
                    return Err(SerdeError::new(format!(
                        "non-finite float `{raw}` is not allowed in FLN"
                    ))
                    .with_span(self.value.span));
                }
                with_span(visitor.visit_f64(raw), self.value.span)
            }
            _ => Err(self.unexpected("f64")),
        }
    }

    fn deserialize_char<V: Visitor<'de>>(self, visitor: V) -> Result<V::Value, Self::Error> {
        match &self.value.kind {
            SpannedValueKind::Char { value: ch, .. } => {
                with_span(visitor.visit_char(*ch), self.value.span)
            }
            SpannedValueKind::String { value: s, .. } => {
                let mut chars = s.chars();
                match (chars.next(), chars.next()) {
                    (Some(ch), None) => with_span(visitor.visit_char(ch), self.value.span),
                    _ => Err(
                        SerdeError::new(format!("expected single character, got {s:?}"))
                            .with_span(self.value.span),
                    ),
                }
            }
            _ => Err(self.unexpected("char")),
        }
    }

    fn deserialize_str<V: Visitor<'de>>(self, visitor: V) -> Result<V::Value, Self::Error> {
        match &self.value.kind {
            SpannedValueKind::String { value: s, .. } => {
                with_span(visitor.visit_borrowed_str(s), self.value.span)
            }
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
        match &self.value.kind {
            SpannedValueKind::List(items) => {
                let mut bytes = Vec::with_capacity(items.len());
                for (idx, item) in items.iter().enumerate() {
                    let b: u8 = Self::new(item)
                        .decode_int("u8")
                        .map_err(|e| e.in_index(idx))?;
                    bytes.push(b);
                }
                with_span(visitor.visit_byte_buf(bytes), self.value.span)
            }
            _ => Err(self.unexpected("byte list")),
        }
    }

    fn deserialize_option<V: Visitor<'de>>(self, visitor: V) -> Result<V::Value, Self::Error> {
        if let SpannedValueKind::Constructor(con) = &self.value.kind
            && con.path.is_empty()
        {
            if con.name.get_ref() == "None" && con.args.is_empty() {
                return with_span(visitor.visit_none(), self.value.span);
            }
            if con.name.get_ref() == "Some"
                && let [inner] = con.args.as_slice()
            {
                return with_span(visitor.visit_some(Self::new(inner)), inner.span);
            }
        }
        with_span(visitor.visit_some(self), self.value.span)
    }

    fn deserialize_unit<V: Visitor<'de>>(self, visitor: V) -> Result<V::Value, Self::Error> {
        match &self.value.kind {
            SpannedValueKind::Unit => with_span(visitor.visit_unit(), self.value.span),
            _ => Err(self.unexpected("unit `()`")),
        }
    }

    fn deserialize_unit_struct<V: Visitor<'de>>(
        self,
        name: &'static str,
        visitor: V,
    ) -> Result<V::Value, Self::Error> {
        match &self.value.kind {
            SpannedValueKind::Unit => with_span(visitor.visit_unit(), self.value.span),
            SpannedValueKind::Constructor(con)
                if con.args.is_empty() && con.full_name() == name =>
            {
                with_span(visitor.visit_unit(), self.value.span)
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
            && let SpannedValueKind::BigInt { value: big, .. } = &self.value.kind
        {
            return visitor
                .visit_newtype_struct(BigIntPayloadDeserializer(big.as_str()))
                .map_err(|e| e.with_span_if_missing(self.value.span));
        }
        visitor
            .visit_newtype_struct(self)
            .map_err(|e| e.with_span_if_missing(self.value.span))
    }

    fn deserialize_seq<V: Visitor<'de>>(self, visitor: V) -> Result<V::Value, Self::Error> {
        match &self.value.kind {
            SpannedValueKind::List(items) => visitor
                .visit_seq(SpannedSeqAccess::new(items))
                .map_err(|e| e.with_span_if_missing(self.value.span)),
            SpannedValueKind::Constructor(con)
                if con.path.is_empty()
                    && con.name.get_ref() == "Set"
                    && let [arg] = con.args.as_slice()
                    && let SpannedValueKind::List(items) = &arg.kind =>
            {
                visitor
                    .visit_seq(SpannedSeqAccess::new(items))
                    .map_err(|e| e.with_span_if_missing(self.value.span))
            }
            _ => Err(self.unexpected("list")),
        }
    }

    fn deserialize_tuple<V: Visitor<'de>>(
        self,
        len: usize,
        visitor: V,
    ) -> Result<V::Value, Self::Error> {
        match &self.value.kind {
            SpannedValueKind::Unit if len == 0 => visitor
                .visit_seq(SpannedSeqAccess::new(&[]))
                .map_err(|e| e.with_span_if_missing(self.value.span)),
            SpannedValueKind::Tuple(items) | SpannedValueKind::List(items) => {
                if items.len() != len {
                    return Err(
                        <SerdeError as de::Error>::invalid_length(items.len(), &visitor)
                            .with_span(self.value.span),
                    );
                }
                visitor
                    .visit_seq(SpannedSeqAccess::new(items))
                    .map_err(|e| e.with_span_if_missing(self.value.span))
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
        let span = self.value.span;
        match &self.value.kind {
            SpannedValueKind::Record(fields) => visitor
                .visit_map(SpannedRecordMapAccess::new(fields))
                .map_err(|e| e.with_span_if_missing(span)),
            SpannedValueKind::Constructor(con) => {
                if let Some(pairs) = extract_map_pairs(con) {
                    visitor
                        .visit_map(SpannedPairListMapAccess::new(pairs))
                        .map_err(|e| e.with_span_if_missing(span))
                } else {
                    Err(self.unexpected("record or `Map [...]`"))
                }
            }
            SpannedValueKind::List(pairs) if is_pair_list(pairs) => visitor
                .visit_map(SpannedPairListMapAccess::new(pairs))
                .map_err(|e| e.with_span_if_missing(span)),
            _ => Err(self.unexpected("record or map")),
        }
    }

    fn deserialize_struct<V: Visitor<'de>>(
        self,
        name: &'static str,
        fields: &'static [&'static str],
        visitor: V,
    ) -> Result<V::Value, Self::Error> {
        let span = self.value.span;
        if name == SPANNED_NAME {
            return visitor
                .visit_map(SpannedValueWrapper::new(self.value))
                .map_err(|e| e.with_span_if_missing(span));
        }
        match &self.value.kind {
            SpannedValueKind::Record(fields) => visitor
                .visit_map(SpannedRecordMapAccess::new(fields))
                .map_err(|e| e.with_span_if_missing(span)),
            SpannedValueKind::Tuple(items) if name == "Span" && fields == ["start", "end"] => {
                visitor
                    .visit_seq(SpannedSeqAccess::new(items))
                    .map_err(|e| e.with_span_if_missing(span))
            }
            SpannedValueKind::Constructor(con) => {
                if let Some(pairs) = extract_map_pairs(con) {
                    visitor
                        .visit_map(SpannedPairListMapAccess::new(pairs))
                        .map_err(|e| e.with_span_if_missing(span))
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
        let span = self.value.span;
        let res = match &self.value.kind {
            SpannedValueKind::Constructor(con) => {
                if let Some(pairs) = extract_map_pairs(con)
                    && let [pair_node] = pairs
                    && let SpannedValueKind::Tuple(pair) = &pair_node.kind
                    && let [key_node, val_node] = pair.as_slice()
                    && let SpannedValueKind::String { value: key, .. } = &key_node.kind
                    && should_unwrap_map_enum(key, variants)
                {
                    return visitor
                        .visit_enum(SpannedRecordEnumAccess {
                            key,
                            key_span: key_node.span,
                            value: val_node,
                        })
                        .map_err(|e| e.with_span_if_missing(span));
                }
                visitor.visit_enum(SpannedConEnumAccess { con, span })
            }
            SpannedValueKind::String { value: s, .. } => {
                visitor.visit_enum(BorrowedStrDeserializer::new(s.as_str()))
            }
            SpannedValueKind::Record(fields) if fields.len() == 1 => {
                let field = &fields[0];
                visitor.visit_enum(SpannedRecordEnumAccess {
                    key: field.name.get_ref().as_str(),
                    key_span: field.name.span(),
                    value: &field.value,
                })
            }
            _ => return Err(self.unexpected("constructor, string, or single-field record")),
        };
        res.map_err(|e| e.with_span_if_missing(span))
    }

    fn deserialize_identifier<V: Visitor<'de>>(self, visitor: V) -> Result<V::Value, Self::Error> {
        match &self.value.kind {
            SpannedValueKind::String { value: s, .. } => {
                with_span(visitor.visit_borrowed_str(s), self.value.span)
            }
            SpannedValueKind::Constructor(con) if con.args.is_empty() => {
                let res = if con.path.is_empty() {
                    visitor.visit_borrowed_str(con.name.get_ref())
                } else {
                    visitor.visit_str(&con.full_name())
                };
                with_span(res, self.value.span)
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

fn is_pair_list(items: &[SpannedValue]) -> bool {
    items
        .iter()
        .all(|item| matches!(&item.kind, SpannedValueKind::Tuple(pair) if pair.len() == 2))
}

fn extract_map_pairs(con: &SpannedConstructor) -> Option<&[SpannedValue]> {
    if con.path.is_empty()
        && con.name.get_ref() == "Map"
        && let [arg] = con.args.as_slice()
        && let SpannedValueKind::List(items) = &arg.kind
        && is_pair_list(items)
    {
        return Some(items);
    }
    None
}

fn deserialize_con_any<'de, V: Visitor<'de>>(
    con: &'de SpannedConstructor,
    span: Span,
    visitor: V,
) -> Result<V::Value, SerdeError> {
    if con.path.is_empty() && con.name.get_ref() == "None" && con.args.is_empty() {
        return visitor.visit_none();
    }
    if con.path.is_empty()
        && con.name.get_ref() == "Some"
        && let [inner] = con.args.as_slice()
    {
        return visitor.visit_some(SpannedValueDeserializer::new(inner));
    }
    if let Some(pairs) = extract_map_pairs(con) {
        return visitor.visit_map(SpannedPairListMapAccess::new(pairs));
    }
    if con.path.is_empty()
        && con.name.get_ref() == "Set"
        && let [arg] = con.args.as_slice()
        && let SpannedValueKind::List(items) = &arg.kind
    {
        return visitor
            .visit_seq(SpannedSeqAccess::new(items))
            .map_err(|e| e.with_span_if_missing(span));
    }
    let key: Cow<'de, str> = if con.path.is_empty() {
        Cow::Borrowed(con.name.get_ref().as_str())
    } else {
        Cow::Owned(con.full_name())
    };
    let res = match con.args.as_slice() {
        [] => match key {
            Cow::Borrowed(s) => visitor.visit_borrowed_str(s),
            Cow::Owned(s) => visitor.visit_str(&s),
        },
        [only] => visitor.visit_map(SpannedSingleEntryMapAccess {
            key: Some(key),
            value: SpannedSingleEntryValue::One(only),
        }),
        many => visitor.visit_map(SpannedSingleEntryMapAccess {
            key: Some(key),
            value: SpannedSingleEntryValue::Tuple(many),
        }),
    };
    res.map_err(|e| e.with_span_if_missing(span))
}

enum SpannedWrapperState {
    Start,
    End,
    Value,
    Done,
}

struct SpannedValueWrapper<'de> {
    value: &'de SpannedValue,
    state: SpannedWrapperState,
}

impl<'de> SpannedValueWrapper<'de> {
    const fn new(value: &'de SpannedValue) -> Self {
        Self {
            value,
            state: SpannedWrapperState::Start,
        }
    }
}

impl<'de> MapAccess<'de> for SpannedValueWrapper<'de> {
    type Error = SerdeError;

    fn next_key_seed<K: DeserializeSeed<'de>>(
        &mut self,
        seed: K,
    ) -> Result<Option<K::Value>, Self::Error> {
        let key = match self.state {
            SpannedWrapperState::Start => SPANNED_START,
            SpannedWrapperState::End => SPANNED_END,
            SpannedWrapperState::Value => SPANNED_VALUE,
            SpannedWrapperState::Done => return Ok(None),
        };
        seed.deserialize(BorrowedStrDeserializer::new(key))
            .map(Some)
    }

    fn next_value_seed<V: DeserializeSeed<'de>>(
        &mut self,
        seed: V,
    ) -> Result<V::Value, Self::Error> {
        match self.state {
            SpannedWrapperState::Start => {
                self.state = SpannedWrapperState::End;
                seed.deserialize(self.value.span.start.into_deserializer())
            }
            SpannedWrapperState::End => {
                self.state = SpannedWrapperState::Value;
                seed.deserialize(self.value.span.end.into_deserializer())
            }
            SpannedWrapperState::Value => {
                self.state = SpannedWrapperState::Done;
                seed.deserialize(SpannedValueDeserializer::new(self.value))
            }
            SpannedWrapperState::Done => {
                Err(SerdeError::new("spanned wrapper exhausted").with_span(self.value.span))
            }
        }
    }
}

struct SpannedKeyWrapper<'de> {
    key: &'de Spanned<String>,
    state: SpannedWrapperState,
}

impl<'de> SpannedKeyWrapper<'de> {
    const fn new(key: &'de Spanned<String>) -> Self {
        Self {
            key,
            state: SpannedWrapperState::Start,
        }
    }
}

impl<'de> MapAccess<'de> for SpannedKeyWrapper<'de> {
    type Error = SerdeError;

    fn next_key_seed<K: DeserializeSeed<'de>>(
        &mut self,
        seed: K,
    ) -> Result<Option<K::Value>, Self::Error> {
        let key = match self.state {
            SpannedWrapperState::Start => SPANNED_START,
            SpannedWrapperState::End => SPANNED_END,
            SpannedWrapperState::Value => SPANNED_VALUE,
            SpannedWrapperState::Done => return Ok(None),
        };
        seed.deserialize(BorrowedStrDeserializer::new(key))
            .map(Some)
    }

    fn next_value_seed<V: DeserializeSeed<'de>>(
        &mut self,
        seed: V,
    ) -> Result<V::Value, Self::Error> {
        match self.state {
            SpannedWrapperState::Start => {
                self.state = SpannedWrapperState::End;
                seed.deserialize(self.key.span().start.into_deserializer())
            }
            SpannedWrapperState::End => {
                self.state = SpannedWrapperState::Value;
                seed.deserialize(self.key.span().end.into_deserializer())
            }
            SpannedWrapperState::Value => {
                self.state = SpannedWrapperState::Done;
                seed.deserialize(SpannedKeyDeserializer(self.key))
            }
            SpannedWrapperState::Done => {
                Err(SerdeError::new("spanned key wrapper exhausted").with_span(self.key.span()))
            }
        }
    }
}

#[derive(Clone, Copy)]
struct SpannedKeyDeserializer<'de>(&'de Spanned<String>);

impl<'de> de::Deserializer<'de> for SpannedKeyDeserializer<'de> {
    type Error = SerdeError;

    fn deserialize_any<V: Visitor<'de>>(self, visitor: V) -> Result<V::Value, Self::Error> {
        with_span(visitor.visit_borrowed_str(self.0.get_ref()), self.0.span())
    }

    fn deserialize_struct<V: Visitor<'de>>(
        self,
        name: &'static str,
        _fields: &'static [&'static str],
        visitor: V,
    ) -> Result<V::Value, Self::Error> {
        if name == SPANNED_NAME {
            with_span(
                visitor.visit_map(SpannedKeyWrapper::new(self.0)),
                self.0.span(),
            )
        } else {
            self.deserialize_any(visitor)
        }
    }

    fn deserialize_newtype_struct<V: Visitor<'de>>(
        self,
        _name: &'static str,
        visitor: V,
    ) -> Result<V::Value, Self::Error> {
        let span = self.0.span();
        with_span(visitor.visit_newtype_struct(self), span)
    }

    fn deserialize_enum<V: Visitor<'de>>(
        self,
        _name: &'static str,
        _variants: &'static [&'static str],
        visitor: V,
    ) -> Result<V::Value, Self::Error> {
        with_span(
            visitor.visit_enum(BorrowedStrDeserializer::new(self.0.get_ref().as_str())),
            self.0.span(),
        )
    }

    forward_to_deserialize_any! {
        bool i8 i16 i32 i64 i128 u8 u16 u32 u64 u128 f32 f64 char str string
        bytes byte_buf option unit unit_struct seq tuple tuple_struct map
        identifier ignored_any
    }
}

struct SpannedSeqAccess<'de> {
    iter: SliceIter<'de, SpannedValue>,
    index: usize,
}

impl<'de> SpannedSeqAccess<'de> {
    fn new(items: &'de [SpannedValue]) -> Self {
        Self {
            iter: items.iter(),
            index: 0,
        }
    }
}

impl<'de> SeqAccess<'de> for SpannedSeqAccess<'de> {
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
        seed.deserialize(SpannedValueDeserializer::new(item))
            .map(Some)
            .map_err(|e| e.with_span_if_missing(item.span).in_index(idx))
    }

    fn size_hint(&self) -> Option<usize> {
        Some(self.iter.len())
    }
}

struct SpannedRecordMapAccess<'de> {
    iter: SliceIter<'de, SpannedField>,
    current: Option<&'de SpannedField>,
}

impl<'de> SpannedRecordMapAccess<'de> {
    fn new(fields: &'de [SpannedField]) -> Self {
        Self {
            iter: fields.iter(),
            current: None,
        }
    }
}

impl<'de> MapAccess<'de> for SpannedRecordMapAccess<'de> {
    type Error = SerdeError;

    fn next_key_seed<K: DeserializeSeed<'de>>(
        &mut self,
        seed: K,
    ) -> Result<Option<K::Value>, Self::Error> {
        let Some(field) = self.iter.next() else {
            return Ok(None);
        };
        self.current = Some(field);
        seed.deserialize(SpannedKeyDeserializer(&field.name))
            .map(Some)
            .map_err(|e| {
                e.with_span_if_missing(field.name.span())
                    .in_field(field.name.get_ref().as_str())
            })
    }

    fn next_value_seed<V: DeserializeSeed<'de>>(
        &mut self,
        seed: V,
    ) -> Result<V::Value, Self::Error> {
        let field = self
            .current
            .take()
            .ok_or_else(|| SerdeError::new("next_value_seed called before next_key_seed"))?;
        seed.deserialize(SpannedValueDeserializer::new(&field.value))
            .map_err(|e| {
                e.with_span_if_missing(field.value.span)
                    .in_field(field.name.get_ref().as_str())
            })
    }

    fn size_hint(&self) -> Option<usize> {
        Some(self.iter.len())
    }
}

struct SpannedPairListMapAccess<'de> {
    iter: SliceIter<'de, SpannedValue>,
    current_value: Option<&'de SpannedValue>,
    index: usize,
}

impl<'de> SpannedPairListMapAccess<'de> {
    fn new(pairs: &'de [SpannedValue]) -> Self {
        Self {
            iter: pairs.iter(),
            current_value: None,
            index: 0,
        }
    }
}

impl<'de> MapAccess<'de> for SpannedPairListMapAccess<'de> {
    type Error = SerdeError;

    fn next_key_seed<K: DeserializeSeed<'de>>(
        &mut self,
        seed: K,
    ) -> Result<Option<K::Value>, Self::Error> {
        let Some(entry) = self.iter.next() else {
            return Ok(None);
        };
        let SpannedValueKind::Tuple(pair) = &entry.kind else {
            return Ok(None);
        };
        let idx = self.index;
        self.index += 1;
        self.current_value = Some(&pair[1]);
        seed.deserialize(SpannedValueDeserializer::new(&pair[0]))
            .map(Some)
            .map_err(|e| e.with_span_if_missing(pair[0].span).in_index(idx))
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
        seed.deserialize(SpannedValueDeserializer::new(value))
            .map_err(|e| e.with_span_if_missing(value.span).in_index(idx))
    }

    fn size_hint(&self) -> Option<usize> {
        Some(self.iter.len())
    }
}

enum SpannedSingleEntryValue<'de> {
    One(&'de SpannedValue),
    Tuple(&'de [SpannedValue]),
}

struct SpannedSingleEntryMapAccess<'de> {
    key: Option<Cow<'de, str>>,
    value: SpannedSingleEntryValue<'de>,
}

impl<'de> MapAccess<'de> for SpannedSingleEntryMapAccess<'de> {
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
            SpannedSingleEntryValue::One(v) => seed.deserialize(SpannedValueDeserializer::new(v)),
            SpannedSingleEntryValue::Tuple(items) => {
                seed.deserialize(SpannedSliceSeqDeserializer(items))
            }
        }
    }
}

struct SpannedSliceSeqDeserializer<'de>(&'de [SpannedValue]);

impl<'de> de::Deserializer<'de> for SpannedSliceSeqDeserializer<'de> {
    type Error = SerdeError;

    fn deserialize_any<V: Visitor<'de>>(self, visitor: V) -> Result<V::Value, Self::Error> {
        visitor.visit_seq(SpannedSeqAccess::new(self.0))
    }

    forward_to_deserialize_any! {
        bool i8 i16 i32 i64 i128 u8 u16 u32 u64 u128 f32 f64 char str string
        bytes byte_buf option unit unit_struct newtype_struct seq tuple
        tuple_struct map struct enum identifier ignored_any
    }
}

struct SpannedConEnumAccess<'de> {
    con: &'de SpannedConstructor,
    span: Span,
}

impl<'de> EnumAccess<'de> for SpannedConEnumAccess<'de> {
    type Error = SerdeError;
    type Variant = SpannedConVariantAccess<'de>;

    fn variant_seed<V: DeserializeSeed<'de>>(
        self,
        seed: V,
    ) -> Result<(V::Value, Self::Variant), Self::Error> {
        let full = self.con.full_name();
        let head_span = self.con.path.first().map_or(self.con.name.span(), |first| {
            first.span().merge(self.con.name.span())
        });
        let val = if self.con.path.is_empty() {
            with_span(
                seed.deserialize(BorrowedStrDeserializer::new(
                    self.con.name.get_ref().as_str(),
                )),
                head_span,
            )?
        } else {
            with_span(
                seed.deserialize(full.clone().into_deserializer()),
                head_span,
            )?
        };
        Ok((
            val,
            SpannedConVariantAccess {
                con: self.con,
                full,
                span: self.span,
            },
        ))
    }
}

struct SpannedConVariantAccess<'de> {
    con: &'de SpannedConstructor,
    full: String,
    span: Span,
}

impl<'de> VariantAccess<'de> for SpannedConVariantAccess<'de> {
    type Error = SerdeError;

    fn unit_variant(self) -> Result<(), Self::Error> {
        if self.con.args.is_empty() {
            Ok(())
        } else {
            Err(SerdeError::new(format!(
                "unit variant `{}` does not accept arguments",
                self.full
            ))
            .with_span(self.span))
        }
    }

    fn newtype_variant_seed<T: DeserializeSeed<'de>>(
        self,
        seed: T,
    ) -> Result<T::Value, Self::Error> {
        match self.con.args.as_slice() {
            [arg] => seed
                .deserialize(SpannedValueDeserializer::new(arg))
                .map_err(|e| e.with_span_if_missing(arg.span).in_constructor(self.full)),
            _ => Err(SerdeError::new(format!(
                "newtype variant `{}` expects 1 argument, got {}",
                self.full,
                self.con.args.len()
            ))
            .with_span(self.span)),
        }
    }

    fn tuple_variant<V: Visitor<'de>>(
        self,
        len: usize,
        visitor: V,
    ) -> Result<V::Value, Self::Error> {
        if self.con.args.len() == len {
            return visitor
                .visit_seq(SpannedSeqAccess::new(&self.con.args))
                .map_err(|e| e.with_span_if_missing(self.span).in_constructor(self.full));
        }
        if let [only] = self.con.args.as_slice()
            && let SpannedValueKind::Tuple(items) | SpannedValueKind::List(items) = &only.kind
            && items.len() == len
        {
            return visitor
                .visit_seq(SpannedSeqAccess::new(items))
                .map_err(|e| e.with_span_if_missing(only.span).in_constructor(self.full));
        }
        Err(SerdeError::new(format!(
            "tuple variant `{}` expects {len} arguments, got {}",
            self.full,
            self.con.args.len()
        ))
        .with_span(self.span))
    }

    fn struct_variant<V: Visitor<'de>>(
        self,
        fields: &'static [&'static str],
        visitor: V,
    ) -> Result<V::Value, Self::Error> {
        match self.con.args.as_slice() {
            [arg] => SpannedValueDeserializer::new(arg)
                .deserialize_struct("", fields, visitor)
                .map_err(|e| e.with_span_if_missing(arg.span).in_constructor(self.full)),
            _ => Err(SerdeError::new(format!(
                "struct variant `{}` expects 1 record argument, got {}",
                self.full,
                self.con.args.len()
            ))
            .with_span(self.span)),
        }
    }
}

struct SpannedRecordEnumAccess<'de> {
    key: &'de str,
    key_span: Span,
    value: &'de SpannedValue,
}

impl<'de> EnumAccess<'de> for SpannedRecordEnumAccess<'de> {
    type Error = SerdeError;
    type Variant = SpannedRecordVariantAccess<'de>;

    fn variant_seed<V: DeserializeSeed<'de>>(
        self,
        seed: V,
    ) -> Result<(V::Value, Self::Variant), Self::Error> {
        let val = with_span(
            seed.deserialize(BorrowedStrDeserializer::new(self.key)),
            self.key_span,
        )?;
        Ok((
            val,
            SpannedRecordVariantAccess {
                key: self.key,
                value: self.value,
            },
        ))
    }
}

struct SpannedRecordVariantAccess<'de> {
    key: &'de str,
    value: &'de SpannedValue,
}

impl<'de> VariantAccess<'de> for SpannedRecordVariantAccess<'de> {
    type Error = SerdeError;

    fn unit_variant(self) -> Result<(), Self::Error> {
        if matches!(self.value.kind, SpannedValueKind::Unit) {
            Ok(())
        } else {
            Err(SerdeError::new(format!(
                "unit variant `{}` expects `()`, got {}",
                self.key,
                self.value.kind_name()
            ))
            .with_span(self.value.span)
            .in_field(self.key))
        }
    }

    fn newtype_variant_seed<T: DeserializeSeed<'de>>(
        self,
        seed: T,
    ) -> Result<T::Value, Self::Error> {
        seed.deserialize(SpannedValueDeserializer::new(self.value))
            .map_err(|e| e.with_span_if_missing(self.value.span).in_field(self.key))
    }

    fn tuple_variant<V: Visitor<'de>>(
        self,
        len: usize,
        visitor: V,
    ) -> Result<V::Value, Self::Error> {
        SpannedValueDeserializer::new(self.value)
            .deserialize_tuple(len, visitor)
            .map_err(|e| e.with_span_if_missing(self.value.span).in_field(self.key))
    }

    fn struct_variant<V: Visitor<'de>>(
        self,
        fields: &'static [&'static str],
        visitor: V,
    ) -> Result<V::Value, Self::Error> {
        SpannedValueDeserializer::new(self.value)
            .deserialize_struct("", fields, visitor)
            .map_err(|e| e.with_span_if_missing(self.value.span).in_field(self.key))
    }
}
