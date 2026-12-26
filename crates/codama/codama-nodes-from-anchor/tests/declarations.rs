//! Type aliases and constants, as Anchor writes them.

use codama_nodes_from_anchor::root_node_from_anchor;
use serde_json::{json, Value};

/// The program of a 0.30 file with `types` and `constants`, as Codama JSON.
fn program(types: Value, constants: Value) -> Value {
    let file = json!({
        "address": "4vJ9JU1bJJE96FWSJKvHsmmFADCg4gpZQff4P3bkLKi",
        "metadata": { "name": "declarations", "version": "0.1.0", "spec": "0.1.0" },
        "instructions": [],
        "types": types,
        "constants": constants,
    });
    let root = root_node_from_anchor(&file.to_string()).unwrap();
    serde_json::to_value(root).unwrap()["program"].clone()
}

/// `pub type TickArrayBitmap = [u64; 8];`
#[test]
fn a_type_alias_is_the_type_it_names() {
    let program = program(
        json!([{ "name": "TickArrayBitmap", "type": { "kind": "type", "alias": { "array": ["u64", 8] } } }]),
        json!([]),
    );
    let alias = &program["definedTypes"][0];
    assert_eq!(alias["name"], "tickArrayBitmap");
    assert_eq!(
        alias["type"],
        json!({
            "kind": "arrayTypeNode",
            "item": { "kind": "numberTypeNode", "format": "u64", "endian": "le" },
            "count": { "kind": "fixedCountNode", "value": 8 },
        })
    );
}

/// Anchor stores the `Debug` output of a string constant, quotes included.
#[test]
fn a_string_constant_loses_the_quotes_anchor_keeps() {
    let constants = [
        (json!({ "type": "string", "value": "\"anchor\"" }), "anchor"),
        (
            json!({ "type": "string", "value": "\"say \\\"hi\\\"\"" }),
            "say \"hi\"",
        ),
        (json!({ "value": "\"untyped\"" }), "untyped"),
        (json!({ "type": "string", "value": "bare" }), "bare"),
        // A Rust escape JSON does not have is kept as written.
        (json!({ "type": "string", "value": "\"\\0\"" }), "\"\\0\""),
        // Text that is JSON but not a string is not a quoted string.
        (json!({ "type": "string", "value": "42" }), "42"),
    ];
    for (mut constant, expected) in constants {
        constant["name"] = json!("SEED");
        let program = program(json!([]), json!([constant]));
        assert_eq!(program["constants"][0]["value"]["string"], expected);
    }
}
