//! What an IDL written to do harm gets. Each runs on a stack the size of a main
//! thread's on Windows, where the window explains a transaction.

use codama_dynamic_core::{DynamicError, DynamicResult};
use codama_dynamic_parsers_v2::{
    AccountIdentity, AccountMeta, DataFilter, Instruction, ParsableKind, Parser, Pubkey,
};
use codama_nodes::RootNode;
use serde_json::{json, Value as Json};
use std::time::{Duration, Instant};

/// Far more than any of these takes, in a debug build on a busy machine.
const LONG: Duration = Duration::from_secs(20);
const PROGRAM: &str = "TokenkegQfeZyiNwAJbNbGKPFXCWuBvf9Ss623VQ5DA";

/// Runs `check` with the IDL of a program that has these.
fn with_parser(program: Json, check: impl FnOnce(&Parser) + Send + 'static) {
    let mut root = json!({
        "kind": "rootNode", "standard": "codama", "version": "2.0.0",
        "program": {
            "kind": "programNode", "identifier": "p", "publicKey": PROGRAM, "version": "1.0.0",
        },
    });
    let all = root["program"].as_object_mut().unwrap();
    all.extend(program.as_object().unwrap().clone());
    let root = root.to_string();
    std::thread::Builder::new()
        .stack_size(1024 * 1024)
        .spawn(move || {
            let root: RootNode = serde_json::from_str(&root).unwrap();
            let parser = Parser::new(&root);
            let start = Instant::now();
            check(&parser);
            assert!(start.elapsed() < LONG, "took {:?}", start.elapsed());
        })
        .unwrap()
        .join()
        .unwrap();
}

fn integer(format: &str) -> Json {
    json!({ "kind": "integerTypeNode", "format": format, "endian": "le" })
}

fn number(value: &str) -> Json {
    json!({ "kind": "integerValueNode", "value": value })
}

fn link(name: &str) -> Json {
    json!({ "kind": "definedTypeLinkNode", "identifier": name })
}

fn defined(name: &str, ty: Json) -> Json {
    json!({ "kind": "definedTypeNode", "identifier": name, "type": ty })
}

fn field(name: &str, ty: Json) -> Json {
    json!({ "kind": "structFieldTypeNode", "identifier": name, "type": ty })
}

fn structure(fields: Vec<Json>) -> Json {
    json!({ "kind": "structTypeNode", "fields": fields })
}

fn at_field(path: &str) -> Json {
    json!({ "kind": "fieldDiscriminatorNode", "path": path, "offset": 0 })
}

fn constant(ty: Json, value: Json) -> Json {
    json!({
        "kind": "constantDiscriminatorNode", "offset": 0,
        "constant": { "kind": "constantValueNode", "type": ty, "value": value },
    })
}

fn instruction(name: String, data: Json, discriminators: Vec<Json>) -> Json {
    json!({
        "kind": "instructionNode", "identifier": name,
        "data": data, "discriminators": discriminators,
    })
}

fn identified(parser: &Parser, bytes: &[u8]) -> DynamicResult<Option<String>> {
    let path = parser.identify(bytes, &[ParsableKind::Instruction], None)?;
    Ok(path.map(|path| path.to_string()))
}

#[track_caller]
fn too_much<T: std::fmt::Debug>(result: DynamicResult<T>) {
    let error = result.expect_err("it takes too much work");
    assert!(matches!(error, DynamicError::TooMuchWork), "{error}");
}

/// What is refused below is far from what programs have.
#[test]
fn a_large_program_is_searched_to_its_end() {
    let bytes = |index: usize| {
        let tag = (index as u64).wrapping_mul(0x9e37_79b9_7f4a_7c15);
        tag.to_le_bytes()
    };
    let instructions: Vec<_> = (0..4_000)
        .map(|index| {
            let hex = hex::encode(bytes(index));
            let mut tag = field(
                "discriminator",
                json!({
                    "kind": "bytesTypeNode",
                    "transforms": [{ "kind": "fixedSizeTransformNode", "size": 8 }],
                }),
            );
            tag["defaultValue"] =
                json!({ "kind": "bytesValueNode", "data": hex, "encoding": "base16" });
            let data = structure(vec![tag, field("amount", integer("u64"))]);
            instruction(format!("i{index}"), data, vec![at_field("discriminator")])
        })
        .collect();
    with_parser(json!({ "instructions": instructions }), move |parser| {
        let found = identified(parser, &bytes(3_999)).unwrap();
        assert_eq!(found.unwrap(), "[programNode]p.[instructionNode]i3999");
        assert_eq!(identified(parser, &[1; 8]).unwrap(), None);
    });
}

/// Every one of many discriminators looks through every field of one struct.
#[test]
fn many_discriminators_on_many_fields_end() {
    let mut fields: Vec<_> = (0..20_000)
        .map(|index| field(&format!("f{index}"), integer("u8")))
        .collect();
    fields.last_mut().unwrap()["defaultValue"] = number("7");
    let instructions: Vec<_> = (0..20_000)
        .map(|index| instruction(format!("i{index}"), link("t"), vec![at_field("f19999")]))
        .collect();
    let program = json!({
        "definedTypes": [defined("t", structure(fields))], "instructions": instructions,
    });
    with_parser(program, |parser| {
        too_much(identified(parser, &[1]));
        // One that comes before that is found.
        assert!(identified(parser, &[7]).unwrap().is_some());
    });
}

/// Each constant is as large as a type may be, and there are many of them.
#[test]
fn many_large_constants_end() {
    let items: Vec<_> = (0..8_000).map(|_| integer("u8")).collect();
    let values: Vec<_> = (0..8_000).map(|_| number("1")).collect();
    let tuple = json!({ "kind": "tupleTypeNode", "items": items });
    let value = json!({ "kind": "tupleValueNode", "items": values });
    let mut constants = field("c", link("t"));
    constants["defaultValue"] = value;
    let types = vec![
        defined("t", tuple),
        defined("s", structure(vec![constants])),
    ];
    let instructions: Vec<_> = (0..20_000)
        .map(|index| instruction(format!("i{index}"), link("s"), vec![at_field("c")]))
        .collect();
    let program = json!({ "definedTypes": types, "instructions": instructions });
    with_parser(program, |parser| too_much(identified(parser, &[0; 8_000])));
}

/// Every one of many discriminators looks for its value among many.
#[test]
fn many_injected_discriminators_end() {
    let provides: Vec<_> = (0..20_000)
        .map(|index| {
            json!({ "kind": "providedNode", "identifier": format!("k{index}"), "node": number("1") })
        })
        .collect();
    let injected = json!({ "kind": "injectedValueNode", "key": "k19999" });
    let discriminators = (0..20_000)
        .map(|_| constant(integer("u8"), injected.clone()))
        .collect();
    let mut node = instruction("i".into(), structure(vec![]), discriminators);
    node["provides"] = json!(provides);
    with_parser(json!({ "instructions": [node] }), |parser| {
        too_much(identified(parser, &[1]));
        assert_eq!(identified(parser, &[2]).unwrap(), None);
    });
}

#[test]
fn a_discriminator_in_a_type_without_end_is_an_error() {
    let types = vec![
        defined("a", link("b")),
        defined("b", link("a")),
        defined("s", structure(vec![field("next", link("s"))])),
    ];
    for (data, path) in [
        (link("a"), "x".to_string()),
        (link("s"), "next.x".to_string()),
        (link("s"), vec!["next"; 5_000].join(".")),
        (link("s"), vec!["next"; 60].join(".")),
    ] {
        let program = json!({
            "definedTypes": types.clone(),
            "instructions": [instruction("i".into(), data, vec![at_field(&path)])],
        });
        with_parser(program, |parser| {
            identified(parser, &[1]).unwrap_err();
        });
    }
    let program = json!({
        "definedTypes": types,
        "instructions": [
            instruction("i".into(), link("s"), vec![constant(link("s"), number("1"))]),
        ],
    });
    with_parser(program, |parser| {
        identified(parser, &[1]).unwrap_err();
    });
}

#[test]
fn an_offset_past_the_end_matches_nothing() {
    for offset in [2, 1 << 40, u64::MAX] {
        let mut discriminator = constant(integer("u8"), number("1"));
        discriminator["offset"] = json!(offset);
        let node = instruction("i".into(), structure(vec![]), vec![discriminator]);
        with_parser(json!({ "instructions": [node] }), |parser| {
            assert_eq!(identified(parser, &[1, 1]).unwrap(), None);
        });
    }
    let nothing = DataFilter::Memcmp {
        offset: u64::MAX,
        bytes: vec![],
    };
    assert!(nothing.matches(&[]));
}

fn accounts(count: usize) -> Json {
    let accounts: Vec<_> = (0..count)
        .map(|index| {
            json!({
                "kind": "instructionAccountNode", "identifier": format!("a{index}"),
                "isWritable": false, "isSigner": false, "isOptional": true,
            })
        })
        .collect();
    let groups: Vec<_> = (0..count)
        .map(|index| {
            json!({
                "kind": "instructionRemainingAccountsNode", "identifier": format!("g{index}"),
                "isSigner": true,
            })
        })
        .collect();
    json!({ "instructions": [{
        "kind": "instructionNode", "identifier": "i", "optionalAccountStrategy": "omitted",
        "accounts": accounts, "remainingAccounts": groups,
    }]})
}

#[test]
fn many_accounts_are_placed_up_to_a_limit() {
    let passing = |accounts: usize| Instruction {
        program_id: PROGRAM.parse().unwrap(),
        accounts: vec![AccountMeta::new_readonly(Pubkey::new_from_array([7; 32]), false); accounts],
        data: vec![],
    };
    with_parser(accounts(4_000), move |parser| {
        let parsed = parser.parse_instruction(&passing(256)).unwrap().unwrap();
        assert_eq!(parsed.unidentified_accounts().count(), 256);
    });
    with_parser(accounts(20_000), move |parser| {
        too_much(parser.parse_instruction(&passing(256)));
        let parsed = parser.parse_instruction(&passing(0)).unwrap().unwrap();
        assert!(parsed.accounts.is_empty());
    });
}

/// The address of the program in the place of an optional account is no
/// account, and whoever shows the instruction can still say it was there.
#[test]
fn an_account_left_out_keeps_its_place() {
    let program = json!({ "instructions": [{
        "kind": "instructionNode", "identifier": "i",
        "accounts": [{
            "kind": "instructionAccountNode", "identifier": "referrer",
            "isWritable": true, "isSigner": false, "isOptional": true,
        }],
    }]});
    with_parser(program, |parser| {
        let program_id: Pubkey = PROGRAM.parse().unwrap();
        let instruction = Instruction {
            program_id,
            accounts: vec![AccountMeta::new_readonly(program_id, false)],
            data: vec![],
        };
        let parsed = parser.parse_instruction(&instruction).unwrap().unwrap();
        assert_eq!(parsed.named_accounts().count(), 0);
        assert!(matches!(
            parsed.accounts[0].identity,
            AccountIdentity::LeftOut(node) if node.identifier.as_str() == "referrer"
        ));
    });
}
