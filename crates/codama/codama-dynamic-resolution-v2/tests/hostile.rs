//! What an IDL written to do harm gets, and what this crate does that upstream
//! does not. Each runs on a stack the size of a main thread's on Windows, where
//! the window explains a transaction.

use codama_dynamic_codecs_v2::{get_node_codec_with_defaults, Value};
use codama_dynamic_core::{get_linkables_from_node, DynamicError, DynamicResult, NodePath};
use codama_dynamic_resolution_v2::{Pubkey, Resolver};
use codama_nodes::{NodeRef, RootNode};
use serde_json::{json, Value as Json};
use std::rc::Rc;
use std::time::{Duration, Instant};

/// Far more than any of these takes, in a debug build on a busy machine.
const LONG: Duration = Duration::from_secs(20);
const PROGRAM: &str = "TokenkegQfeZyiNwAJbNbGKPFXCWuBvf9Ss623VQ5DA";

/// Runs `check` with the one instruction of a program that has these.
fn with_resolver(program: Json, instruction: Json, check: impl FnOnce(Resolver) + Send + 'static) {
    let mut root = json!({
        "kind": "rootNode", "standard": "codama", "version": "2.0.0",
        "program": {
            "kind": "programNode", "identifier": "p", "publicKey": PROGRAM, "version": "1.0.0",
            "instructions": [{ "kind": "instructionNode", "identifier": "i" }],
        },
    });
    let all = root["program"].as_object_mut().unwrap();
    all.extend(program.as_object().unwrap().clone());
    let node = root["program"]["instructions"][0].as_object_mut().unwrap();
    node.extend(instruction.as_object().unwrap().clone());
    let root = root.to_string();
    std::thread::Builder::new()
        .stack_size(1024 * 1024)
        .spawn(move || {
            let root: RootNode = serde_json::from_str(&root).unwrap();
            let linkables = Rc::new(get_linkables_from_node(&root));
            let path = NodePath::from(vec![
                NodeRef::from(&root),
                (&root.program).into(),
                (&root.program.instructions[0]).into(),
            ]);
            let resolver = Resolver::new(&path, &linkables).unwrap();
            let start = Instant::now();
            check(resolver);
            assert!(start.elapsed() < LONG, "took {:?}", start.elapsed());
        })
        .unwrap()
        .join()
        .unwrap();
}

fn key(byte: u8) -> Pubkey {
    Pubkey::new_from_array([byte; 32])
}

fn account(name: &str, default: Json) -> Json {
    let mut node = json!({
        "kind": "instructionAccountNode", "identifier": name,
        "isWritable": false, "isSigner": false,
    });
    if !default.is_null() {
        node["defaultValue"] = default;
    }
    node
}

fn optional(mut account: Json) -> Json {
    account["isOptional"] = json!(true);
    account
}

fn linked(mut node: Json, name: &str) -> Json {
    node["accountLink"] = json!({ "kind": "accountLinkNode", "identifier": name });
    node
}

fn account_value(name: &str) -> Json {
    json!({ "kind": "accountValueNode", "identifier": name })
}

fn data_value(path: &str) -> Json {
    json!({ "kind": "dataValueNode", "path": path })
}

fn injected(key: &str) -> Json {
    json!({ "kind": "injectedValueNode", "key": key })
}

fn provided(name: &str, node: Json) -> Json {
    json!({ "kind": "providedNode", "identifier": name, "node": node })
}

fn number(value: &str) -> Json {
    json!({ "kind": "integerValueNode", "value": value })
}

fn public_key() -> Json {
    json!({ "kind": "publicKeyTypeNode" })
}

fn integer(format: &str) -> Json {
    json!({ "kind": "integerTypeNode", "format": format, "endian": "le" })
}

fn text() -> Json {
    json!({ "kind": "stringTypeNode", "encoding": "utf8" })
}

fn link(name: &str) -> Json {
    json!({ "kind": "definedTypeLinkNode", "identifier": name })
}

fn defined(name: &str, ty: Json) -> Json {
    json!({ "kind": "definedTypeNode", "identifier": name, "type": ty })
}

fn field(name: &str, ty: Json, default: Json) -> Json {
    let mut node = json!({ "kind": "structFieldTypeNode", "identifier": name, "type": ty });
    if !default.is_null() {
        node["defaultValue"] = default;
    }
    node
}

fn structure(fields: Vec<Json>) -> Json {
    json!({ "kind": "structTypeNode", "fields": fields })
}

/// A PDA written out in place, with one seed for each type and value.
fn pda(seeds: Vec<(Json, Json)>) -> Json {
    let named = |index: usize| format!("s{index}");
    let types = seeds.iter().enumerate().map(|(index, (ty, _))| {
        json!({ "kind": "variablePdaSeedNode", "identifier": named(index), "type": ty })
    });
    let values = seeds.iter().enumerate().map(|(index, (_, value))| {
        json!({ "kind": "pdaSeedValueNode", "identifier": named(index), "value": value })
    });
    json!({
        "kind": "pdaValueNode", "seeds": values.collect::<Vec<_>>(),
        "pda": { "kind": "pdaNode", "identifier": "x", "seeds": types.collect::<Vec<_>>() },
    })
}

#[track_caller]
fn too_deep<T: std::fmt::Debug>(result: DynamicResult<T>) {
    let error = result.expect_err("it goes too deep");
    assert!(matches!(error, DynamicError::ValueTooDeep(_)), "{error}");
}

#[track_caller]
fn too_much<T: std::fmt::Debug>(result: DynamicResult<T>) {
    let error = result.expect_err("it takes too much work");
    assert!(matches!(error, DynamicError::TooMuchWork), "{error}");
}

#[track_caller]
fn no_pda<T: std::fmt::Debug>(result: DynamicResult<T>, why: &str) {
    let error = result.expect_err("it has no address");
    assert!(
        matches!(error, DynamicError::FailedToDerivePda(_)),
        "{error}"
    );
    assert!(error.to_string().contains(why), "{error}");
}

/// Accounts that each are derived from the next one, in as deep a way as there
/// is: a branch, of what is injected, with a condition on the next one too.
fn chain(length: usize) -> Json {
    let accounts: Vec<_> = (0..length)
        .map(|index| match index + 1 {
            next if next == length => account(&format!("a{index}"), Json::Null),
            next => account(&format!("a{index}"), injected(&format!("k{next}"))),
        })
        .collect();
    let provides: Vec<_> = (1..length)
        .map(|next| {
            let name = account_value(&format!("a{next}"));
            let derived = pda(vec![
                (public_key(), name.clone()),
                (public_key(), name.clone()),
            ]);
            let branch = json!({
                "kind": "conditionalValueNode", "condition": name, "ifTrue": derived,
            });
            provided(&format!("k{next}"), branch)
        })
        .collect();
    json!({ "accounts": accounts, "provides": provides })
}

#[test]
fn accounts_that_need_each_other_are_followed_up_to_a_limit() {
    // Each needs the next three times over, and none is worked out twice.
    with_resolver(json!({}), chain(10), |resolver| {
        let resolver = resolver.account("a9", key(9));
        let program = PROGRAM.parse().unwrap();
        let mut address = key(9);
        for _ in 0..9 {
            let seeds = [address.as_ref(), address.as_ref()];
            address = Pubkey::find_program_address(&seeds, &program).0;
        }
        assert_eq!(resolver.resolve_account("a0").unwrap(), Some(address));
        assert_eq!(resolver.resolve_accounts().unwrap()[0], Some(address));
    });
    with_resolver(json!({}), chain(5_000), |resolver| {
        let resolver = resolver.account("a4999", key(9));
        too_deep(resolver.resolve_account("a0"));
        too_deep(resolver.resolve_accounts());
        // The end of it is near enough.
        assert!(resolver.resolve_account("a4992").unwrap().is_some());
    });
}

#[test]
fn accounts_in_a_circle_are_an_error() {
    let accounts = json!({ "accounts": [
        account("a", account_value("b")),
        account("b", pda(vec![(public_key(), account_value("a"))])),
    ]});
    with_resolver(json!({}), accounts, |resolver| {
        let error = resolver.resolve_account("a").unwrap_err();
        assert!(error.to_string().contains("a -> b -> a"), "{error}");
    });
    let fields = json!({
        "data": structure(vec![
            field("x", public_key(), injected("y")),
            field("y", public_key(), injected("x")),
        ]),
        "provides": [provided("x", data_value("x")), provided("y", data_value("y"))],
    });
    with_resolver(json!({}), fields, |resolver| {
        let error = resolver.resolve_defaults().unwrap_err();
        assert!(
            error.to_string().contains("data.x -> data.y -> data.x"),
            "{error}"
        );
    });
}

/// `find_program_address` panics at each of these.
#[test]
fn seeds_no_address_can_have_are_an_error() {
    let long = |length: usize| {
        let value = json!({ "kind": "stringValueNode", "string": "x".repeat(length) });
        json!({ "accounts": [account("a", pda(vec![(text(), value)]))] })
    };
    with_resolver(json!({}), long(32), |resolver| {
        resolver.resolve_account("a").unwrap();
    });
    with_resolver(json!({}), long(33), |resolver| {
        no_pda(resolver.resolve_account("a"), "33 bytes");
    });
    let many = |count: usize| {
        let seeds = vec![(integer("u8"), number("1")); count];
        json!({ "accounts": [account("a", pda(seeds))] })
    };
    with_resolver(json!({}), many(15), |resolver| {
        resolver.resolve_account("a").unwrap();
    });
    for count in [16, 20_000] {
        with_resolver(json!({}), many(count), move |resolver| {
            no_pda(resolver.resolve_account("a"), &format!("{count} seeds"));
        });
    }
    // And one given by whoever builds the instruction.
    let given = json!({
        "accounts": [account("a", pda(vec![(text(), data_value("name"))]))],
        "data": structure(vec![field("name", text(), Json::Null)]),
    });
    with_resolver(json!({}), given, |resolver| {
        let name = ("name".to_string(), Value::String("x".repeat(100)));
        let resolver = resolver.data(Value::struct_from([name]));
        no_pda(resolver.resolve_account("a"), "100 bytes");
    });
}

#[test]
fn many_addresses_to_derive_end() {
    let accounts = |count: usize| {
        let derived = |index: usize| pda(vec![(integer("u32"), number(&index.to_string()))]);
        let accounts = (0..count).map(|index| account(&format!("a{index}"), derived(index)));
        json!({ "accounts": accounts.collect::<Vec<_>>() })
    };
    // More than any transaction has room for.
    with_resolver(json!({}), accounts(256), |resolver| {
        assert_eq!(resolver.resolve_accounts().unwrap().len(), 256);
    });
    with_resolver(json!({}), accounts(20_000), |resolver| {
        too_much(resolver.resolve_accounts());
    });
}

/// A type as deep as one may be, under accounts as deep as they may be.
#[test]
fn a_deep_type_at_the_end_of_a_deep_chain_is_an_error() {
    let types: Vec<_> = (0..60)
        .map(|index| match index {
            59 => defined("t59", integer("u8")),
            _ => {
                let next = link(&format!("t{}", index + 1));
                defined(
                    &format!("t{index}"),
                    structure(vec![field("n", next, Json::Null)]),
                )
            }
        })
        .collect();
    for length in [2, 10, 12, 14, 16, 20] {
        let mut node = chain(length);
        let last = pda(vec![(link("t0"), data_value("deep"))]);
        node["accounts"][length - 1]["defaultValue"] = last;
        node["data"] = structure(vec![field("deep", link("t0"), Json::Null)]);
        with_resolver(json!({ "definedTypes": types.clone() }), node, |resolver| {
            let deep = (0..59).fold(Value::from(1u8), |value, _| {
                Value::struct_from([("n".to_string(), value)])
            });
            let resolver = resolver.data(Value::struct_from([("deep".to_string(), deep)]));
            // What counts is that it gets here.
            let _ = resolver.resolve_account("a0");
        });
    }
}

#[test]
fn conditions_within_conditions_are_followed_up_to_a_limit() {
    let nested = (0..30).fold(account_value("b"), |inside, _| {
        json!({
            "kind": "conditionalValueNode", "condition": account_value("b"), "ifTrue": inside,
        })
    });
    let node = json!({ "accounts": [account("a", nested), account("b", Json::Null)] });
    with_resolver(json!({}), node, |resolver| {
        let found = resolver.account("b", key(1)).resolve_account("a");
        assert_eq!(found.unwrap(), Some(key(1)));
    });
    let provides: Vec<_> = (0..5_000)
        .map(|index| {
            let next = injected(&format!("k{}", index + 1));
            provided(&format!("k{index}"), next)
        })
        .collect();
    let node = json!({ "accounts": [account("a", injected("k0"))], "provides": provides });
    with_resolver(json!({}), node, |resolver| {
        resolver.resolve_account("a").unwrap_err();
        assert!(!resolver.reads_account_data().unwrap_or_default());
    });
}

#[test]
fn a_path_through_types_without_end_is_an_error() {
    let types = json!({ "definedTypes": [
        defined("a", link("b")), defined("b", link("a")),
        defined("s", structure(vec![field("next", link("s"), Json::Null)])),
    ]});
    let nexts = |count: usize| vec!["next"; count].join(".");
    for (data, path) in [
        (link("a"), "x".to_string()),
        (link("a"), "data".to_string()),
        (link("s"), "next.data".to_string()),
        (link("s"), nexts(5_000)),
        (link("s"), nexts(60)),
    ] {
        let node = json!({ "accounts": [account("a", data_value(&path))], "data": data });
        with_resolver(types.clone(), node, |resolver| {
            resolver.resolve_account("a").unwrap_err();
            let _ = resolver.reads_account_data();
        });
    }
}

/// A mint, and a token account that links to one.
fn accounts_with_data() -> Json {
    let mint = structure(vec![
        field("owner", public_key(), Json::Null),
        field("decimals", integer("u8"), Json::Null),
    ]);
    let token = structure(vec![field(
        "mint",
        linked(public_key(), "mint"),
        Json::Null,
    )]);
    json!({ "accounts": [
        { "kind": "accountNode", "identifier": "mint", "data": mint },
        { "kind": "accountNode", "identifier": "token", "data": token },
    ]})
}

/// An account whose data is not at hand is named, one at a time.
#[test]
fn account_data_is_asked_for_and_then_read() {
    let node = json!({
        "accounts": [linked(account("source", Json::Null), "token")],
        "data": structure(vec![{
            let mut decimals = field("decimals", integer("u8"), injected("decimals"));
            decimals["defaultValueStrategy"] = json!("omitted");
            decimals
        }]),
        "provides": [provided("decimals", json!({
            "kind": "accountDataValueNode", "account": "source", "path": "mint.data.decimals",
        }))],
    });
    with_resolver(accounts_with_data(), node, |mut resolver| {
        assert!(resolver.reads_account_data().unwrap());
        resolver = resolver.account("source", key(1));
        let mint = [vec![7; 32], vec![6]].concat();
        for (address, data) in [(key(1), vec![2; 32]), (key(2), mint)] {
            let error = resolver.resolve_defaults().unwrap_err();
            let DynamicError::AccountDataNotLoaded(needed) = error else {
                panic!("{error}")
            };
            assert_eq!(needed, address);
            resolver = resolver.account_data(address, data);
        }
        let defaults = resolver.resolve_defaults().unwrap();
        let [(field, value)] = &defaults[..] else {
            panic!("{defaults:?}")
        };
        assert_eq!(
            (field.identifier.as_str(), value),
            ("decimals", &Value::from(6u8))
        );

        // What the crate that builds instructions does with them. The codec
        // has the field `omitted`, so a value given for it changes nothing.
        let codec =
            get_node_codec_with_defaults(resolver.path(), resolver.linkables(), &defaults).unwrap();
        let given = ("decimals".to_string(), Value::from(9u8));
        assert_eq!(codec.encode(&Value::struct_from([given])).unwrap(), [6]);

        // Bytes that are not the account's are an error.
        let resolver = resolver.account_data(key(2), vec![1, 2]);
        assert!(resolver.resolve_defaults().is_err());
    });
}

#[test]
fn a_bump_is_that_of_the_derived_address() {
    let node = json!({
        "accounts": [
            account("owner", Json::Null),
            account("vault", pda(vec![(public_key(), account_value("owner"))])),
        ],
        "data": structure(vec![field("bump", integer("u8"), injected("bump"))]),
        "provides": [
            provided("bump", json!({ "kind": "accountBumpValueNode", "identifier": "vault" })),
            provided("not", json!({ "kind": "accountBumpValueNode", "identifier": "owner" })),
        ],
    });
    with_resolver(json!({}), node, |resolver| {
        let resolver = resolver.account("owner", key(1));
        let program = PROGRAM.parse().unwrap();
        let (vault, bump) = Pubkey::find_program_address(&[key(1).as_ref()], &program);
        let found = |resolver: Resolver| resolver.resolve_defaults().map(|all| all[0].1.clone());
        assert_eq!(found(resolver.clone()).unwrap(), Value::from(bump));
        assert_eq!(
            found(resolver.clone().account("vault", vault)).unwrap(),
            Value::from(bump)
        );
        // The bump of another address would be signed for this one.
        no_pda(
            found(resolver.account("vault", key(2))),
            "not the one its seeds give",
        );
    });
}

/// An optional account that nobody mentions may be a mistake, so it is not left
/// out in silence.
#[test]
fn an_optional_account_is_left_out_only_when_asked() {
    for (strategy, expected) in [
        (Json::Null, Some(PROGRAM.parse().unwrap())),
        (json!("programId"), Some(PROGRAM.parse().unwrap())),
        (json!("omitted"), None),
    ] {
        let mut node = json!({ "accounts": [optional(account("a", Json::Null))] });
        if !strategy.is_null() {
            node["optionalAccountStrategy"] = strategy;
        }
        with_resolver(json!({}), node, move |resolver| {
            let error = resolver.resolve_account("a").unwrap_err();
            assert!(matches!(error, DynamicError::AccountMissing(_)), "{error}");
            let resolver = resolver.left_out("a");
            assert_eq!(resolver.resolve_account("a").unwrap(), expected);
        });
    }
}

/// An option that holds nothing is not there, wherever that comes from.
#[test]
fn a_condition_on_an_option_asks_whether_it_holds_something() {
    let option = json!({
        "kind": "optionTypeNode", "item": integer("u8"), "prefix": integer("u8"),
    });
    let program_id = json!({ "kind": "programIdValueNode" });
    let node = json!({
        "accounts": [optional(account("a", json!({
            "kind": "conditionalValueNode", "condition": data_value("x"), "ifTrue": program_id,
        })))],
        "data": structure(vec![field("x", option, json!({ "kind": "noneValueNode" }))]),
        "optionalAccountStrategy": "omitted",
    });
    with_resolver(json!({}), node, |resolver| {
        let with = |value: Value| Value::struct_from([("x".to_string(), value)]);
        let found = |resolver: Resolver| resolver.resolve_account("a").unwrap().is_some();
        assert!(!found(resolver.clone()));
        assert!(!found(resolver.clone().data(with(Value::Option(None)))));
        assert!(found(resolver.data(with(Value::from(0u8)))));
    });
}
