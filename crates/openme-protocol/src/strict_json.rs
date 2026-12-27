//! Bounded JSON documents for storage and auxiliary services.
//! Adapted from RevoCore native/src/OpenRevo.CoreBridge/src/resident/plugins/models.rs (5691E340).
use serde::{
    de::{self, MapAccess, SeqAccess, Visitor},
    Deserialize,
};
use serde_json::{Map, Value};
use std::fmt;
struct Strict(Value);
impl<'de> Deserialize<'de> for Strict {
    fn deserialize<D: de::Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        struct V;
        impl<'de> Visitor<'de> for V {
            type Value = Strict;
            fn expecting(&self, f: &mut fmt::Formatter) -> fmt::Result {
                f.write_str("strict JSON")
            }
            fn visit_bool<E: de::Error>(self, v: bool) -> Result<Strict, E> {
                Ok(Strict(Value::Bool(v)))
            }
            fn visit_i64<E: de::Error>(self, v: i64) -> Result<Strict, E> {
                Ok(Strict(v.into()))
            }
            fn visit_u64<E: de::Error>(self, v: u64) -> Result<Strict, E> {
                Ok(Strict(v.into()))
            }
            fn visit_f64<E: de::Error>(self, v: f64) -> Result<Strict, E> {
                serde_json::Number::from_f64(v)
                    .map(|n| Strict(Value::Number(n)))
                    .ok_or_else(|| E::custom("nonfinite number"))
            }
            fn visit_str<E: de::Error>(self, v: &str) -> Result<Strict, E> {
                Ok(Strict(Value::String(v.into())))
            }
            fn visit_string<E: de::Error>(self, v: String) -> Result<Strict, E> {
                Ok(Strict(Value::String(v)))
            }
            fn visit_unit<E: de::Error>(self) -> Result<Strict, E> {
                Ok(Strict(Value::Null))
            }
            fn visit_none<E: de::Error>(self) -> Result<Strict, E> {
                Ok(Strict(Value::Null))
            }
            fn visit_seq<A: SeqAccess<'de>>(self, mut a: A) -> Result<Strict, A::Error> {
                let mut v = Vec::new();
                while let Some(item) = a.next_element::<Strict>()? {
                    v.push(item.0);
                }
                Ok(Strict(Value::Array(v)))
            }
            fn visit_map<A: MapAccess<'de>>(self, mut a: A) -> Result<Strict, A::Error> {
                let mut v = Map::new();
                while let Some(key) = a.next_key::<String>()? {
                    if v.contains_key(&key) {
                        return Err(de::Error::custom("duplicate property"));
                    }
                    v.insert(key, a.next_value::<Strict>()?.0);
                }
                Ok(Strict(Value::Object(v)))
            }
        }
        d.deserialize_any(V)
    }
}

/// Count the optional UTF-8 BOM toward the byte limit. The root has depth zero.
/// Reject duplicate keys and trailing data before converting to the requested type.
pub fn parse<T: de::DeserializeOwned>(
    bytes: &[u8],
    maximum: usize,
    levels: usize,
) -> Result<T, String> {
    if bytes.len() > maximum {
        return Err("JSON超过边界".into());
    }
    let bytes = bytes.strip_prefix(&[0xef, 0xbb, 0xbf]).unwrap_or(bytes);
    let mut de = serde_json::Deserializer::from_slice(bytes);
    let value = Strict::deserialize(&mut de).map_err(|e| e.to_string())?.0;
    de.end().map_err(|e| e.to_string())?;
    fn depth(value: &Value, n: usize, levels: usize) -> bool {
        n <= levels
            && match value {
                Value::Object(v) => v.values().all(|v| depth(v, n + 1, levels)),
                Value::Array(v) => v.iter().all(|v| depth(v, n + 1, levels)),
                _ => true,
            }
    }
    if !depth(&value, 0, levels) {
        return Err("JSON嵌套超过限制".into());
    }
    serde_json::from_value(value).map_err(|e| e.to_string())
}

#[test]
fn document_limits_include_bom_and_reject_ambiguous_input() {
    let doc = b"\xef\xbb\xbf{\"a\":[1]}";
    assert!(parse::<Value>(doc, doc.len(), 2).is_ok());
    assert!(parse::<Value>(doc, doc.len() - 1, 2).is_err());
    assert!(parse::<Value>(doc, doc.len(), 1).is_err());
    for invalid in [r#"{"a":{"k":1,"k":2}}"#, "{} {}"] {
        assert!(parse::<Value>(invalid.as_bytes(), invalid.len(), 32).is_err());
    }
}
