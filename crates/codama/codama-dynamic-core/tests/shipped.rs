//! The IDLs that ship, upgraded: every link and path in them has to resolve,
//! within the limits, unless it already led nowhere before the upgrade.

use codama_dynamic_core::{
    get_linkables_from_node, resolve_type_path, visit, LinkableDictionary, MergeVisitor, NodeStack,
    ProvidedScope, ResolveTypePathOptions, VisitorExt,
};
use codama_nodes::{
    DiscriminatorNode, InstructionInputValueNode, Node, NodeRef, RootNode, TypeNode,
};
use serde_json::Value;
use std::path::Path;

fn shipped() -> Vec<(String, Value, RootNode)> {
    let repository = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../..");
    let mut roots = Vec::new();
    for folder in ["resources/idls", "crates/wallet-core/idls"] {
        for entry in std::fs::read_dir(repository.join(folder)).unwrap() {
            let path = entry.unwrap().path();
            if path.extension().is_none_or(|extension| extension != "json") {
                continue;
            }
            let v1 = serde_json::from_str(&std::fs::read_to_string(&path).unwrap()).unwrap();
            let v2 = codama_upgrade::upgrade(&v1).unwrap();
            let root = serde_json::from_str(&v2.to_string()).unwrap();
            roots.push((path.display().to_string(), v1, root));
        }
    }
    assert!(roots.len() > 90, "only {} IDLs found", roots.len());
    roots
}

fn check<'a>(root: &'a RootNode, linkables: &LinkableDictionary<'a>) -> (usize, Vec<String>) {
    let stack = NodeStack::default();
    let discriminators = |list: &'a [DiscriminatorNode], data: Option<&'a TypeNode>| {
        let (mut checked, mut failed) = (0, vec![]);
        for discriminator in list {
            if let DiscriminatorNode::Field(field) = discriminator {
                checked += 1;
                let data = data.expect("a field discriminator is on data");
                let source = stack.get_path().child(data);
                let options = ResolveTypePathOptions::default();
                if let Err(error) = resolve_type_path(&source, &field.path, linkables, options) {
                    failed.push(error.to_string());
                }
            }
        }
        (checked, failed)
    };
    let visitor = MergeVisitor::new(|_, found: Vec<(usize, Vec<String>)>| {
        found
            .into_iter()
            .fold((0, vec![]), |mut all, (checked, failed)| {
                all.0 += checked;
                all.1.extend(failed);
                all
            })
    })
    .extend(|node, scope| {
        let mut here = match node {
            NodeRef::DefinedTypeLink(_) | NodeRef::PdaLink(_) | NodeRef::AccountLink(_) => {
                let failed = !linkables.has(&stack.get_path());
                let name = || node.identifier().unwrap().to_string();
                (1, failed.then(name).into_iter().collect())
            }
            NodeRef::Account(account) => {
                discriminators(&account.discriminators, Some(&account.data))
            }
            NodeRef::Event(event) => discriminators(&event.discriminators, Some(&event.data)),
            NodeRef::Instruction(instruction) => {
                let data = instruction.data.as_ref().as_ref();
                let mut found = discriminators(&instruction.discriminators, data);
                let provided = ProvidedScope::from_path(&stack.get_path());
                for item in &instruction.provides {
                    found.0 += 1;
                    let resolved = match &*item.node {
                        Node::InjectedValue(_) => continue,
                        other => provided.resolve::<InstructionInputValueNode>(other),
                    };
                    found
                        .1
                        .extend(resolved.err().map(|error| error.to_string()));
                }
                found
            }
            _ => (0, vec![]),
        };
        let inside = scope.next(node);
        here.0 += inside.0;
        here.1.extend(inside.1);
        here
    })
    .record_node_stack(&stack);
    visit(&visitor, root)
}

/// The names of the links of a v1 IDL that lead nowhere. Some files that ship
/// describe an account by a type they do not define, and that account is left
/// unread.
fn leading_nowhere(v1: &Value) -> Vec<String> {
    fn links(node: &Value, program: &Value, root: &Value, found: &mut Vec<String>) {
        let defined_in = match node["kind"].as_str() {
            Some("definedTypeLinkNode") => Some("definedTypes"),
            Some("pdaLinkNode") => Some("pdas"),
            Some("accountLinkNode") => Some("accounts"),
            _ => None,
        };
        if let Some(defined_in) = defined_in {
            let program = match &node["program"]["name"] {
                Value::Null => Some(program),
                name => programs(root).find(|program| program["name"] == *name),
            };
            let defined = program
                .and_then(|program| program[defined_in].as_array())
                .is_some_and(|nodes| nodes.iter().any(|other| other["name"] == node["name"]));
            if !defined {
                found.push(node["name"].as_str().unwrap().to_string());
            }
        }
        match node {
            Value::Array(items) => items
                .iter()
                .for_each(|item| links(item, program, root, found)),
            Value::Object(attributes) => attributes
                .values()
                .for_each(|value| links(value, program, root, found)),
            _ => {}
        }
    }
    fn programs(root: &Value) -> impl Iterator<Item = &Value> {
        let additional = root["additionalPrograms"].as_array();
        std::iter::once(&root["program"]).chain(additional.into_iter().flatten())
    }
    let mut found = Vec::new();
    for program in programs(v1) {
        links(program, program, v1, &mut found);
    }
    found.sort();
    found
}

#[test]
fn an_upgrade_breaks_no_link_or_path() {
    let mut checked = 0;
    for (name, v1, root) in shipped() {
        let linkables = get_linkables_from_node(&root);
        let (found, mut failed) = check(&root, &linkables);
        failed.sort();
        assert_eq!(failed, leading_nowhere(&v1), "{name}");
        checked += found;
    }
    eprintln!("{checked} links and paths");
    assert!(checked > 5_000, "only {checked} links and paths found");
}
