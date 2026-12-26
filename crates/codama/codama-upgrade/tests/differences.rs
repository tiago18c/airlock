//! Where the port does more than upstream, and what a hostile IDL gets.

use codama_upgrade::{upgrade_from_json, upgrade_v1_to_v2, UpgradeError, MAX_DEPTH};
use serde_json::{json, Value};

fn root(program: Value) -> Value {
    let mut root = json!({
        "kind": "rootNode", "standard": "codama", "version": "1.8.0",
        "program": { "kind": "programNode", "name": "p", "publicKey": "1111", "version": "1.0.0" },
    });
    for (attribute, value) in program.as_object().unwrap() {
        root["program"][attribute] = value.clone();
    }
    root
}

fn number(format: &str) -> Value {
    json!({ "kind": "numberTypeNode", "format": format, "endian": "le" })
}

fn link(name: &str) -> Value {
    json!({ "kind": "definedTypeLinkNode", "name": name })
}

fn defined(name: &str, ty: Value) -> Value {
    json!({ "kind": "definedTypeNode", "name": name, "type": ty })
}

fn cause(error: UpgradeError) -> UpgradeError {
    match error {
        UpgradeError::In { source, .. } => cause(*source),
        error => error,
    }
}

/// A main thread's stack is a megabyte on Windows.
fn on_a_main_threads_stack<T: Send + 'static>(run: impl FnOnce() -> T + Send + 'static) -> T {
    std::thread::Builder::new()
        .stack_size(1024 * 1024)
        .spawn(run)
        .unwrap()
        .join()
        .unwrap()
}

#[test]
fn an_argument_may_be_named_by_a_path_into_it() {
    let args = json!({ "kind": "structTypeNode", "fields": [
        { "kind": "structFieldTypeNode", "name": "decimals", "type": number("u8") },
        { "kind": "structFieldTypeNode", "name": "rate", "type": number("f64") },
    ]});
    let argument = |name: &str| json!({ "kind": "argumentValueNode", "name": name });
    let v1 = root(json!({
        "definedTypes": [defined("args", args)],
        "instructions": [{
            "kind": "instructionNode", "name": "send",
            "provides": [
                { "kind": "providedNode", "name": "decimals", "node": argument("args.decimals") },
            ],
            "accounts": [{
                "kind": "instructionAccountNode", "name": "fees",
                "isSigner": false, "isWritable": false,
                "defaultValue": {
                    "kind": "conditionalValueNode",
                    "condition": argument("args.rate"),
                    "value": { "kind": "numberValueNode", "number": 1 },
                    "ifTrue": { "kind": "payerValueNode" },
                },
            }],
            "arguments": [
                { "kind": "instructionArgumentNode", "name": "args", "type": link("args") },
            ],
        }],
    }));
    let v2 = upgrade_v1_to_v2(&v1).unwrap();
    let instruction = &v2["program"]["instructions"][0];
    assert_eq!(
        instruction["provides"][0]["node"],
        json!({ "kind": "dataValueNode", "path": "args.decimals" })
    );
    // What it is compared with is typed by the field, not by the argument.
    assert_eq!(
        instruction["accounts"][0]["defaultValue"]["value"],
        json!({ "kind": "floatValueNode", "value": "1" })
    );

    // A path into an extra argument relies on it as much as its name does.
    let mut v1 = v1;
    let instruction = &mut v1["program"]["instructions"][0];
    instruction["extraArguments"] = instruction["arguments"].take();
    instruction["provides"].take();
    let v2 = upgrade_v1_to_v2(&v1).unwrap();
    let account = &v2["program"]["instructions"][0]["accounts"][0];
    assert_eq!(account.get("defaultValue"), None);
    assert_eq!(
        account["plugins"][0]["payload"],
        json!({ "name": "resolveSendFees", "dependsOn": ["data.args.rate"] })
    );
}

#[test]
fn a_64_bit_constant_keeps_every_digit() {
    let v1 = root(json!({ "constants": [{
        "kind": "constantNode", "name": "all", "type": number("u64"),
        "value": { "kind": "numberValueNode", "number": u64::MAX },
    }]}));
    let v2 = upgrade_from_json(&v1.to_string()).unwrap();
    assert_eq!(
        v2["program"]["constants"][0]["value"]["value"],
        "18446744073709551615"
    );
}

#[test]
fn a_node_it_does_not_know_is_refused_and_named() {
    for ty in [
        json!({ "kind": "mysteryTypeNode" }),
        json!({ "kind": "arrayTypeNode", "item": number("u8") }),
        json!({ "kind": "arrayTypeNode", "item": number("u8"), "count": 3 }),
        json!({ "kind": "structTypeNode", "fields": {} }),
        json!({ "kind": "fixedSizeTypeNode", "size": [1], "type": number("u8") }),
        json!({}),
    ] {
        let v1 = root(json!({ "definedTypes": [defined("odd", ty.clone())] }));
        let error = upgrade_v1_to_v2(&v1).unwrap_err();
        assert!(
            error.to_string().starts_with("type `odd`: "),
            "{ty}: {error}"
        );
    }
}

#[test]
fn an_idl_that_nests_too_deep_is_refused() {
    let nested = |levels: usize| {
        let item = (0..levels).fold(
            number("u8"),
            |item, _| json!({ "kind": "remainderOptionTypeNode", "item": item }),
        );
        root(json!({ "definedTypes": [defined("deep", item)] }))
    };
    on_a_main_threads_stack(move || {
        // The root, the program, the list, the type and its number.
        let deepest = nested(MAX_DEPTH - 5);
        upgrade_v1_to_v2(&deepest).unwrap();
        let error = upgrade_v1_to_v2(&nested(MAX_DEPTH - 4)).unwrap_err();
        assert!(matches!(error, UpgradeError::TooDeep));
    });
}

/// An instruction with a default to provide, so that every injection it can
/// reach is looked for.
fn provides_a_default(name: &str, argument_type: Value) -> Value {
    json!({ "kind": "instructionNode", "name": name, "arguments": [
        { "kind": "instructionArgumentNode", "name": "bump", "type": number("u8"),
          "defaultValue": { "kind": "accountBumpValueNode", "name": "vault" } },
        { "kind": "instructionArgumentNode", "name": "data", "type": argument_type },
    ]})
}

#[test]
fn a_long_chain_of_links_takes_no_stack() {
    let types: Vec<Value> = (0..20_000)
        .map(|index| defined(&format!("t{index}"), link(&format!("t{}", index + 1))))
        .collect();
    let v1 = root(json!({
        "definedTypes": types,
        "instructions": [provides_a_default("open", link("t0"))],
    }));
    on_a_main_threads_stack(move || {
        upgrade_v1_to_v2(&v1).unwrap();
    });
}

#[test]
fn types_that_link_to_themselves_end() {
    let v1 = root(json!({
        "definedTypes": [defined("a", link("b")), defined("b", link("a"))],
        "constants": [{
            "kind": "constantNode", "name": "one", "type": link("a"),
            "value": { "kind": "numberValueNode", "number": 1 },
        }],
        "instructions": [provides_a_default("open", link("a"))],
    }));
    let v2 = upgrade_v1_to_v2(&v1).unwrap();
    let one = &v2["program"]["constants"][0]["value"];
    assert_eq!(one, &json!({ "kind": "integerValueNode", "value": "1" }));
}

#[test]
fn an_idl_that_asks_for_too_much_work_is_refused() {
    // Each value follows the whole chain of links to find its type.
    let chain: Vec<Value> = (0..8_000)
        .map(|index| defined(&format!("t{index}"), link(&format!("t{}", index + 1))))
        .collect();
    let constants: Vec<Value> = (0..8_000)
        .map(|_| {
            json!({ "kind": "constantNode", "name": "c", "type": link("t0"),
                    "value": { "kind": "numberValueNode", "number": 1 } })
        })
        .collect();
    let values = root(json!({ "definedTypes": chain, "constants": constants }));

    // Each instruction looks for injections in the same large type.
    let fields: Vec<Value> = (0..8_000)
        .map(|_| json!({ "kind": "structFieldTypeNode", "name": "f", "type": number("u8") }))
        .collect();
    let large = defined(
        "large",
        json!({ "kind": "structTypeNode", "fields": fields }),
    );
    let instructions: Vec<Value> = (0..4_000)
        .map(|_| provides_a_default("open", link("large")))
        .collect();
    let injections = root(json!({ "definedTypes": [large], "instructions": instructions }));

    // Each account writes out the long name of a seed its PDA leaves out.
    let long = "s".repeat(500_000);
    let accounts: Vec<Value> = (0..4_000)
        .map(|_| {
            json!({ "kind": "instructionAccountNode", "name": "a", "defaultValue": {
                "kind": "conditionalValueNode",
                "condition": { "kind": "resolverValueNode", "name": "r" },
                "ifTrue": { "kind": "pdaValueNode", "pda": { "kind": "pdaLinkNode", "name": "x" } },
            }})
        })
        .collect();
    let seed = json!({ "kind": "variablePdaSeedNode", "name": long, "type": number("u8") });
    let names = root(json!({
        "pdas": [{ "kind": "pdaNode", "name": "x", "seeds": [seed] }],
        "instructions": [{
            "kind": "instructionNode", "name": "open", "accounts": accounts,
            "arguments": [
                { "kind": "instructionArgumentNode", "name": long, "type": number("u8") },
            ],
        }],
    }));

    for (name, v1) in [
        ("values", values),
        ("injections", injections),
        ("names", names),
    ] {
        assert!(v1.to_string().len() < 2_500_000, "{name}");
        let started = std::time::Instant::now();
        let error = upgrade_v1_to_v2(&v1).unwrap_err();
        eprintln!("{name}: refused in {:?}", started.elapsed());
        assert!(matches!(cause(error), UpgradeError::TooLarge), "{name}");
    }
}
