//! Every codec upstream's own tests make, with what upstream reads and writes
//! with it.
//!
//! `fixtures/upstream-cases.json` was recorded by running the tests of
//! `packages/dynamic-codecs` at the commit the README names. A number in it is
//! `{"$n": "1"}`, a float `{"$f": "1.5"}`, bytes `{"$b": "00ff"}` and no value
//! `{"$u": 1}`; the rest is in the shape of the TypeScript values, without the
//! discriminators, which a value here does not have.

use codama_dynamic_codecs_v2::{encode_bytes, get_node_codec, NumberValue, Value};
use codama_dynamic_core::{get_linkables_from_node, NodePath};
use codama_nodes::{BytesEncoding, Node, NodeRef};
use serde_json::{json, Map, Value as Json};
use std::rc::Rc;

/// Where this crate differs on purpose.
const DIFFERENT: [&str; 5] = [
    // A type that never ends gets a codec, which can neither read nor write.
    "it rejects defined types whose every value nests another one",
    "it rejects defined types aliasing themselves",
    "it names the defined type with no finite value when linking to it",
    // Upstream's key is text, with the discriminator in it.
    "it round-trips enum keys, using the identifiers of variants without data",
    // Both read a set that holds an item twice, and neither writes one.
    "it keeps duplicate items when decoding",
];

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

fn to_json(value: &Value) -> Json {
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

/// `None` for no value.
fn from_json(json: &Json) -> Option<Value> {
    let list = |items: &[Json]| items.iter().filter_map(from_json).collect::<Vec<_>>();
    Some(match json {
        Json::Null => Value::Option(None),
        Json::Bool(b) => Value::Bool(*b),
        Json::String(text) => Value::String(text.clone()),
        Json::Array(items) => Value::Array(list(items)),
        Json::Number(_) => unreachable!("a number is written as an object"),
        Json::Object(fields) => {
            let text = |name: &str| fields.get(name).and_then(Json::as_str);
            if fields.contains_key("$u") {
                return None;
            } else if let Some(n) = text("$n") {
                match n.parse() {
                    Ok(n) => Value::Number(NumberValue::Unsigned(n)),
                    Err(_) => Value::Number(NumberValue::Signed(n.parse().unwrap())),
                }
            } else if let Some(n) = text("$f") {
                n.replace("Infinity", "inf").parse::<f64>().unwrap().into()
            } else if let Some(bytes) = text("$b") {
                Value::Bytes(hex::decode(bytes).unwrap())
            } else if let Some(entries) = fields.get("$map").and_then(Json::as_array) {
                let at = |entry: &Json, index: usize| from_json(&entry[index]);
                let entries = entries.iter().filter_map(|e| Some((at(e, 0)?, at(e, 1)?)));
                Value::Map(entries.collect())
            } else if let Some(option) = text("__option") {
                let value = fields.get("value").and_then(from_json);
                assert_eq!(option == "Some", fields.contains_key("value"));
                Value::Option(value.map(Box::new))
            } else if let Some(variant) = text("__kind") {
                Value::Enum {
                    variant: variant.into(),
                    data: fields.get("data").and_then(from_json).map(Box::new),
                }
            } else {
                Value::struct_from(
                    fields
                        .iter()
                        .filter_map(|(name, value)| Some((name.clone(), from_json(value)?))),
                )
            }
        }
    })
}

/// The path through the tree of its first node, as each node of it was written
/// out on its own.
fn path_of(nodes: &[Node]) -> NodePath<'_> {
    let mut path: Vec<NodeRef> = Vec::new();
    for node in nodes {
        let node = NodeRef::from(node);
        let inside = path.last().and_then(|parent| {
            let children = parent.children();
            children.into_iter().find(|child| *child == node)
        });
        path.push(inside.unwrap_or(node));
    }
    NodePath::from(path)
}

fn check(case: &Json) -> Vec<String> {
    let nodes: Vec<Node> = serde_json::from_value(case["path"].clone()).unwrap();
    let path = path_of(&nodes);
    let linkables = Rc::new(get_linkables_from_node(&nodes[0]));
    let calls = case["calls"].as_array().unwrap();
    let codec = match get_node_codec(&path, &linkables) {
        Ok(codec) => codec,
        Err(error) if calls.is_empty() => {
            let _ = error.to_string();
            return vec![];
        }
        Err(error) => return vec![format!("no codec: {error}")],
    };
    let mut wrong = Vec::new();
    if calls.is_empty() {
        wrong.push("upstream makes no codec".to_string());
    }
    if case["fixedSize"].as_u64() != codec.fixed_size().map(|size| size as u64) {
        wrong.push(format!("the fixed size is {:?}", codec.fixed_size()));
    }
    for call in calls {
        let bytes = |name: &str| hex::decode(call[name].as_str().unwrap()).unwrap();
        if let Some(value) = call.get("encode") {
            // The API takes no missing value, only a struct without some.
            let Some(value) = from_json(value) else {
                continue;
            };
            match (codec.encode(&value), call.get("error")) {
                (Err(_), Some(_)) => {}
                (Ok(written), None) if written == bytes("bytes") => {}
                // An object is a struct or a map: which one, its type knows.
                (Err(_), None) if codec.decode(&bytes("bytes")).is_ok_and(is_map) => {}
                (written, _) => wrong.push(format!("{call} writes {written:02x?}")),
            }
        } else {
            match (codec.decode(&bytes("decode")), call.get("error")) {
                (Err(_), Some(_)) => {}
                // An instruction without data: no value there, no fields here.
                (Ok(value), None) if call["value"].get("$u").is_some() => {
                    assert_eq!(value, Value::struct_from([]));
                }
                (Ok(value), None) if to_json(&value) == call["value"] => {
                    let again = codec.encode(&value);
                    let same = match call.get("again") {
                        Some(Json::Null) => again.is_err(),
                        Some(_) => again.as_ref().is_ok_and(|again| *again == bytes("again")),
                        None => again.as_ref().is_ok_and(|again| {
                            to_json(&codec.decode(again).unwrap()) == call["value"]
                        }),
                    };
                    if !same {
                        wrong.push(format!("{call} is written back as {again:02x?}"));
                    }
                }
                (value, _) => wrong.push(format!(
                    "{call} reads {:?}",
                    value.map(|value| to_json(&value).to_string())
                )),
            }
        }
    }
    wrong
}

fn is_map(value: Value) -> bool {
    matches!(value, Value::Map(_))
}

#[test]
fn reads_and_writes_what_upstream_does() {
    let cases: Vec<Json> =
        serde_json::from_str(include_str!("fixtures/upstream-cases.json")).unwrap();
    assert!(cases.len() > 150, "only {} cases", cases.len());
    let mut wrong = Vec::new();
    for case in &cases {
        let name = case["name"].as_str().unwrap();
        let found = check(case);
        if found.is_empty() == DIFFERENT.contains(&name) {
            wrong.push(format!("{name}: {found:#?}"));
        }
    }
    assert!(
        wrong.is_empty(),
        "{} cases:\n{}",
        wrong.len(),
        wrong.join("\n")
    );
}

/// For a file of more cases, one a line: `CODEC_CASES=file cargo test -- --ignored`.
#[test]
#[ignore = "reads the file CODEC_CASES names"]
fn reads_and_writes_what_upstream_does_in_a_file() {
    let file = std::fs::read_to_string(std::env::var("CODEC_CASES").unwrap()).unwrap();
    let mut wrong = 0;
    for line in file.lines() {
        let case: Json = serde_json::from_str(line).unwrap();
        for found in check(&case) {
            wrong += 1;
            println!("{} {found}", case["name"]);
        }
    }
    println!("{} cases, {wrong} differences", file.lines().count());
}
