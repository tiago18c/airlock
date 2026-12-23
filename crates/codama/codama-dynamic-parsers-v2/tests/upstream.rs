//! Every call upstream's own tests make, with what upstream finds.
//!
//! `fixtures/upstream-cases.json` was recorded by running the tests of
//! `packages/dynamic-parsers` at the commit the README names, less those that
//! give their own links or ask for bytes as text. Their short addresses, which
//! are not ones, were made into addresses. A role is 0 to 3: 1 more when the
//! account is written to and 2 more when it signs.

#[path = "../../codama-dynamic-codecs-v2/tests/plain/mod.rs"]
mod plain;

use codama_dynamic_codecs_v2::get_node_codec;
use codama_dynamic_core::NodePath;
use codama_dynamic_parsers_v2::{
    AccountMeta, Instruction, ParsableKind, ParsedInstruction, Parser, Pubkey,
};
use codama_nodes::{NodeRef, RootNode};
use plain::to_json;
use serde_json::{json, Value as Json};

fn address(json: &Json) -> Pubkey {
    json.as_str().unwrap().parse().unwrap()
}

fn kinds(json: &Json) -> Vec<ParsableKind> {
    let kinds = json.as_array().unwrap().iter();
    kinds
        .map(|kind| match kind.as_str().unwrap() {
            "accountNode" => ParsableKind::Account,
            "eventNode" => ParsableKind::Event,
            "instructionNode" => ParsableKind::Instruction,
            other => panic!("{other}"),
        })
        .collect()
}

fn meta((address, role): (Pubkey, u64)) -> AccountMeta {
    AccountMeta {
        pubkey: address,
        is_signer: role & 2 != 0,
        is_writable: role & 1 != 0,
    }
}

fn role(meta: &AccountMeta) -> u8 {
    u8::from(meta.is_writable) + 2 * u8::from(meta.is_signer)
}

fn accounts(parsed: &ParsedInstruction) -> [Json; 3] {
    let list = |metas: Vec<&AccountMeta>| {
        let metas = metas
            .into_iter()
            .map(|meta| json!([meta.pubkey.to_string(), role(meta)]));
        Json::Array(metas.collect())
    };
    let named = parsed
        .named_accounts()
        .map(|(name, meta)| json!([name, meta.pubkey.to_string(), role(meta)]));
    [
        Json::Array(named.collect()),
        list(parsed.remaining_accounts().collect()),
        list(parsed.unidentified_accounts().collect()),
    ]
}

/// The path of the account at `at`, which is that path in text.
fn account_at<'a>(root: &'a RootNode, at: &str) -> NodePath<'a> {
    std::iter::once(&root.program)
        .chain(&root.additional_programs)
        .flat_map(|program| {
            let accounts = program.accounts.iter();
            accounts.map(move |account| {
                NodePath::from(vec![root.into(), program.into(), NodeRef::from(account)])
            })
        })
        .find(|path| path.to_string() == at)
        .unwrap()
}

/// Whether the failure to read identified bytes is that of its codec, which
/// upstream throws, and not of the bytes, for which upstream gives nothing.
fn has_no_codec<'a>(parser: &Parser<'a>, path: &NodePath<'a>) -> bool {
    get_node_codec(path, parser.linkables()).is_err()
}

/// What this crate finds, in the shape of what was recorded. Where upstream
/// gives nothing for bytes it identifies and cannot read, there is an error
/// here, which `null` stands for.
fn found(case: &Json) -> Json {
    let root: RootNode = serde_json::from_value(case["root"].clone()).unwrap();
    let parser = Parser::new(&root);
    let bytes = hex::decode(case["bytes"].as_str().unwrap()).unwrap();
    let program = case.get("program").map(address);
    let nothing = json!({ "path": null, "value": null });
    let parsed = |path: &NodePath, value, unread| json!({ "path": path.to_string(), "value": to_json(value), "end": bytes.len() - unread });
    match case["call"].as_str().unwrap() {
        "identify" => match parser.identify(&bytes, &kinds(&case["kinds"]), program.as_ref()) {
            Ok(path) => json!({ "path": path.map(|path| path.to_string()) }),
            Err(_) => json!({ "error": 1 }),
        },
        "matches" => {
            let path = account_at(&root, case["at"].as_str().unwrap());
            let filters = parser.filters(&path);
            match parser.matches(&path, &bytes) {
                Ok(matches) => {
                    if let Ok(filters) = filters {
                        assert_eq!(matches, filters.iter().all(|filter| filter.matches(&bytes)));
                    }
                    json!({ "matches": matches })
                }
                Err(_) => json!({ "error": 1 }),
            }
        }
        "parse" => {
            let kinds = kinds(&case["kinds"]);
            match parser.parse(&bytes, &kinds, program.as_ref()) {
                Ok(Some(data)) => parsed(&data.path, &data.value, data.unread),
                Ok(None) => nothing,
                Err(_) => match parser.identify(&bytes, &kinds, program.as_ref()) {
                    Ok(Some(path)) if !has_no_codec(&parser, &path) => nothing,
                    _ => json!({ "error": 1 }),
                },
            }
        }
        "instruction" => {
            let metas = case["metas"].as_array().unwrap().iter();
            let instruction = Instruction {
                program_id: program.unwrap(),
                accounts: metas
                    .map(|entry| meta((address(&entry[0]), entry[1].as_u64().unwrap())))
                    .collect(),
                data: bytes.clone(),
            };
            let kinds = [ParsableKind::Instruction];
            match parser.parse_instruction(&instruction) {
                Ok(Some(found)) => {
                    assert_eq!(found.accounts.len(), instruction.accounts.len());
                    let mut json = parsed(&found.path, &found.value, found.unread);
                    let [named, remaining, unidentified] = accounts(&found);
                    json["accounts"] = named;
                    json["remaining"] = remaining;
                    json["unidentified"] = unidentified;
                    json
                }
                Ok(None) => nothing,
                Err(_) => match parser.identify(&bytes, &kinds, program.as_ref()) {
                    Ok(Some(path)) if !has_no_codec(&parser, &path) => nothing,
                    _ => json!({ "error": 1 }),
                },
            }
        }
        other => panic!("{other}"),
    }
}

fn differs(case: &Json) -> Option<String> {
    let mut expected = case.clone();
    let given = [
        "why", "name", "call", "root", "bytes", "kinds", "program", "metas", "at",
    ];
    expected
        .as_object_mut()
        .unwrap()
        .retain(|name, _| !given.contains(&name.as_str()));
    // An instruction without data has no value there, and no fields here.
    if expected["value"].get("$u").is_some() {
        expected["value"] = json!({});
    }
    let expected = match expected["value"].is_null() && expected.get("value").is_some() {
        true => json!({ "path": null, "value": null }),
        false => {
            expected
                .as_object_mut()
                .unwrap()
                .retain(|_, v| !v.is_null() || case["call"] == "identify");
            expected
        }
    };
    let found = found(case);
    (found != expected)
        .then(|| format!("{}: {found}, not {expected} {}", case["name"], case["why"]))
}

#[test]
fn finds_what_upstream_does() {
    let cases: Vec<Json> =
        serde_json::from_str(include_str!("fixtures/upstream-cases.json")).unwrap();
    assert!(cases.len() > 90, "only {} cases", cases.len());
    let wrong: Vec<_> = cases.iter().filter_map(differs).collect();
    assert!(
        wrong.is_empty(),
        "{} cases:\n{}",
        wrong.len(),
        wrong.join("\n")
    );
}

/// For a file of more cases, one a line: `PARSER_CASES=file cargo test -- --ignored`.
#[test]
#[ignore = "reads the file PARSER_CASES names"]
fn finds_what_upstream_does_in_a_file() {
    let file = std::fs::read_to_string(std::env::var("PARSER_CASES").unwrap()).unwrap();
    let mut wrong = 0;
    for line in file.lines() {
        if let Some(difference) = differs(&serde_json::from_str(line).unwrap()) {
            wrong += 1;
            println!("{difference}");
        }
    }
    println!("{} cases, {wrong} differences", file.lines().count());
}
