//! The IDLs that ship, upgraded: this crate finds with them the addresses that
//! `codama-dynamic-resolution` does with the files as they are.

use codama_dynamic_codecs as codecs_v1;
use codama_dynamic_codecs_v2::{get_node_codec, Linkables, Value};
use codama_dynamic_core::{get_linkables_from_node, NodePath};
use codama_dynamic_resolution as v1;
use codama_dynamic_resolution_v2::{resolve_standalone_pda, Pubkey, Resolver};
use codama_nodes::{
    InstructionInputValueNode, InstructionNode, NodeRef, PdaSeedNode, RootNode, TypeNode,
};
use codama_nodes_v1 as nodes_v1;
use std::collections::{BTreeSet, HashMap};
use std::path::Path;
use std::rc::Rc;

struct Random(u64);

impl Random {
    fn below(&mut self, below: u64) -> u64 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        (self.0 >> 11) % below
    }

    fn address(&mut self) -> Pubkey {
        Pubkey::new_from_array(std::array::from_fn(|_| self.below(256) as u8))
    }

    /// Small numbers, so that a text or a list among them is short.
    fn bytes(&mut self) -> Vec<u8> {
        (0..200).map(|_| self.below(4) as u8).collect()
    }
}

#[derive(Default)]
struct Found {
    /// Addresses found alike, and those of them that a default gives.
    addresses: usize,
    defaults: usize,
    /// Failed alike.
    errors: usize,
    pdas: usize,
    no_strategy: BTreeSet<String>,
    different: Vec<String>,
}

/// The value `bytes` are to each crate, when both read them.
fn values<'a>(
    old: &nodes_v1::TypeNode,
    new: &NodePath<'a>,
    linkables: &Linkables<'a>,
    bytes: &[u8],
) -> Option<(codecs_v1::Value, Value)> {
    let old = codecs_v1::get_type_codec(old).ok()?.decode(&mut &*bytes);
    let new = get_node_codec(new, linkables).ok()?.decode(bytes);
    Some((old.ok()?, new.ok()?))
}

fn compare_accounts<'a>(
    old: (&nodes_v1::RootNode, &nodes_v1::InstructionNode),
    path: &NodePath<'a>,
    node: &'a InstructionNode,
    linkables: &Linkables<'a>,
    random: &mut Random,
    found: &mut Found,
) {
    let mut before = v1::AddressResolver::new(old.0, old.1);
    let mut after = Resolver::new(path, linkables).unwrap();
    let mut left_out = false;
    for account in &node.accounts {
        let name = account.identifier.as_str();
        let is_given = match &*account.default_value {
            None => true,
            Some(default) => matches!(
                default,
                InstructionInputValueNode::PayerValue(_)
                    | InstructionInputValueNode::IdentityValue(_)
            ),
        };
        if account.is_optional == Some(true) && (is_given || random.below(2) == 0) {
            if random.below(2) == 0 {
                // The old crate leaves one out by itself, unless it has a default.
                if is_given {
                    after = after.left_out(name);
                    left_out = true;
                }
                continue;
            }
        } else if !is_given {
            continue;
        }
        let address = random.address();
        before = before.account(name, address);
        after = after.account(name, address);
    }
    if let Some(data) = node.data.as_ref() {
        let data_path = path.child(data);
        let TypeNode::Struct(data) = data else {
            panic!("{path}: its data is not a struct")
        };
        let mut fields = Vec::new();
        for (argument, field) in old.1.arguments.iter().zip(&data.fields) {
            let bytes = random.bytes();
            let ty = data_path.child(field);
            let Some((old, new)) = values(&argument.r#type, &ty, linkables, &bytes) else {
                continue;
            };
            before = before.argument(argument.name.to_string(), old);
            fields.push((field.identifier.to_string(), new));
        }
        after = after.data(Value::struct_from(fields));
    }
    if left_out && node.optional_account_strategy.is_none() {
        found.no_strategy.insert(path.to_string());
        return;
    }
    for account in &node.accounts {
        let name = account.identifier.as_str();
        match (before.resolve_account(name), after.resolve_account(name)) {
            (Ok(old), Ok(new)) if old == new => {
                found.addresses += 1;
                found.defaults += usize::from(account.default_value.is_some());
            }
            (Err(_), Err(_)) => found.errors += 1,
            (old, new) => found
                .different
                .push(format!("{path} {name}: {old:?} {new:?}")),
        }
    }
}

fn compare_file(json: &str, random: &mut Random, found: &mut Found) {
    let old: nodes_v1::RootNode = serde_json::from_str(json).unwrap();
    let new = codama_upgrade::upgrade_from_json(json).unwrap();
    let new: RootNode = serde_json::from_str(&new.to_string()).unwrap();
    let linkables: Linkables = Rc::new(get_linkables_from_node(&new));
    let program = NodePath::from(vec![NodeRef::from(&new), (&new.program).into()]);

    let instructions = (old.program.instructions.iter()).zip(&new.program.instructions);
    for (before, node) in instructions {
        let path = program.child(node);
        for _ in 0..4 {
            compare_accounts((&old, before), &path, node, &linkables, random, found);
        }
    }

    for (before, node) in old.program.pdas.iter().zip(&new.program.pdas) {
        let path = program.child(node);
        let (mut old_seeds, mut seeds) = (HashMap::new(), HashMap::new());
        for (before, seed) in before.seeds.iter().zip(&node.seeds) {
            let nodes_v1::PdaSeedNode::Variable(before) = before else {
                continue;
            };
            let PdaSeedNode::Variable(variable) = seed else {
                panic!("{path}: its seeds are not alike")
            };
            let ty = path.child(seed).child(&*variable.r#type);
            if let Some((old, new)) = values(&before.r#type, &ty, &linkables, &random.bytes()) {
                old_seeds.insert(before.name.to_string(), old);
                seeds.insert(variable.identifier.to_string(), new);
            }
        }
        let before = v1::resolve_standalone_pda(&old, before, &old_seeds);
        match (
            before,
            resolve_standalone_pda(&path, &linkables, None, &seeds),
        ) {
            (Ok(old), Ok(new)) if old == new => found.pdas += 1,
            (Err(_), Err(_)) => found.errors += 1,
            (old, new) => found.different.push(format!("{path}: {old:?} {new:?}")),
        }
    }
}

#[test]
fn an_upgraded_idl_gives_the_same_addresses() {
    let repository = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../..");
    let mut files = Vec::new();
    for folder in ["resources/idls", "crates/wallet-core/idls"] {
        for entry in std::fs::read_dir(repository.join(folder)).unwrap() {
            let path = entry.unwrap().path();
            if path.extension().is_some_and(|kind| kind == "json") {
                files.push((path.metadata().unwrap().len(), path));
            }
        }
    }
    // The largest first, so that no thread is left with one at the end.
    files.sort();
    files.reverse();
    assert!(files.len() > 90, "only {} IDLs found", files.len());

    let next = std::sync::atomic::AtomicUsize::new(0);
    let threads = std::thread::available_parallelism().map_or(1, |n| n.get().min(8));
    let all = std::sync::Mutex::new(Found::default());
    std::thread::scope(|scope| {
        for _ in 0..threads {
            scope.spawn(|| loop {
                let index = next.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                let Some((_, file)) = files.get(index) else {
                    break;
                };
                let json = std::fs::read_to_string(file).unwrap();
                let mut found = Found::default();
                let mut random = Random(0x9e37_79b9_7f4a_7c15 ^ index as u64);
                compare_file(&json, &mut random, &mut found);
                let mut all = all.lock().unwrap();
                all.addresses += found.addresses;
                all.defaults += found.defaults;
                all.errors += found.errors;
                all.pdas += found.pdas;
                all.no_strategy.extend(found.no_strategy);
                all.different.extend(found.different);
            });
        }
    });
    let all = all.into_inner().unwrap();
    eprintln!(
        "{} addresses, {} of them defaults, {} PDAs, {} errors",
        all.addresses, all.defaults, all.pdas, all.errors
    );
    let first = &all.different[..all.different.len().min(40)];
    assert!(
        first.is_empty(),
        "{} differences:\n{}",
        all.different.len(),
        first.join("\n")
    );
    assert!(all.defaults > 18_000, "only {} defaults", all.defaults);
    assert!(all.pdas > 10, "only {} PDAs", all.pdas);
    // With an account left out, these follow spec 2.0's default, `programId`,
    // where the old crate takes them to be `omitted`.
    assert!(!all.no_strategy.is_empty());
    assert!(all
        .no_strategy
        .iter()
        .all(|name| name.starts_with("[programNode]eternal.")));
}
