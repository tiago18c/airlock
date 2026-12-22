//! Reading a v1 IDL: attributes, links, and the limits on both.

use crate::{Result, UpgradeError};
use serde_json::Value;
use std::cell::Cell;
use std::collections::{HashMap, HashSet};

/// A v1 IDL being upgraded.
pub(crate) struct Context<'a> {
    /// The main program, then the additional ones.
    pub(crate) programs: Vec<Program<'a>>,
    by_name: HashMap<&'a str, usize>,
    steps_left: Cell<usize>,
}

pub(crate) struct Program<'a> {
    pub(crate) node: &'a Value,
    defined_types: HashMap<&'a str, &'a Value>,
    pdas: HashMap<&'a str, &'a Value>,
}

/// Where a node is: links that name no program point into the program they are
/// in, and an input belongs to the closest instruction around it.
#[derive(Clone, Copy)]
pub(crate) struct Scope<'a> {
    pub(crate) program: usize,
    pub(crate) instruction: Option<&'a Value>,
}

/// A node, and the scope its links are read in.
#[derive(Clone, Copy)]
pub(crate) struct Located<'a> {
    pub(crate) node: &'a Value,
    pub(crate) scope: Scope<'a>,
}

impl<'a> Located<'a> {
    pub(crate) fn new(node: &'a Value, scope: Scope<'a>) -> Self {
        Self { node, scope }
    }

    /// Another node in the same scope.
    pub(crate) fn at(self, node: &'a Value) -> Self {
        Self { node, ..self }
    }
}

impl<'a> Context<'a> {
    pub(crate) fn new(root: &'a Value, steps: usize) -> Result<Self> {
        let nodes =
            std::iter::once(child(root, "program")?).chain(list(root, "additionalPrograms")?);
        let mut programs = Vec::new();
        let mut by_name = HashMap::new();
        for (index, node) in nodes.enumerate() {
            by_name.entry(string(node, "name")?).or_insert(index);
            programs.push(Program {
                node,
                defined_types: index_by_name(list(node, "definedTypes")?),
                pdas: index_by_name(list(node, "pdas")?),
            });
        }
        Ok(Self {
            programs,
            by_name,
            steps_left: Cell::new(steps),
        })
    }

    /// Counts work done against [`crate::MAX_STEPS`].
    pub(crate) fn spend(&self, steps: usize) -> Result<()> {
        let left = self
            .steps_left
            .get()
            .checked_sub(steps)
            .ok_or(UpgradeError::TooLarge)?;
        self.steps_left.set(left);
        Ok(())
    }

    /// The defined type a link points to, if the IDL has it.
    pub(crate) fn linked_type(&self, link: Located<'a>) -> Option<Located<'a>> {
        self.linked(link, |program| &program.defined_types)
    }

    /// The PDA a link points to, if the IDL has it.
    pub(crate) fn linked_pda(&self, link: Located<'a>) -> Option<Located<'a>> {
        self.linked(link, |program| &program.pdas)
    }

    fn linked(
        &self,
        link: Located<'a>,
        nodes: impl for<'p> Fn(&'p Program<'a>) -> &'p HashMap<&'a str, &'a Value>,
    ) -> Option<Located<'a>> {
        let program = match optional(link.node, "program") {
            Some(program) => *self.by_name.get(program.get("name")?.as_str()?)?,
            None => link.scope.program,
        };
        let name = link.node.get("name")?.as_str()?;
        let node = *nodes(&self.programs[program]).get(name)?;
        let scope = Scope {
            program,
            instruction: None,
        };
        Some(Located { node, scope })
    }

    /// The type a value of `ty` has, wrappers removed and links followed.
    /// `None` when a link leads nowhere, or back to itself.
    pub(crate) fn resolve_type(&self, ty: Option<Located<'a>>) -> Result<Option<Located<'a>>> {
        let mut followed = HashSet::new();
        let mut current = ty;
        while let Some(ty) = current {
            self.spend(1)?;
            let (inner, _) = unwrap(ty.node)?;
            let inner = ty.at(inner);
            if kind(inner.node)? != "definedTypeLinkNode" {
                return Ok(Some(inner));
            }
            let Some(defined) = self.linked_type(inner) else {
                return Ok(None);
            };
            if !followed.insert(std::ptr::from_ref(defined.node)) {
                return Ok(None);
            }
            current = Some(defined.at(child(defined.node, "type")?));
        }
        Ok(None)
    }

    /// Calls `visit` on every node `from` holds, `from` included. A node it
    /// answers false for is not looked into.
    pub(crate) fn walk(
        &self,
        from: &'a Value,
        visit: &mut dyn FnMut(&'a Value, &str) -> Result<bool>,
    ) -> Result<()> {
        self.spend(1)?;
        if let Some(kind) = from.get("kind").and_then(Value::as_str) {
            if !visit(from, kind)? {
                return Ok(());
            }
        }
        self.walk_children(from, visit)
    }

    /// [`Self::walk`], leaving out the node itself.
    pub(crate) fn walk_children(
        &self,
        from: &'a Value,
        visit: &mut dyn FnMut(&'a Value, &str) -> Result<bool>,
    ) -> Result<()> {
        let Value::Object(attributes) = from else {
            return Ok(());
        };
        for attribute in attributes.values() {
            self.walk_attribute(attribute, visit)?;
        }
        Ok(())
    }

    fn walk_attribute(
        &self,
        attribute: &'a Value,
        visit: &mut dyn FnMut(&'a Value, &str) -> Result<bool>,
    ) -> Result<()> {
        match attribute {
            Value::Array(items) => {
                self.spend(items.len())?;
                items
                    .iter()
                    .try_for_each(|item| self.walk_attribute(item, visit))
            }
            // An object with no kind is data, such as a plugin's payload.
            Value::Object(object) if object.contains_key("kind") => self.walk(attribute, visit),
            _ => Ok(()),
        }
    }
}

/// The first node of each name, which is the one a link finds.
fn index_by_name(nodes: &[Value]) -> HashMap<&str, &Value> {
    let mut index = HashMap::new();
    for node in nodes {
        if let Some(name) = node.get("name").and_then(Value::as_str) {
            index.entry(name).or_insert(node);
        }
    }
    index
}

const WRAPPERS: [&str; 7] = [
    "fixedSizeTypeNode",
    "hiddenPrefixTypeNode",
    "hiddenSuffixTypeNode",
    "postOffsetTypeNode",
    "preOffsetTypeNode",
    "sentinelTypeNode",
    "sizePrefixTypeNode",
];

/// The type inside a type's wrappers, and the wrappers, outermost first.
pub(crate) fn unwrap(ty: &Value) -> Result<(&Value, Vec<&Value>)> {
    let mut wrappers = Vec::new();
    let mut current = ty;
    while WRAPPERS.contains(&kind(current)?) {
        wrappers.push(current);
        current = child(current, "type")?;
    }
    Ok((current, wrappers))
}

pub(crate) fn kind(node: &Value) -> Result<&str> {
    node.get("kind")
        .and_then(Value::as_str)
        .ok_or_else(|| invalid(node, "kind"))
}

pub(crate) fn invalid(node: &Value, attribute: &'static str) -> UpgradeError {
    let kind = node.get("kind").and_then(Value::as_str).unwrap_or("node");
    UpgradeError::InvalidAttribute {
        kind: kind.to_string(),
        attribute,
    }
}

pub(crate) fn unexpected(node: &Value, expected: &'static str) -> UpgradeError {
    let kind = node.get("kind").and_then(Value::as_str).unwrap_or("node");
    UpgradeError::UnexpectedNode {
        kind: kind.to_string(),
        expected,
    }
}

/// An attribute, unless it is missing or null.
pub(crate) fn optional<'a>(node: &'a Value, attribute: &str) -> Option<&'a Value> {
    node.get(attribute).filter(|value| !value.is_null())
}

pub(crate) fn child<'a>(node: &'a Value, attribute: &'static str) -> Result<&'a Value> {
    optional(node, attribute)
        .filter(|value| value.is_object())
        .ok_or_else(|| invalid(node, attribute))
}

pub(crate) fn string<'a>(node: &'a Value, attribute: &'static str) -> Result<&'a str> {
    node.get(attribute)
        .and_then(Value::as_str)
        .ok_or_else(|| invalid(node, attribute))
}

/// The items of a list, none when it is missing.
pub(crate) fn list<'a>(node: &'a Value, attribute: &'static str) -> Result<&'a [Value]> {
    match optional(node, attribute) {
        None => Ok(&[]),
        Some(Value::Array(items)) => Ok(items),
        Some(_) => Err(invalid(node, attribute)),
    }
}

/// Whether a JSON value nests no deeper than `limit`.
pub(crate) fn nests_within(value: &Value, limit: usize) -> bool {
    let within = |value| limit > 0 && nests_within(value, limit - 1);
    match value {
        Value::Array(items) => items.iter().all(within),
        Value::Object(attributes) => attributes.values().all(within),
        _ => true,
    }
}
