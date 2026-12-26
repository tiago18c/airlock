//! The IDLs that ship, upgraded: this crate identifies and reads with them what
//! `codama-dynamic-parsers` does with the files as they are, and names the same
//! accounts.

use codama_dynamic_core::{DynamicResult, NodePath};
use codama_dynamic_parsers as v1;
use codama_dynamic_parsers_v2::{
    AccountMeta, DataFilter, Instruction, ParsableKind, ParsedData, Parser, Pubkey,
};
use codama_nodes::{InstructionNode, IsSigner, NodeRef, OptionalAccountStrategy, RootNode};
use codama_nodes_v1::{HasKind, RootNode as RootNodeV1};
use std::path::Path;

/// How many inputs each node is read from.
const INPUTS: usize = 3;

struct Random(u64);

impl Random {
    fn below(&mut self, below: u64) -> u64 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        (self.0 >> 11) % below
    }

    /// Bytes that `filters` let through, mostly zeros after them.
    fn bytes(&mut self, filters: &[DataFilter]) -> Vec<u8> {
        let length = [12, 80, 400, 3_000][self.below(4) as usize];
        let mut bytes: Vec<u8> = (0..length)
            .map(|_| match self.below(4) {
                0 => self.below(3) as u8,
                _ => 0,
            })
            .collect();
        for filter in filters {
            if let DataFilter::DataSize(size) = filter {
                bytes.resize(*size as usize, 0);
            }
        }
        for filter in filters {
            if let DataFilter::Memcmp { offset, bytes: at } = filter {
                let start = *offset as usize;
                if bytes.len() < start + at.len() {
                    bytes.resize(start + at.len(), 0);
                }
                bytes[start..start + at.len()].copy_from_slice(at);
            }
        }
        bytes
    }
}

#[derive(Default, Debug)]
struct Found {
    identified: usize,
    unidentified: usize,
    read: usize,
    wrong_constants: usize,
    instructions: usize,
    /// Instructions with optional accounts, of an IDL that does not say how one
    /// is left out: the 1.x crate takes them to be `omitted`.
    no_strategy: Vec<String>,
    different: Vec<String>,
}

fn name_of(path: &NodePath) -> String {
    path.to_string().rsplit(']').next().unwrap().to_string()
}

fn name_of_v1(path: &[std::sync::Arc<codama_nodes_v1::Node>]) -> String {
    use codama_nodes_v1::Node;
    match &**path.last().unwrap() {
        Node::Account(node) => node.name.to_string(),
        Node::Event(node) => node.name.to_string(),
        Node::Instruction(node) => node.name.to_string(),
        other => panic!("{}", other.kind()),
    }
}

/// Names and unread bytes: that the values are the same is for the tests of the
/// codecs to say.
fn compare(
    what: &str,
    old: Result<Option<v1::ParsedData>, impl std::fmt::Debug>,
    new: DynamicResult<Option<ParsedData>>,
    found: &mut Found,
) {
    match (old, new) {
        (Ok(None), Ok(None)) => found.unidentified += 1,
        (Err(_), Err(_)) => found.identified += 1,
        (Ok(Some(old)), Ok(Some(new)))
            if name_of_v1(&old.path) == name_of(&new.path) && old.unread == new.unread =>
        {
            found.identified += 1;
            found.read += 1;
        }
        // The old crate reads past a hidden constant without a look at it.
        (Ok(Some(_)), Err(error)) if error.to_string().contains("not the constant") => {
            found.wrong_constants += 1;
        }
        (old, new) => {
            let old = old.map(|old| old.map(|old| (name_of_v1(&old.path), old.unread)));
            let new = new.map(|new| new.map(|new| (name_of(&new.path), new.unread)));
            found.different.push(format!("{what}: {old:?} {new:?}"));
        }
    }
}

/// The accounts `node` asks for, with or without its optional ones.
fn metas(node: &InstructionNode, optional: bool) -> Vec<AccountMeta> {
    let accounts = node.accounts.iter().enumerate();
    accounts
        .filter(|(_, account)| optional || account.is_optional != Some(true))
        .map(|(index, account)| AccountMeta {
            pubkey: Pubkey::new_from_array([index as u8 + 1; 32]),
            is_signer: account.is_signer == IsSigner::True,
            is_writable: account.is_writable,
        })
        .collect()
}

fn compare_accounts(
    what: &str,
    old: &RootNodeV1,
    parser: &Parser,
    node: &InstructionNode,
    data: &[u8],
    found: &mut Found,
) {
    let has_optional = node.accounts.iter().any(|a| a.is_optional == Some(true));
    if has_optional && node.optional_account_strategy.is_none() {
        found.no_strategy.push(what.to_string());
    }
    let omits = node.optional_account_strategy == Some(OptionalAccountStrategy::Omitted);
    for optional in [true, false] {
        // Only `omitted` lets an instruction pass fewer.
        if !optional && !(has_optional && omits) {
            continue;
        }
        let instruction = Instruction {
            program_id: parser.root().program.public_key.parse().unwrap(),
            accounts: metas(node, optional),
            data: data.to_vec(),
        };
        let old = v1::parse_instruction(old, &instruction);
        let new = parser.parse_instruction(&instruction);
        let (Ok(Some(old)), Ok(Some(new))) = (old, new) else {
            continue;
        };
        found.instructions += 1;
        let before: Vec<_> = old
            .accounts
            .iter()
            .map(|account| (account.name.as_str(), &account.meta))
            .collect();
        let after: Vec<_> = new.named_accounts().collect();
        if before == after && new.remaining_accounts().eq(&old.remaining_accounts) {
            continue;
        }
        found
            .different
            .push(format!("{what}: names {before:?} {after:?}"));
    }
}

fn compare_file(json: &str, random: &mut Random, found: &mut Found) {
    let old: RootNodeV1 = serde_json::from_str(json).unwrap();
    let new = codama_upgrade::upgrade_from_json(json).unwrap();
    let new: RootNode = serde_json::from_str(&new.to_string()).unwrap();
    let parser = Parser::new(&new);
    // The old crate looks in the main program only.
    let program = &new.program;
    let address: Pubkey = program.public_key.parse().unwrap();
    let nodes = (program.accounts.iter())
        .map(|node| (ParsableKind::Account, NodeRef::from(node)))
        .chain((program.events.iter()).map(|node| (ParsableKind::Event, NodeRef::from(node))))
        .chain(
            (program.instructions.iter())
                .map(|node| (ParsableKind::Instruction, NodeRef::from(node))),
        );
    for (kind, node) in nodes {
        let path = NodePath::from(vec![NodeRef::from(&new), program.into(), node]);
        let what = path.to_string();
        let filters = match parser.filters(&path) {
            Ok(filters) => filters,
            Err(error) => {
                found.different.push(format!("{what}: {error}"));
                continue;
            }
        };
        for _ in 0..INPUTS {
            let bytes = random.bytes(&filters);
            assert!(parser.matches(&path, &bytes).unwrap(), "{what}");
            let old_kind = match kind {
                ParsableKind::Account => v1::ParsableKind::Account,
                ParsableKind::Event => v1::ParsableKind::Event,
                ParsableKind::Instruction => v1::ParsableKind::Instruction,
            };
            compare(
                &what,
                v1::parse_data(&old, &bytes, &[old_kind]),
                parser.parse(&bytes, &[kind], Some(&address)),
                found,
            );
            if let NodeRef::Instruction(node) = node {
                compare_accounts(&what, &old, &parser, node, &bytes, found);
            }
        }
    }
}

#[test]
fn an_upgraded_idl_identifies_and_names_as_before() {
    let repository = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../..");
    let mut files = Vec::new();
    for folder in ["resources/idls", "crates/wallet-core/idls"] {
        for entry in std::fs::read_dir(repository.join(folder)).unwrap() {
            let path = entry.unwrap().path();
            if path
                .extension()
                .is_some_and(|extension| extension == "json")
            {
                let size = path.metadata().unwrap().len();
                files.push((size, path));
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
                all.identified += found.identified;
                all.unidentified += found.unidentified;
                all.read += found.read;
                all.wrong_constants += found.wrong_constants;
                all.instructions += found.instructions;
                all.no_strategy.extend(found.no_strategy);
                all.different.extend(found.different);
            });
        }
    });
    let mut all = all.into_inner().unwrap();
    for list in [&mut all.no_strategy, &mut all.different] {
        list.sort();
        list.dedup();
    }
    eprintln!(
        "{} identified, {} not, {} read, {} wrong constants, {} instructions",
        all.identified, all.unidentified, all.read, all.wrong_constants, all.instructions
    );
    let first = &all.different[..all.different.len().min(40)];
    assert!(
        first.is_empty(),
        "{} differences:\n{}",
        all.different.len(),
        first.join("\n")
    );
    assert!(all.read > 10_000, "only {} values read", all.read);
    assert!(all.instructions > 7_000, "only {}", all.instructions);
    // With every account there, as above, they are named alike. With one left
    // out, these are read by spec 2.0's default, which is `programId`.
    assert_eq!(all.no_strategy.len(), 5, "{:#?}", all.no_strategy);
    assert!(all
        .no_strategy
        .iter()
        .all(|name| name.starts_with("[programNode]eternal.")));
}
