//! The IDLs that ship, upgraded: this crate reads and writes with them what
//! `codama-dynamic-codecs` does with the files as they are.

use codama_dynamic_codecs as v1;
use codama_dynamic_codecs_v2::{self as v2, NumberValue, Value};
use codama_dynamic_core::{get_linkables_from_node, NodePath};
use codama_nodes::{NodeRef, RootNode};
use codama_nodes_v1 as nodes_v1;
use codama_visitors_core_v1 as visitors_v1;
use std::path::Path;
use std::rc::Rc;

/// How many inputs each node is read from.
const INPUTS: usize = 8;

/// The value of `codama-dynamic-codecs` as this crate has it: a variant's data
/// was always a struct, and its name in Pascal case.
fn renewed(value: v1::Value) -> Value {
    let all = |items: Vec<v1::Value>| items.into_iter().map(renewed).collect();
    match value {
        v1::Value::Number(v1::NumberValue::Unsigned(n)) => Value::Number(NumberValue::Unsigned(n)),
        v1::Value::Number(v1::NumberValue::Signed(n)) => Value::Number(NumberValue::Signed(n)),
        v1::Value::Number(v1::NumberValue::Float(n)) => Value::Number(NumberValue::Float(n)),
        v1::Value::Bool(b) => Value::Bool(b),
        v1::Value::String(text) => Value::String(text),
        v1::Value::Bytes(bytes) => Value::Bytes(bytes),
        v1::Value::PublicKey(key) => Value::PublicKey(key),
        v1::Value::Array(items) => Value::Array(all(items)),
        v1::Value::Set(items) => Value::Set(all(items)),
        v1::Value::Tuple(items) => Value::Tuple(all(items)),
        v1::Value::Map(entries) => Value::Map(
            entries
                .into_iter()
                .map(|(key, value)| (renewed(key), renewed(value)))
                .collect(),
        ),
        v1::Value::Struct(fields) => {
            Value::struct_from(fields.into_iter().map(|(name, v)| (name, renewed(v))))
        }
        v1::Value::Enum { variant, fields } => {
            let mut variant = variant;
            variant[..1].make_ascii_lowercase();
            let data = match renewed(*fields) {
                Value::Struct(fields) if fields.is_empty() => None,
                Value::Struct(mut fields) if fields.keys().eq(["fields"]) => {
                    fields.swap_remove("fields")
                }
                data => Some(data),
            };
            let data = data.map(Box::new);
            Value::Enum { variant, data }
        }
        v1::Value::Option(value) => Value::Option(value.map(|value| Box::new(renewed(*value)))),
    }
}

/// Bytes that types can be read from: mostly small, for lengths, flags and
/// variants, with some that are anything.
struct Inputs(u64);

impl Inputs {
    fn random(&mut self, below: u64) -> u64 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        (self.0 >> 11) % below
    }

    fn next(&mut self) -> Vec<u8> {
        let length = [16, 200, 1_000, 12_000][self.random(4) as usize];
        let zeros = [0, 30, 70, 95][self.random(4) as usize];
        (0..length)
            .map(|_| match self.random(100) {
                n if n < zeros => 0,
                n if n % 2 == 0 => self.random(4) as u8,
                _ => self.random(256) as u8,
            })
            .collect()
    }
}

#[derive(Default)]
struct Found {
    codecs: usize,
    no_codecs: usize,
    read: usize,
    written: usize,
    wrong_constants: usize,
    different: Vec<String>,
}

fn compare(
    name: &str,
    old: visitors_v1::DynamicResult<Box<dyn v1::Codec>>,
    new: codama_dynamic_core::DynamicResult<v2::NodeCodec>,
    inputs: &mut Inputs,
    found: &mut Found,
) {
    let (old, new) = match (old, new) {
        (Ok(old), Ok(new)) => (old, new),
        (Err(_), Err(_)) => {
            found.no_codecs += 1;
            return;
        }
        (old, new) => {
            let (old, new) = (old.err(), new.err());
            found.different.push(format!("{name}: {old:?} {new:?}"));
            return;
        }
    };
    found.codecs += 1;
    for _ in 0..INPUTS {
        let mut bytes = inputs.next();
        // The old crate reads past a hidden constant without a look at it. What
        // it writes has the right one.
        let wrong_constant = new
            .decode(&bytes)
            .is_err_and(|error| error.to_string().contains("not the constant"));
        if wrong_constant {
            found.wrong_constants += 1;
            let value = old.decode(&mut bytes.as_slice());
            match value.and_then(|value| old.encode_to_vec(&value)) {
                Ok(right) => bytes = right,
                Err(_) => continue,
            }
        }
        let mut rest = bytes.as_slice();
        let before = old.decode(&mut rest);
        let after = new.read(&bytes, 0);
        let (before, after) = match (before, after) {
            (Err(_), Err(_)) => continue,
            (Ok(before), Ok((after, end))) => {
                // By what they print, as one NaN is not equal to another.
                let same = format!("{:?}", renewed(before.clone())) == format!("{after:?}");
                if !same || end != bytes.len() - rest.len() {
                    found.different.push(format!("{name}: another value"));
                    continue;
                }
                (before, after)
            }
            (before, after) => {
                let (before, after) = (before.err(), after.err());
                found
                    .different
                    .push(format!("{name}: {before:?} {after:?}"));
                continue;
            }
        };
        found.read += 1;
        // What a field that is `omitted` holds is not what was read but its
        // default, which the old crate writes only when it is left out. So the
        // bytes to write are those this crate makes of the value.
        let written = match (new.encode(&after), old.encode_to_vec(&before)) {
            (Ok(written), _) => written,
            (Err(_), Err(_)) => continue,
            (Err(after), Ok(_)) => {
                found.different.push(format!("{name}: refused {after}"));
                continue;
            }
        };
        let before = old.decode(&mut written.as_slice());
        let again = before.and_then(|before| old.encode_to_vec(&before));
        if again.as_ref().is_ok_and(|again| *again == written) {
            found.written += 1;
        } else {
            let again = again.err();
            found.different.push(format!("{name}: written {again:?}"));
        }
    }
}

fn compare_file(json: &str, inputs: &mut Inputs, found: &mut Found) {
    let old: nodes_v1::RootNode = serde_json::from_str(json).unwrap();
    let new = codama_upgrade::upgrade_from_json(json).unwrap();
    compare_roots(
        &old,
        &serde_json::from_str(&new.to_string()).unwrap(),
        inputs,
        found,
    );
}

fn compare_roots<'a>(
    old: &nodes_v1::RootNode,
    new: &'a RootNode,
    inputs: &mut Inputs,
    found: &mut Found,
) {
    let old_links = visitors_v1::LinkableDictionary::record_all(old);
    let new_links = Rc::new(get_linkables_from_node(new));

    let old_programs = std::iter::once(&old.program).chain(&old.additional_programs);
    let new_programs = std::iter::once(&new.program).chain(&new.additional_programs);
    for (old_program, new_program) in old_programs.zip(new_programs) {
        let around_old = visitors_v1::NodePath::new()
            .extended(old.clone())
            .extended(old_program.clone());
        let around_new = NodePath::from(vec![NodeRef::from(new), NodeRef::from(new_program)]);
        let mut check = |name: &str, old: nodes_v1::Node, new: NodeRef<'a>| {
            let stack = visitors_v1::NodeStack::from_paths(vec![around_old.clone()]);
            let mut visitor = v1::CodecVisitor::new(&old_links, stack);
            let old = visitors_v1::visit(&old, &mut visitor);
            let new = v2::get_node_codec(&around_new.child(new), &new_links);
            let name = format!("{} {name}", new_program.identifier);
            compare(&name, old, new, inputs, found);
        };
        macro_rules! check {
            ($($nodes:ident $kind:ident),*) => {$(
                assert_eq!(old_program.$nodes.len(), new_program.$nodes.len());
                for (old, new) in old_program.$nodes.iter().zip(&new_program.$nodes) {
                    check(new.identifier.as_ref(), nodes_v1::Node::$kind(old.clone()), new.into());
                }
            )*};
        }
        check!(accounts Account, instructions Instruction, events Event, defined_types DefinedType);
    }
}

#[test]
fn an_upgraded_idl_reads_and_writes_as_before() {
    let repository = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../..");
    let mut files = Vec::new();
    for folder in ["resources/idls", "crates/wallet-core/idls"] {
        for entry in std::fs::read_dir(repository.join(folder)).unwrap() {
            let path = entry.unwrap().path();
            if path
                .extension()
                .is_some_and(|extension| extension == "json")
            {
                files.push(path);
            }
        }
    }
    files.sort();
    assert!(files.len() > 90, "only {} IDLs found", files.len());

    let threads = std::thread::available_parallelism().map_or(1, |n| n.get().min(8));
    let all = std::thread::scope(|scope| {
        let running: Vec<_> = (0..threads)
            .map(|thread| {
                let files = files.iter().enumerate().skip(thread).step_by(threads);
                scope.spawn(move || {
                    let mut found = Found::default();
                    for (index, file) in files {
                        let json = std::fs::read_to_string(file).unwrap();
                        let mut inputs = Inputs(0x9e37_79b9_7f4a_7c15 ^ index as u64);
                        compare_file(&json, &mut inputs, &mut found);
                    }
                    found
                })
            })
            .collect();
        let mut all = Found::default();
        for found in running {
            let found = found.join().unwrap();
            all.codecs += found.codecs;
            all.no_codecs += found.no_codecs;
            all.read += found.read;
            all.written += found.written;
            all.wrong_constants += found.wrong_constants;
            all.different.extend(found.different);
        }
        all
    });
    eprintln!(
        "{} codecs, {} without, {} values read, {} written, {} wrong constants",
        all.codecs, all.no_codecs, all.read, all.written, all.wrong_constants
    );
    let first = &all.different[..all.different.len().min(40)];
    assert!(
        first.is_empty(),
        "{} differences:\n{}",
        all.different.len(),
        first.join("\n")
    );
    assert!(all.codecs > 5_000, "only {} codecs", all.codecs);
    assert!(all.read > 30_000, "only {} values read", all.read);
}
