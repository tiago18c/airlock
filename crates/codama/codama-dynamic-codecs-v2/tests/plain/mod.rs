//! Values as the recorded cases of upstream have them. The tests of
//! `codama-dynamic-parsers-v2` read this file too.

use codama_dynamic_codecs_v2::{encode_bytes, NumberValue, Value};
use codama_nodes::BytesEncoding;
use serde_json::{json, Map, Value as Json};

fn number(n: &NumberValue) -> Json {
    match n {
        NumberValue::Unsigned(n) => json!({ "$n": n.to_string() }),
        NumberValue::Signed(n) => json!({ "$n": n.to_string() }),
        NumberValue::Float(n)
            if n.fract() == 0.0
                && n.abs() < 2f64.powi(53)
                && !(*n == 0.0 && n.is_sign_negative()) =>
        {
            json!({ "$n": float(*n) })
        }
        NumberValue::Float(n) => json!({ "$f": float(*n) }),
    }
}

/// A map's key, as JavaScript names a property.
fn key(value: &Value) -> String {
    match value {
        Value::String(text) => text.clone(),
        Value::Bool(b) => b.to_string(),
        Value::Number(NumberValue::Unsigned(n)) => n.to_string(),
        Value::Number(NumberValue::Signed(n)) => n.to_string(),
        Value::Number(NumberValue::Float(n)) => float(*n),
        Value::PublicKey(key) => bs58::encode(key).into_string(),
        Value::Enum {
            variant,
            data: None,
        } => variant.clone(),
        other => json_key(other),
    }
}

/// As JavaScript writes one.
fn float(n: f64) -> String {
    if n != 0.0 && n.is_finite() && !(1e-6..1e21).contains(&n.abs()) {
        let text = format!("{n:e}");
        return match text.contains("e-") {
            true => text,
            false => text.replace('e', "e+"),
        };
    }
    n.to_string().replace("inf", "Infinity")
}

fn json_key(value: &Value) -> String {
    let list = |items: &[Value]| items.iter().map(json_key).collect::<Vec<_>>().join(",");
    match value {
        Value::Number(NumberValue::Float(n)) if *n == 0.0 && n.is_sign_negative() => "-0.0".into(),
        Value::Number(_) => key(value),
        Value::Array(items) | Value::Tuple(items) | Value::Set(items) => {
            format!("[{}]", list(items))
        }
        Value::Struct(fields) => {
            let fields = fields
                .iter()
                .map(|(name, value)| format!("{}:{}", json!(name), json_key(value)));
            format!("{{{}}}", fields.collect::<Vec<_>>().join(","))
        }
        Value::Bool(_) | Value::String(_) | Value::PublicKey(_) => to_json(value).to_string(),
        Value::Bytes(bytes) => json!([
            "base64",
            encode_bytes(BytesEncoding::Base64, bytes).unwrap()
        ])
        .to_string(),
        Value::Option(Some(value)) => {
            format!(r#"{{"__option":"Some","value":{}}}"#, json_key(value))
        }
        Value::Option(None) => r#"{"__option":"None"}"#.into(),
        // Upstream has the discriminator here too.
        Value::Enum { variant, data } => match data {
            Some(data) => format!(r#"{{"__kind":"{variant}","data":{}}}"#, json_key(data)),
            None => format!(r#"{{"__kind":"{variant}"}}"#),
        },
        Value::Map(_) => format!("{value:?}"),
    }
}

pub fn to_json(value: &Value) -> Json {
    let list = |items: &[Value]| Json::Array(items.iter().map(to_json).collect());
    match value {
        Value::Number(n) => number(n),
        Value::Bool(b) => json!(b),
        Value::String(text) => json!(text),
        Value::Bytes(bytes) => json!({ "$b": hex::encode(bytes) }),
        Value::PublicKey(key) => json!(bs58::encode(key).into_string()),
        Value::Array(items) | Value::Set(items) | Value::Tuple(items) => list(items),
        Value::Map(entries) => Json::Object(
            entries
                .iter()
                .map(|(name, value)| (key(name), to_json(value)))
                .collect::<Map<_, _>>(),
        ),
        Value::Struct(fields) => Json::Object(
            fields
                .iter()
                .map(|(name, value)| (name.clone(), to_json(value)))
                .collect::<Map<_, _>>(),
        ),
        Value::Enum { variant, data } => match data {
            Some(data) => json!({ "__kind": variant, "data": to_json(data) }),
            None => json!({ "__kind": variant }),
        },
        Value::Option(Some(value)) => json!({ "__option": "Some", "value": to_json(value) }),
        Value::Option(None) => json!({ "__option": "None" }),
    }
}
