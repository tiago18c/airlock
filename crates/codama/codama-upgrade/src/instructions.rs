//! Instructions. Arguments become the fields of a struct, and what v2 has no
//! node for becomes a plugin.

use crate::contextual::{
    extra_argument_plugin, input, is_contextual, is_representable, resolver_plugin,
};
use crate::definitions::{discriminators, display, link, plugin};
use crate::types::ty;
use crate::v1::{
    child, invalid, kind, list, optional, string, unexpected, Context, Located, Scope,
};
use crate::v2::{argument_path, identifier, integer_string, node};
use crate::values::value;
use crate::{Result, UpgradeError};
use serde_json::Value;
use std::collections::hash_map::Entry;
use std::collections::{HashMap, HashSet};

pub(crate) fn instruction<'a>(cx: &Context<'a>, at: Located<'a>) -> Result<Value> {
    cx.spend(1)?;
    let from = at.node;
    let at = Located::new(
        from,
        Scope {
            instruction: Some(from),
            ..at.scope
        },
    );
    let extra_arguments = extra_argument_names(from)?;

    let mut fields = Vec::new();
    let mut from_arguments = Vec::new();
    for argument in list(from, "arguments")? {
        let (field, provided) = data_field(cx, at.at(argument), &extra_arguments)?;
        fields.push(field);
        from_arguments.extend(provided);
    }
    let mut provided = Vec::new();
    for item in list(from, "provides")? {
        let key = identifier(string(item, "name")?)?;
        provided.push((key, input(cx, at.at(child(item, "node")?), None)?));
    }
    refuse_captured_injections(cx, at, &provided, &from_arguments)?;
    provided.extend(from_arguments);
    let provides = provided_nodes(provided)?;

    let data = (!fields.is_empty()).then(|| node("structTypeNode").set("fields", fields).build());
    let accounts = list(from, "accounts")?
        .iter()
        .map(|item| account(cx, at.at(item), &extra_arguments))
        .collect::<Result<Vec<_>>>()?;
    let byte_deltas = list(from, "byteDeltas")?
        .iter()
        .enumerate()
        .map(|(index, item)| byte_delta(cx, at.at(item), &extra_arguments, index))
        .collect::<Result<Vec<_>>>()?;
    let status = match optional(from, "status") {
        Some(status) => node("instructionStatusNode")
            .copy(status, &["lifecycle", "message"])?
            .build(),
        None => Value::Null,
    };
    let sub_instructions = list(from, "subInstructions")?
        .iter()
        .map(|item| instruction(cx, at.at(item)))
        .collect::<Result<Vec<_>>>()?;
    let mut plugins = list(from, "plugins")?
        .iter()
        .map(plugin)
        .collect::<Result<Vec<_>>>()?;
    for argument in list(from, "extraArguments")? {
        plugins.push(extra_argument_plugin(
            cx,
            at.at(argument),
            &extra_arguments,
        )?);
    }

    Ok(node("instructionNode")
        .set("identifier", identifier(string(from, "name")?)?)
        .copy(from, &["optionalAccountStrategy"])?
        .docs(from)?
        .set("accounts", accounts)
        .set("data", data)
        .set("remainingAccounts", remaining_accounts(cx, at)?)
        .set("byteDeltas", byte_deltas)
        .set("discriminators", discriminators(cx, at)?)
        .set("status", status)
        .set("subInstructions", sub_instructions)
        .set("provides", provides)
        .set("display", display(from)?)
        .set("plugins", plugins)
        .build())
}

fn extra_argument_names(instruction: &Value) -> Result<HashSet<&str>> {
    list(instruction, "extraArguments")?
        .iter()
        .map(|argument| string(argument, "name"))
        .collect()
}

/// A value an instruction provides, by its key.
type Provided = (String, Value);

/// The default of an argument that v2 has the instruction provide: one it can
/// express, and that is not a plain value.
fn provided_default<'a>(
    cx: &Context<'a>,
    argument: &'a Value,
    extra_arguments: &HashSet<&str>,
) -> Result<Option<&'a Value>> {
    match optional(argument, "defaultValue") {
        Some(default)
            if is_contextual(default)? && is_representable(cx, default, extra_arguments)? =>
        {
            Ok(Some(default))
        }
        _ => Ok(None),
    }
}

/// An argument as a field of the instruction's data. A default that is not a
/// plain value is injected by the argument's name, and provided beside it.
fn data_field<'a>(
    cx: &Context<'a>,
    at: Located<'a>,
    extra_arguments: &HashSet<&str>,
) -> Result<(Value, Option<Provided>)> {
    let argument = at.node;
    let name = string(argument, "name")?;
    let field_name = identifier(name)?;
    let argument_type = at.at(child(argument, "type")?);

    let (mut default, mut provided, mut resolver) = (None, None, None);
    if let Some(from) = provided_default(cx, argument, extra_arguments)? {
        let key = field_name.as_str();
        default = Some(node("injectedValueNode").set("key", key).build());
        let given = input(cx, at.at(from), Some(argument_type))?;
        provided = Some((field_name.clone(), given));
    } else if let Some(from) = optional(argument, "defaultValue") {
        if is_representable(cx, from, extra_arguments)? {
            default = Some(value(cx, at.at(from), Some(argument_type))?);
        } else {
            resolver = Some(resolver_plugin(cx, at.at(from), name)?);
        }
    }

    let mut field = node("structFieldTypeNode").set("identifier", field_name);
    if default.is_some() || resolver.is_some() {
        field = field.copy(argument, &["defaultValueStrategy"])?;
    }
    let field = field
        .docs(argument)?
        .set("type", ty(cx, argument_type)?)
        .set("defaultValue", default)
        .set("display", display(argument)?)
        .set("plugins", Vec::from_iter(resolver))
        .build();
    Ok((field, provided))
}

/// The nodes that provide those values. The same value may be provided twice
/// under one key, and is written once.
fn provided_nodes(provided: Vec<Provided>) -> Result<Vec<Value>> {
    let mut by_key: HashMap<String, usize> = HashMap::new();
    let mut nodes: Vec<Value> = Vec::new();
    for (key, given) in provided {
        match by_key.entry(key) {
            Entry::Occupied(entry) => {
                if nodes[*entry.get()]["node"] != given {
                    return Err(UpgradeError::ConflictingProvidedKey(entry.key().clone()));
                }
            }
            Entry::Vacant(entry) => {
                let provided = node("providedNode")
                    .set("identifier", entry.key().as_str())
                    .set("node", given);
                nodes.push(provided.build());
                entry.insert(nodes.len() - 1);
            }
        }
    }
    Ok(nodes)
}

/// Refuses an instruction with an injection that would start to resolve to the
/// default of an argument, now that defaults are provided by name. v1
/// injections only resolve to what `provides` lists, so it would mean another
/// value: an amount scaled by the wrong decimals, for one.
fn refuse_captured_injections<'a>(
    cx: &Context<'a>,
    at: Located<'a>,
    listed: &[Provided],
    from_arguments: &[Provided],
) -> Result<()> {
    if from_arguments.is_empty() {
        return Ok(());
    }
    let listed: HashSet<&str> = listed.iter().map(|(key, _)| key.as_str()).collect();
    let injected = injections_resolved_by(cx, at)?;
    for (key, _) in from_arguments {
        // A key that is also listed resolves to the same value, or conflicts.
        if injected.contains(key) && !listed.contains(key.as_str()) {
            return Err(UpgradeError::ConflictingProvidedKey(key.clone()));
        }
    }
    Ok(())
}

/// The v1 nodes whose values an instruction provides in v2, by key.
fn providers<'a>(cx: &Context<'a>, instruction: &'a Value) -> Result<Vec<(String, &'a Value)>> {
    let extra_arguments = extra_argument_names(instruction)?;
    let mut providers = Vec::new();
    for item in list(instruction, "provides")? {
        providers.push((identifier(string(item, "name")?)?, item));
    }
    for argument in list(instruction, "arguments")? {
        if let Some(default) = provided_default(cx, argument, &extra_arguments)? {
            providers.push((identifier(string(argument, "name")?)?, default));
        }
    }
    Ok(providers)
}

/// The defaults v2 drops for a plugin. Nothing resolves an injection in them.
fn dropped_defaults<'a>(cx: &Context<'a>, instruction: &'a Value) -> Result<Vec<&'a Value>> {
    let extra_arguments = extra_argument_names(instruction)?;
    let mut dropped = Vec::new();
    for attribute in ["arguments", "accounts"] {
        for item in list(instruction, attribute)? {
            if let Some(default) = optional(item, "defaultValue") {
                if !is_representable(cx, default, &extra_arguments)? {
                    dropped.push(default);
                }
            }
        }
    }
    let extra = list(instruction, "extraArguments")?;
    dropped.extend(
        extra
            .iter()
            .filter_map(|item| optional(item, "defaultValue")),
    );
    Ok(dropped)
}

/// The keys of the injections v2 resolves from what an instruction provides:
/// those in its own nodes, the types it links to included, and those its
/// sub-instructions leave to it.
fn injections_resolved_by<'a>(cx: &Context<'a>, at: Located<'a>) -> Result<HashSet<String>> {
    let provided = providers(cx, at.node)?;
    let skip = provided
        .iter()
        .map(|(_, provider)| *provider)
        .chain(dropped_defaults(cx, at.node)?)
        .map(std::ptr::from_ref)
        .collect();
    let mut keys = HashSet::new();
    injections(cx, at, &skip, &mut keys)?;
    for item in list(at.node, "subInstructions")? {
        keys.extend(injections_left_by(cx, at.at(item))?);
    }
    Ok(keys)
}

/// The keys of the injections v2 resolves outside an instruction: those it does
/// not provide, and those in the values it provides.
fn injections_left_by<'a>(cx: &Context<'a>, at: Located<'a>) -> Result<HashSet<String>> {
    let provided = providers(cx, at.node)?;
    let mut keys = injections_resolved_by(cx, at)?;
    for (key, _) in &provided {
        keys.remove(key);
    }
    for (_, provider) in provided {
        injections(cx, at.at(provider), &HashSet::new(), &mut keys)?;
    }
    Ok(keys)
}

/// Collects the keys of the injections a node holds, following the types it
/// links to, each once. A list of types to read stands in for recursion, which
/// a long chain of links would take past the end of the stack.
fn injections<'a>(
    cx: &Context<'a>,
    from: Located<'a>,
    skip: &HashSet<*const Value>,
    keys: &mut HashSet<String>,
) -> Result<()> {
    let mut followed = HashSet::new();
    let mut to_read = vec![from];
    while let Some(at) = to_read.pop() {
        cx.walk_children(at.node, &mut |node, kind| {
            if kind == "instructionNode" || skip.contains(&std::ptr::from_ref(node)) {
                return Ok(false);
            }
            if kind == "injectedValueNode" {
                let key = string(node, "key")?;
                cx.spend(key.len())?;
                keys.insert(identifier(key)?);
            }
            if kind == "definedTypeLinkNode" {
                if let Some(defined) = cx.linked_type(at.at(node)) {
                    if followed.insert(std::ptr::from_ref(defined.node)) {
                        to_read.push(defined);
                    }
                }
            }
            Ok(true)
        })?;
    }
    Ok(())
}

fn account<'a>(
    cx: &Context<'a>,
    at: Located<'a>,
    extra_arguments: &HashSet<&str>,
) -> Result<Value> {
    let from = at.node;
    let name = string(from, "name")?;
    let (mut default, mut resolver) = (None, None);
    if let Some(given) = optional(from, "defaultValue") {
        if is_representable(cx, given, extra_arguments)? {
            default = Some(input(cx, at.at(given), None)?);
        } else {
            resolver = Some(resolver_plugin(cx, at.at(given), name)?);
        }
    }
    Ok(node("instructionAccountNode")
        .set("identifier", identifier(name)?)
        .copy(from, &["isWritable", "isSigner", "isOptional"])?
        .docs(from)?
        .set("defaultValue", default)
        .set(
            "accountLink",
            optional(from, "accountLink").map(link).transpose()?,
        )
        .set("display", display(from)?)
        .set("plugins", Vec::from_iter(resolver))
        .build())
}

/// Remaining accounts have a name in v2: that of their argument, or for those a
/// resolver gives, the first of `remainingAccounts`, `remainingAccounts1` and
/// so on that no other input has.
fn remaining_accounts<'a>(cx: &Context<'a>, at: Located<'a>) -> Result<Vec<Value>> {
    let groups = list(at.node, "remainingAccounts")?;
    if groups.is_empty() {
        return Ok(Vec::new());
    }
    let mut taken = HashSet::new();
    for attribute in ["accounts", "arguments", "extraArguments"] {
        for item in list(at.node, attribute)? {
            taken.insert(identifier(string(item, "name")?)?);
        }
    }
    for group in groups {
        let from = child(group, "value")?;
        if kind(from)? == "argumentValueNode" {
            taken.insert(identifier(string(from, "name")?)?);
        }
    }
    let mut free_names = (0..)
        .map(|index| match index {
            0 => "remainingAccounts".to_string(),
            _ => format!("remainingAccounts{index}"),
        })
        .filter(|name| !taken.contains(name));
    groups
        .iter()
        .map(|group| {
            let from = child(group, "value")?;
            let (name, resolver) = match kind(from)? {
                "argumentValueNode" => (identifier(string(from, "name")?)?, None),
                "resolverValueNode" => {
                    let name = free_names.next().unwrap_or_default();
                    let resolver = resolver_plugin(cx, at.at(from), &name)?;
                    (name, Some(resolver))
                }
                _ => return Err(unexpected(from, "remaining accounts")),
            };
            Ok(node("instructionRemainingAccountsNode")
                .set("identifier", name)
                .copy(group, &["isOptional", "isSigner", "isWritable"])?
                .docs(group)?
                .set("display", display(group)?)
                .set("plugins", Vec::from_iter(resolver))
                .build())
        })
        .collect()
}

/// v2 requires a value here, so one it cannot express is zero, with a plugin
/// that says how to resolve it.
fn byte_delta<'a>(
    cx: &Context<'a>,
    at: Located<'a>,
    extra_arguments: &HashSet<&str>,
    index: usize,
) -> Result<Value> {
    let from = child(at.node, "value")?;
    let integer = |written: String| node("integerValueNode").set("value", written).build();
    let mut resolver = None;
    let delta = if !is_representable(cx, from, extra_arguments)? {
        let name = match index {
            0 => "byteDelta".to_string(),
            _ => format!("byteDelta{index}"),
        };
        resolver = Some(resolver_plugin(cx, at.at(from), &name)?);
        integer("0".to_string())
    } else {
        match kind(from)? {
            "numberValueNode" => {
                let number = from.get("number").and_then(Value::as_number);
                let written = integer_string(number.ok_or_else(|| invalid(from, "number"))?)?;
                cx.spend(written.len())?;
                integer(written)
            }
            "argumentValueNode" => node("dataValueNode")
                .set("path", argument_path(string(from, "name")?)?)
                .build(),
            "accountLinkNode" => link(from)?,
            _ => return Err(unexpected(from, "a byte delta")),
        }
    };
    Ok(node("instructionByteDeltaNode")
        .copy(at.node, &["withHeader", "subtract"])?
        .set("value", delta)
        .set("plugins", Vec::from_iter(resolver))
        .build())
}
