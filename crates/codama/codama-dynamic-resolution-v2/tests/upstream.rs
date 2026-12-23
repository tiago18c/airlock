//! Every call upstream's own tests make, with what upstream finds.
//!
//! `fixtures/upstream-cases.json` was recorded by running the tests of
//! `packages/dynamic-address-resolution` at the commit the README names. The
//! accounts they fetch are in `accountsData`, by address.

#[path = "../../codama-dynamic-codecs-v2/tests/plain/mod.rs"]
mod plain;

use codama_dynamic_codecs_v2::{get_node_codec_with_defaults, Linkables, Value};
use codama_dynamic_core::{get_linkables_from_node, DynamicResult, NodePath};
use codama_dynamic_resolution_v2::{resolve_standalone_pda, Pubkey, Resolver};
use codama_nodes::{InstructionNode, RootNode};
use plain::{from_json, to_json};
use serde_json::{json, Value as Json};
use std::rc::Rc;

/// The path of the instruction or the PDA at `at`, which is that path in text.
fn path_at<'a>(root: &'a RootNode, at: &str) -> NodePath<'a> {
    fn instructions<'a>(around: &NodePath<'a>, nodes: &'a [InstructionNode]) -> Vec<NodePath<'a>> {
        let paths = nodes.iter().flat_map(|node| {
            let path = around.child(node);
            let mut paths = instructions(&path, &node.sub_instructions);
            paths.push(path);
            paths
        });
        paths.collect()
    }
    let programs = std::iter::once(&root.program).chain(&root.additional_programs);
    let mut paths = programs.flat_map(|program| {
        let path = NodePath::from(vec![root.into(), program.into()]);
        let mut paths = instructions(&path, &program.instructions);
        paths.extend(program.pdas.iter().map(|node| path.child(node)));
        paths
    });
    paths.find(|path| path.to_string() == at).unwrap()
}

fn resolver<'a>(path: &NodePath<'a>, linkables: &Linkables<'a>, case: &Json) -> Resolver<'a> {
    let mut resolver = Resolver::new(path, linkables).unwrap();
    for (name, address) in case["accounts"].as_object().into_iter().flatten() {
        resolver = match address.as_str() {
            Some(address) => resolver.account(name, address.parse().unwrap()),
            None => resolver.left_out(name),
        };
    }
    for (address, data) in case["accountsData"].as_object().into_iter().flatten() {
        let data = hex::decode(data.as_str().unwrap()).unwrap();
        resolver = resolver.account_data(address.parse().unwrap(), data);
    }
    match case.get("data").and_then(from_json) {
        Some(data) => resolver.data(data),
        None => resolver,
    }
}

/// What this crate finds, in the shape of what was recorded.
fn found(case: &Json) -> DynamicResult<Json> {
    let root: RootNode = serde_json::from_value(case["root"].clone()).unwrap();
    let linkables = Rc::new(get_linkables_from_node(&root));
    let path = path_at(&root, case["at"].as_str().unwrap());
    Ok(match case["call"].as_str().unwrap() {
        "account" => {
            let resolver = resolver(&path, &linkables, case);
            let address = resolver.resolve_account(case["account"].as_str().unwrap())?;
            json!({ "address": address.map(|address| address.to_string()) })
        }
        "defaults" => {
            let resolver = resolver(&path, &linkables, case);
            // The larger cases have what the data comes to. A default that
            // cannot be worked out may be an error here or in the codec.
            if case.get("bytes").is_some() {
                let data = case.get("data").and_then(from_json);
                let data = data.unwrap_or_else(|| Value::struct_from([]));
                let bytes = resolver.resolve_defaults().and_then(|defaults| {
                    get_node_codec_with_defaults(&path, &linkables, &defaults)?.encode(&data)
                });
                return Ok(json!({ "bytes": bytes.ok().map(hex::encode) }));
            }
            let defaults = resolver.resolve_defaults()?;
            let named = defaults
                .iter()
                .map(|(field, value)| json!([field.identifier, to_json(value)]));
            json!({ "defaults": named.collect::<Vec<_>>() })
        }
        "pda" => {
            let program: Option<Pubkey> = case
                .get("program")
                .map(|program| program.as_str().unwrap().parse().unwrap());
            let seeds = case["seeds"].as_object().unwrap().iter();
            let seeds = seeds
                .filter_map(|(name, value)| Some((name.clone(), from_json(value)?)))
                .collect();
            let (address, bump) =
                resolve_standalone_pda(&path, &linkables, program.as_ref(), &seeds)?;
            json!({ "address": address.to_string(), "bump": bump })
        }
        "reads" => {
            json!({ "reads": resolver(&path, &linkables, case).reads_account_data()? })
        }
        other => panic!("{other}"),
    })
}

fn differs(case: &Json) -> Option<String> {
    let results = ["error", "address", "bump", "defaults", "bytes", "reads"];
    let mut expected = case.clone();
    let fields = expected.as_object_mut().unwrap();
    fields.retain(|name, _| results.contains(&name.as_str()));
    if fields.contains_key("bytes") {
        fields.remove("defaults");
    }
    let (found, why) = match found(case) {
        Ok(found) => (found, String::new()),
        Err(error) => (json!({ "error": 1 }), error.to_string()),
    };
    (found != expected).then(|| {
        format!(
            "{}: {found} ({why}), not {expected} {}",
            case["name"], case["why"]
        )
    })
}

#[test]
fn finds_what_upstream_does() {
    let cases: Vec<Json> =
        serde_json::from_str(include_str!("fixtures/upstream-cases.json")).unwrap();
    assert!(cases.len() > 110, "only {} cases", cases.len());
    let wrong: Vec<_> = cases.iter().filter_map(differs).collect();
    assert!(
        wrong.is_empty(),
        "{} cases:\n{}",
        wrong.len(),
        wrong.join("\n")
    );
}

/// For a file of more cases, one a line:
/// `RESOLUTION_CASES=file cargo test -- --ignored`.
#[test]
#[ignore = "reads the file RESOLUTION_CASES names"]
fn finds_what_upstream_does_in_a_file() {
    let file = std::fs::read_to_string(std::env::var("RESOLUTION_CASES").unwrap()).unwrap();
    let mut wrong = 0;
    for line in file.lines() {
        if let Some(difference) = differs(&serde_json::from_str(line).unwrap()) {
            wrong += 1;
            println!("{difference}");
        }
    }
    println!("{} cases, {wrong} differences", file.lines().count());
}
