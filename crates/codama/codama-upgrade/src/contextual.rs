//! The inputs of an instruction: values, and what is read from its accounts,
//! its arguments, or around it.

use crate::definitions::{link, pda};
use crate::types::ty;
use crate::v1::{child, kind, list, optional, string, unexpected, Context, Located};
use crate::v2::{argument_path, docs, identifier, node, path};
use crate::values::{named, struct_field_type, value};
use crate::Result;
use serde_json::{json, Value};
use std::collections::HashSet;

/// Whether an input is more than a plain value.
pub(crate) fn is_contextual(input: &Value) -> Result<bool> {
    Ok(matches!(
        kind(input)?,
        "accountBumpValueNode"
            | "accountFieldValueNode"
            | "accountValueNode"
            | "argumentValueNode"
            | "conditionalValueNode"
            | "identityValueNode"
            | "payerValueNode"
            | "pdaValueNode"
            | "programIdValueNode"
            | "programLinkNode"
            | "resolverValueNode"
    ))
}

/// Converts an input, given the type it is a value of, if that is known. v2 has
/// no resolver: see [`is_representable`].
pub(crate) fn input<'a>(
    cx: &Context<'a>,
    at: Located<'a>,
    typed: Option<Located<'a>>,
) -> Result<Value> {
    cx.spend(1)?;
    let from = at.node;
    let kind = kind(from)?;
    Ok(match kind {
        "accountBumpValueNode" | "accountValueNode" => node(kind)
            .set("identifier", identifier(string(from, "name")?)?)
            .build(),
        "accountFieldValueNode" => {
            let field = optional(from, "path")
                .map(|_| string(from, "path"))
                .transpose()?
                .filter(|field| !field.is_empty())
                .map(path)
                .transpose()?;
            node("accountDataValueNode")
                .set("account", identifier(string(from, "account")?)?)
                .set("path", field)
                .build()
        }
        "argumentValueNode" => node("dataValueNode")
            .set("path", argument_path(string(from, "name")?)?)
            .build(),
        "conditionalValueNode" => conditional(cx, at, typed)?,
        "identityValueNode" | "payerValueNode" | "programIdValueNode" => node(kind).build(),
        "pdaValueNode" => pda_value(cx, at)?,
        "programLinkNode" => link(from)?,
        "resolverValueNode" => return Err(unexpected(from, "a value")),
        _ => value(cx, at, typed)?,
    })
}

/// An account or an argument, where v1 takes nothing else.
fn reference<'a>(cx: &Context<'a>, at: Located<'a>) -> Result<Value> {
    match kind(at.node)? {
        "accountValueNode" | "argumentValueNode" => input(cx, at, None),
        _ => Err(unexpected(at.node, "an account or an argument")),
    }
}

fn conditional<'a>(cx: &Context<'a>, at: Located<'a>, typed: Option<Located<'a>>) -> Result<Value> {
    let from = at.node;
    let condition = at.at(child(from, "condition")?);
    let compared = optional(from, "value")
        .map(|compared| value(cx, at.at(compared), condition_type(cx, condition)?))
        .transpose()?;
    let branch = |attribute| {
        optional(from, attribute)
            .map(|branch| input(cx, at.at(branch), typed))
            .transpose()
    };
    Ok(node("conditionalValueNode")
        .set("condition", reference(cx, condition)?)
        .set("value", compared)
        .set("ifTrue", branch("ifTrue")?)
        .set("ifFalse", branch("ifFalse")?)
        .build())
}

/// The type of the argument a condition reads, or of the field inside it.
fn condition_type<'a>(cx: &Context<'a>, condition: Located<'a>) -> Result<Option<Located<'a>>> {
    let Some(instruction) = condition.scope.instruction else {
        return Ok(None);
    };
    if kind(condition.node)? != "argumentValueNode" {
        return Ok(None);
    }
    let mut names = string(condition.node, "name")?.split('.');
    let argument = names.next().unwrap_or_default();
    let Some(argument) = named(cx, list(instruction, "arguments")?, argument)? else {
        return Ok(None);
    };
    let mut current = Some(condition.at(child(argument, "type")?));
    for name in names {
        current = match cx.resolve_type(current)? {
            Some(ty) => struct_field_type(cx, ty, name)?,
            None => return Ok(None),
        };
    }
    Ok(current)
}

/// The PDA of a PDA value, whether it is linked or written in place.
fn pda_of<'a>(cx: &Context<'a>, at: Located<'a>) -> Result<Option<Located<'a>>> {
    let pda = at.at(child(at.node, "pda")?);
    Ok(match kind(pda.node)? {
        "pdaLinkNode" => cx.linked_pda(pda),
        "pdaNode" => Some(pda),
        _ => return Err(unexpected(pda.node, "a PDA")),
    })
}

/// A PDA value. Its seeds are typed by those of the PDA.
fn pda_value<'a>(cx: &Context<'a>, at: Located<'a>) -> Result<Value> {
    let from = at.node;
    let written = at.at(child(from, "pda")?);
    let found = pda_of(cx, at)?;
    let seeds = list(from, "seeds")?
        .iter()
        .map(|seed| {
            let name = string(seed, "name")?;
            let given = at.at(child(seed, "value")?);
            let converted = match kind(given.node)? {
                "accountValueNode" | "argumentValueNode" => reference(cx, given)?,
                _ => value(cx, given, seed_type(cx, found, name)?)?,
            };
            Ok(node("pdaSeedValueNode")
                .set("identifier", identifier(name)?)
                .set("value", converted)
                .build())
        })
        .collect::<Result<Vec<_>>>()?;
    let pda = match kind(written.node)? {
        "pdaLinkNode" => link(written.node)?,
        _ => pda(cx, written)?,
    };
    let program = optional(from, "programId")
        .map(|program| reference(cx, at.at(program)))
        .transpose()?;
    Ok(node("pdaValueNode")
        .set("pda", pda)
        .set("seeds", seeds)
        .set("programId", program)
        .build())
}

fn seed_type<'a>(
    cx: &Context<'a>,
    pda: Option<Located<'a>>,
    name: &str,
) -> Result<Option<Located<'a>>> {
    let Some(pda) = pda else {
        return Ok(None);
    };
    let seeds = list(pda.node, "seeds")?;
    cx.spend(seeds.len())?;
    // A constant seed has no name.
    seeds
        .iter()
        .find(|seed| {
            seed["kind"] == "variablePdaSeedNode"
                && seed.get("name").and_then(Value::as_str) == Some(name)
        })
        .map(|seed| Ok(pda.at(child(seed, "type")?)))
        .transpose()
}

/// Whether v2 can express an input. It has no resolvers and no extra
/// arguments, so an input that relies on either cannot be.
pub(crate) fn is_representable<'a>(
    cx: &Context<'a>,
    input: &'a Value,
    extra_arguments: &HashSet<&str>,
) -> Result<bool> {
    let mut representable = true;
    cx.walk(input, &mut |node, kind| {
        representable &= match kind {
            "resolverValueNode" => false,
            "argumentValueNode" => {
                let name = string(node, "name")?;
                let argument = name.split('.').next().unwrap_or(name);
                !extra_arguments.contains(argument)
            }
            _ => true,
        };
        Ok(representable)
    })?;
    Ok(representable)
}

/// What an input reads, as `accounts.mint` or `data.amount`, each once.
/// The seeds a PDA value leaves out are part of it: v1 tools fill them from the
/// account or the argument of that name.
fn dependencies<'a>(
    cx: &Context<'a>,
    inputs: impl IntoIterator<Item = &'a Value>,
    at: Located<'a>,
) -> Result<Vec<String>> {
    let mut found = Vec::new();
    for input in inputs {
        cx.walk(input, &mut |node, kind| {
            match kind {
                "accountBumpValueNode" | "accountValueNode" => {
                    let name = identifier(string(node, "name")?)?;
                    found.push(format!("accounts.{name}"));
                }
                "accountFieldValueNode" => {
                    let name = identifier(string(node, "account")?)?;
                    found.push(format!("accounts.{name}"));
                }
                "argumentValueNode" => {
                    let name = argument_path(string(node, "name")?)?;
                    found.push(format!("data.{name}"));
                }
                "pdaValueNode" => omitted_seeds(cx, at.at(node), &mut found)?,
                _ => {}
            }
            Ok(true)
        })?;
    }
    let mut seen = HashSet::new();
    found.retain(|dependency| seen.insert(dependency.clone()));
    Ok(found)
}

fn omitted_seeds<'a>(cx: &Context<'a>, at: Located<'a>, found: &mut Vec<String>) -> Result<()> {
    let (Some(instruction), Some(pda)) = (at.scope.instruction, pda_of(cx, at)?) else {
        return Ok(());
    };
    let given = list(at.node, "seeds")?;
    for seed in list(pda.node, "seeds")? {
        cx.spend(1)?;
        if kind(seed)? != "variablePdaSeedNode" {
            continue;
        }
        let name = string(seed, "name")?;
        if named(cx, given, name)?.is_some() {
            continue;
        }
        // Every value of this PDA writes the name out again.
        cx.spend(name.len())?;
        let is_key = kind(child(seed, "type")?)? == "publicKeyTypeNode";
        if is_key && named(cx, list(instruction, "accounts")?, name)?.is_some() {
            found.push(format!("accounts.{}", identifier(name)?));
        } else if named(cx, list(instruction, "arguments")?, name)?.is_some()
            || named(cx, list(instruction, "extraArguments")?, name)?.is_some()
        {
            found.push(format!("data.{}", path(name)?));
        }
    }
    Ok(())
}

/// The `codama.resolver` plugin of an input v2 cannot express. A resolver keeps
/// its name. Any other input gets a resolver named after its instruction and
/// itself, such as `resolveBurnEdition`, for the whole of it.
pub(crate) fn resolver_plugin<'a>(
    cx: &Context<'a>,
    at: Located<'a>,
    input_name: &str,
) -> Result<Value> {
    let from = at.node;
    let (name, depends_on, docs) = if kind(from)? == "resolverValueNode" {
        let depends_on = dependencies(cx, list(from, "dependsOn")?, at)?;
        (string(from, "name")?.to_string(), depends_on, docs(from)?)
    } else {
        let instruction = match at.scope.instruction {
            Some(instruction) => identifier(string(instruction, "name")?)?,
            None => String::new(),
        };
        let input_name = identifier(input_name)?;
        // Every input of the instruction writes its name out again.
        cx.spend(instruction.len())?;
        let name = format!(
            "resolve{}{}",
            capitalized(&instruction),
            capitalized(&input_name)
        );
        (name, dependencies(cx, [from], at)?, None)
    };
    let mut payload = json!({ "name": name });
    if !depends_on.is_empty() {
        payload["dependsOn"] = depends_on.into();
    }
    if let Some(docs) = docs {
        payload["docs"] = docs.into();
    }
    Ok(node("pluginNode")
        .set("namespace", "codama.resolver")
        .set("payload", payload)
        .build())
}

/// An identifier is ASCII.
fn capitalized(identifier: &str) -> String {
    let mut identifier = identifier.to_string();
    if let Some(first) = identifier.get_mut(..1) {
        first.make_ascii_uppercase();
    }
    identifier
}

/// The `codama.extraArgument` plugin of an argument that is not in the
/// instruction's data.
pub(crate) fn extra_argument_plugin<'a>(
    cx: &Context<'a>,
    at: Located<'a>,
    extra_arguments: &HashSet<&str>,
) -> Result<Value> {
    let argument = at.node;
    let name = string(argument, "name")?;
    let argument_type = at.at(child(argument, "type")?);
    let mut payload = json!({
        "identifier": identifier(name)?,
        "type": ty(cx, argument_type)?,
    });
    let mut resolver = None;
    if let Some(default) = optional(argument, "defaultValue") {
        if is_representable(cx, default, extra_arguments)? {
            payload["defaultValue"] = input(cx, at.at(default), Some(argument_type))?;
        } else {
            resolver = Some(resolver_plugin(cx, at.at(default), name)?);
        }
        if optional(argument, "defaultValueStrategy").is_some() {
            payload["defaultValueStrategy"] = string(argument, "defaultValueStrategy")?.into();
        }
    }
    if let Some(docs) = docs(argument)? {
        payload["docs"] = docs.into();
    }
    Ok(node("pluginNode")
        .set("namespace", "codama.extraArgument")
        .set("payload", payload)
        .set("plugins", Vec::from_iter(resolver))
        .build())
}
