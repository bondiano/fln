//! `serde::Serializer` implementation producing FLN [`Value`]s.

use std::collections::{BTreeMap, BTreeSet};
use std::mem;

use fln_ast::{BIGINT_NEWTYPE, BigInt, Float, Value};
use fln_literals::{is_valid_con, is_valid_module_name, is_valid_record_field};
use serde::ser::{
    self, Serialize, SerializeMap, SerializeSeq, SerializeStruct, SerializeStructVariant,
    SerializeTuple, SerializeTupleStruct, SerializeTupleVariant,
};

use super::SerdeError;

/// Serde serializer converting Rust values into FLN [`Value`] AST nodes.
#[derive(Debug, Clone, Copy, Default)]
pub struct Serializer;

impl ser::Serializer for Serializer {
    type Ok = Value;
    type Error = SerdeError;

    type SerializeSeq = SeqSerializer;
    type SerializeTuple = TupleSerializer;
    type SerializeTupleStruct = TupleSerializer;
    type SerializeTupleVariant = TupleVariantSerializer;
    type SerializeMap = MapSerializer;
    type SerializeStruct = StructSerializer;
    type SerializeStructVariant = StructVariantSerializer;

    fn serialize_bool(self, v: bool) -> Result<Self::Ok, Self::Error> {
        Ok(Value::Bool(v))
    }

    fn serialize_i8(self, v: i8) -> Result<Self::Ok, Self::Error> {
        Ok(Value::Int(i128::from(v)))
    }

    fn serialize_i16(self, v: i16) -> Result<Self::Ok, Self::Error> {
        Ok(Value::Int(i128::from(v)))
    }

    fn serialize_i32(self, v: i32) -> Result<Self::Ok, Self::Error> {
        Ok(Value::Int(i128::from(v)))
    }

    fn serialize_i64(self, v: i64) -> Result<Self::Ok, Self::Error> {
        Ok(Value::Int(i128::from(v)))
    }

    fn serialize_i128(self, v: i128) -> Result<Self::Ok, Self::Error> {
        Ok(Value::Int(v))
    }

    fn serialize_u8(self, v: u8) -> Result<Self::Ok, Self::Error> {
        Ok(Value::Int(i128::from(v)))
    }

    fn serialize_u16(self, v: u16) -> Result<Self::Ok, Self::Error> {
        Ok(Value::Int(i128::from(v)))
    }

    fn serialize_u32(self, v: u32) -> Result<Self::Ok, Self::Error> {
        Ok(Value::Int(i128::from(v)))
    }

    fn serialize_u64(self, v: u64) -> Result<Self::Ok, Self::Error> {
        Ok(Value::Int(i128::from(v)))
    }

    fn serialize_u128(self, v: u128) -> Result<Self::Ok, Self::Error> {
        if let Ok(n) = u64::try_from(v) {
            Ok(Value::Int(i128::from(n)))
        } else {
            Ok(Value::BigInt(BigInt::from(v)))
        }
    }

    fn serialize_f32(self, v: f32) -> Result<Self::Ok, Self::Error> {
        Float::try_new(f64::from(v))
            .map(Value::Float)
            .map_err(|e| SerdeError::new(e.to_string()))
    }

    fn serialize_f64(self, v: f64) -> Result<Self::Ok, Self::Error> {
        Float::try_new(v)
            .map(Value::Float)
            .map_err(|e| SerdeError::new(e.to_string()))
    }

    fn serialize_char(self, v: char) -> Result<Self::Ok, Self::Error> {
        Ok(Value::Char(v))
    }

    fn serialize_str(self, v: &str) -> Result<Self::Ok, Self::Error> {
        Ok(Value::String(v.to_owned()))
    }

    fn serialize_bytes(self, v: &[u8]) -> Result<Self::Ok, Self::Error> {
        Ok(Value::List(
            v.iter().map(|&b| Value::Int(i128::from(b))).collect(),
        ))
    }

    fn serialize_none(self) -> Result<Self::Ok, Self::Error> {
        Ok(Value::unit_constructor("None"))
    }

    fn serialize_some<T: Serialize + ?Sized>(self, value: &T) -> Result<Self::Ok, Self::Error> {
        Ok(Value::constructor("Some", [value.serialize(self)?]))
    }

    fn serialize_unit(self) -> Result<Self::Ok, Self::Error> {
        Ok(Value::Unit)
    }

    fn serialize_unit_struct(self, _name: &'static str) -> Result<Self::Ok, Self::Error> {
        Ok(Value::Unit)
    }

    fn serialize_unit_variant(
        self,
        _name: &'static str,
        _variant_index: u32,
        variant: &'static str,
    ) -> Result<Self::Ok, Self::Error> {
        if is_valid_con(variant) {
            Ok(Value::unit_constructor(variant))
        } else if let Some((path, name)) = split_qualified_con(variant) {
            Ok(Value::qualified_constructor(path, name, []))
        } else {
            Ok(Value::String(variant.to_owned()))
        }
    }

    fn serialize_newtype_struct<T: Serialize + ?Sized>(
        self,
        name: &'static str,
        value: &T,
    ) -> Result<Self::Ok, Self::Error> {
        if name == BIGINT_NEWTYPE {
            let encoded = value.serialize(self)?;
            let kind = encoded.kind_name();
            return match encoded.into_string() {
                Some(text) => BigInt::parse(&text)
                    .map(Value::BigInt)
                    .map_err(|e| SerdeError::new(e.to_string())),
                None => Err(SerdeError::new(format!(
                    "expected decimal string for BigInt, got {kind}"
                ))),
            };
        }
        value.serialize(self)
    }

    fn serialize_newtype_variant<T: Serialize + ?Sized>(
        self,
        _name: &'static str,
        _variant_index: u32,
        variant: &'static str,
        value: &T,
    ) -> Result<Self::Ok, Self::Error> {
        let payload = value
            .serialize(self)
            .map_err(|e| e.in_constructor(variant))?;
        Ok(wrap_single_variant_payload(variant, payload))
    }

    fn serialize_seq(self, len: Option<usize>) -> Result<Self::SerializeSeq, Self::Error> {
        Ok(SeqSerializer {
            items: Vec::with_capacity(len.unwrap_or(0)),
        })
    }

    fn serialize_tuple(self, len: usize) -> Result<Self::SerializeTuple, Self::Error> {
        Ok(TupleSerializer {
            items: Vec::with_capacity(len),
        })
    }

    fn serialize_tuple_struct(
        self,
        _name: &'static str,
        len: usize,
    ) -> Result<Self::SerializeTupleStruct, Self::Error> {
        Ok(TupleSerializer {
            items: Vec::with_capacity(len),
        })
    }

    fn serialize_tuple_variant(
        self,
        _name: &'static str,
        _variant_index: u32,
        variant: &'static str,
        len: usize,
    ) -> Result<Self::SerializeTupleVariant, Self::Error> {
        Ok(TupleVariantSerializer {
            variant,
            items: Vec::with_capacity(len),
        })
    }

    fn serialize_map(self, len: Option<usize>) -> Result<Self::SerializeMap, Self::Error> {
        Ok(MapSerializer {
            entries: Vec::with_capacity(len.unwrap_or(0)),
            next_key: None,
        })
    }

    fn serialize_struct(
        self,
        _name: &'static str,
        _len: usize,
    ) -> Result<Self::SerializeStruct, Self::Error> {
        Ok(StructSerializer {
            fields: BTreeMap::new(),
        })
    }

    fn serialize_struct_variant(
        self,
        _name: &'static str,
        _variant_index: u32,
        variant: &'static str,
        _len: usize,
    ) -> Result<Self::SerializeStructVariant, Self::Error> {
        Ok(StructVariantSerializer {
            variant,
            fields: BTreeMap::new(),
        })
    }
}

#[doc(hidden)]
pub struct SeqSerializer {
    items: Vec<Value>,
}

impl SerializeSeq for SeqSerializer {
    type Ok = Value;
    type Error = SerdeError;

    fn serialize_element<T: Serialize + ?Sized>(&mut self, value: &T) -> Result<(), Self::Error> {
        let idx = self.items.len();
        self.items
            .push(value.serialize(Serializer).map_err(|e| e.in_index(idx))?);
        Ok(())
    }

    fn end(self) -> Result<Self::Ok, Self::Error> {
        Ok(Value::List(self.items))
    }
}

#[doc(hidden)]
pub struct TupleSerializer {
    items: Vec<Value>,
}

impl SerializeTuple for TupleSerializer {
    type Ok = Value;
    type Error = SerdeError;

    fn serialize_element<T: Serialize + ?Sized>(&mut self, value: &T) -> Result<(), Self::Error> {
        let idx = self.items.len();
        self.items
            .push(value.serialize(Serializer).map_err(|e| e.in_index(idx))?);
        Ok(())
    }

    fn end(self) -> Result<Self::Ok, Self::Error> {
        if self.items.is_empty() {
            Ok(Value::Unit)
        } else {
            Ok(Value::Tuple(self.items))
        }
    }
}

impl SerializeTupleStruct for TupleSerializer {
    type Ok = Value;
    type Error = SerdeError;

    fn serialize_field<T: Serialize + ?Sized>(&mut self, value: &T) -> Result<(), Self::Error> {
        let idx = self.items.len();
        self.items
            .push(value.serialize(Serializer).map_err(|e| e.in_index(idx))?);
        Ok(())
    }

    fn end(self) -> Result<Self::Ok, Self::Error> {
        if self.items.is_empty() {
            Ok(Value::Unit)
        } else {
            Ok(Value::Tuple(self.items))
        }
    }
}

#[doc(hidden)]
pub struct TupleVariantSerializer {
    variant: &'static str,
    items: Vec<Value>,
}

impl SerializeTupleVariant for TupleVariantSerializer {
    type Ok = Value;
    type Error = SerdeError;

    fn serialize_field<T: Serialize + ?Sized>(&mut self, value: &T) -> Result<(), Self::Error> {
        let idx = self.items.len();
        let val = value
            .serialize(Serializer)
            .map_err(|e| e.in_arg(idx).in_constructor(self.variant))?;
        self.items.push(val);
        Ok(())
    }

    fn end(self) -> Result<Self::Ok, Self::Error> {
        Ok(wrap_tuple_variant_payload(self.variant, self.items))
    }
}

#[doc(hidden)]
pub struct MapSerializer {
    entries: Vec<(Value, Value)>,
    next_key: Option<Value>,
}

impl SerializeMap for MapSerializer {
    type Ok = Value;
    type Error = SerdeError;

    fn serialize_key<T: Serialize + ?Sized>(&mut self, key: &T) -> Result<(), Self::Error> {
        let idx = self.entries.len();
        self.next_key = Some(key.serialize(Serializer).map_err(|e| e.in_index(idx))?);
        Ok(())
    }

    fn serialize_value<T: Serialize + ?Sized>(&mut self, value: &T) -> Result<(), Self::Error> {
        let key = self
            .next_key
            .take()
            .ok_or_else(|| SerdeError::new("serialize_value called before serialize_key"))?;
        let idx = self.entries.len();
        let val = value.serialize(Serializer).map_err(|e| {
            if let Some(field) = key.as_str() {
                e.in_field(field)
            } else {
                e.in_index(idx)
            }
        })?;
        self.entries.push((key, val));
        Ok(())
    }

    fn end(self) -> Result<Self::Ok, Self::Error> {
        Ok(entries_to_record_or_map(self.entries))
    }
}

#[doc(hidden)]
pub struct StructSerializer {
    fields: BTreeMap<String, Value>,
}

impl SerializeStruct for StructSerializer {
    type Ok = Value;
    type Error = SerdeError;

    fn serialize_field<T: Serialize + ?Sized>(
        &mut self,
        key: &'static str,
        value: &T,
    ) -> Result<(), Self::Error> {
        let val = value.serialize(Serializer).map_err(|e| e.in_field(key))?;
        insert_record_field(&mut self.fields, key, val)
    }

    fn end(self) -> Result<Self::Ok, Self::Error> {
        Ok(Value::Record(self.fields))
    }
}

#[doc(hidden)]
pub struct StructVariantSerializer {
    variant: &'static str,
    fields: BTreeMap<String, Value>,
}

impl SerializeStructVariant for StructVariantSerializer {
    type Ok = Value;
    type Error = SerdeError;

    fn serialize_field<T: Serialize + ?Sized>(
        &mut self,
        key: &'static str,
        value: &T,
    ) -> Result<(), Self::Error> {
        let val = value
            .serialize(Serializer)
            .map_err(|e| e.in_field(key).in_constructor(self.variant))?;
        insert_record_field(&mut self.fields, key, val).map_err(|e| e.in_constructor(self.variant))
    }

    fn end(self) -> Result<Self::Ok, Self::Error> {
        Ok(wrap_single_variant_payload(
            self.variant,
            Value::Record(self.fields),
        ))
    }
}

fn insert_record_field(
    fields: &mut BTreeMap<String, Value>,
    key: &str,
    value: Value,
) -> Result<(), SerdeError> {
    if !is_valid_record_field(key) {
        return Err(SerdeError::new(format!(
            "record field `{key}` is not a valid FLN/Flick record label"
        ))
        .in_field(key));
    }
    if fields.contains_key(key) {
        return Err(SerdeError::new(format!("duplicate record field `{key}`")).in_field(key));
    }
    fields.insert(key.to_owned(), value);
    Ok(())
}

fn split_qualified_con(variant: &str) -> Option<(Vec<&str>, &str)> {
    if !variant.contains('.') || !is_valid_module_name(variant) {
        return None;
    }
    let mut parts: Vec<&str> = variant.split('.').collect();
    let name = parts.pop()?;
    Some((parts, name))
}

fn wrap_non_con_variant(variant: &'static str, payload: Value) -> Value {
    if is_valid_record_field(variant) {
        Value::Record(BTreeMap::from([(variant.to_owned(), payload)]))
    } else {
        Value::constructor(
            "Map",
            [Value::List(vec![Value::Tuple(vec![
                Value::String(variant.to_owned()),
                payload,
            ])])],
        )
    }
}

fn wrap_single_variant_payload(variant: &'static str, payload: Value) -> Value {
    if is_valid_con(variant) {
        return Value::constructor(variant, [payload]);
    }
    if let Some((path, name)) = split_qualified_con(variant) {
        return Value::qualified_constructor(path, name, [payload]);
    }
    wrap_non_con_variant(variant, payload)
}

fn wrap_tuple_variant_payload(variant: &'static str, args: Vec<Value>) -> Value {
    if is_valid_con(variant) {
        return Value::constructor(variant, args);
    }
    if let Some((path, name)) = split_qualified_con(variant) {
        return Value::qualified_constructor(path, name, args);
    }
    let payload = if args.is_empty() {
        Value::Unit
    } else {
        Value::Tuple(args)
    };
    wrap_non_con_variant(variant, payload)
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
        let mut pairs: Vec<Value> = entries
            .into_iter()
            .map(|(k, v)| Value::Tuple(vec![k, v]))
            .collect();
        pairs.sort();
        Value::constructor("Map", [Value::List(pairs)])
    }
}
