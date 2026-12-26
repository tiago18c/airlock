//! Programs and what they define, links, discriminators and displays.

use crate::instructions::instruction;
use crate::types::ty;
use crate::v1::{child, kind, list, optional, string, unexpected, Context, Located, Scope};
use crate::v2::{identifier, namespace, node, path};
use crate::values::{constant_value, value};
use crate::{Result, UpgradeError};
use serde_json::Value;

/// v2 programs do not say where they come from, so `origin` is dropped.
pub(crate) fn program<'a>(cx: &Context<'a>, scope: Scope<'a>) -> Result<Value> {
    let from = cx.programs[scope.program].node;
    let all = |attribute, label, convert: fn(&Context<'a>, Located<'a>) -> Result<Value>| {
        list(from, attribute)?
            .iter()
            .map(|item| {
                convert(cx, Located::new(item, scope)).map_err(|source| within(label, item, source))
            })
            .collect::<Result<Vec<_>>>()
    };
    Ok(node("programNode")
        .set("identifier", identifier(string(from, "name")?)?)
        .copy(from, &["publicKey", "version"])?
        .docs(from)?
        .set("accounts", all("accounts", "account", account)?)
        .set(
            "instructions",
            all("instructions", "instruction", instruction)?,
        )
        .set("definedTypes", all("definedTypes", "type", defined_type)?)
        .set("pdas", all("pdas", "PDA", pda)?)
        .set("events", all("events", "event", event)?)
        .set("errors", all("errors", "error", error)?)
        .set("constants", all("constants", "constant", constant)?)
        .build())
}

/// Says which definition an error is in.
fn within(kind: &'static str, item: &Value, source: UpgradeError) -> UpgradeError {
    match item.get("name").and_then(Value::as_str) {
        Some(name) => UpgradeError::In {
            kind,
            name: name.to_string(),
            source: Box::new(source),
        },
        None => source,
    }
}

fn account<'a>(cx: &Context<'a>, at: Located<'a>) -> Result<Value> {
    let from = at.node;
    Ok(node("accountNode")
        .set("identifier", identifier(string(from, "name")?)?)
        .copy(from, &["size"])?
        .docs(from)?
        .set("data", ty(cx, at.at(child(from, "data")?))?)
        .set("pda", optional(from, "pda").map(link).transpose()?)
        .set("discriminators", discriminators(cx, at)?)
        .build())
}

fn event<'a>(cx: &Context<'a>, at: Located<'a>) -> Result<Value> {
    let from = at.node;
    Ok(node("eventNode")
        .set("identifier", identifier(string(from, "name")?)?)
        .docs(from)?
        .set("data", ty(cx, at.at(child(from, "data")?))?)
        .set("discriminators", discriminators(cx, at)?)
        .build())
}

fn constant<'a>(cx: &Context<'a>, at: Located<'a>) -> Result<Value> {
    let from = at.node;
    let constant_type = at.at(child(from, "type")?);
    let constant = value(cx, at.at(child(from, "value")?), Some(constant_type))?;
    Ok(node("constantNode")
        .set("identifier", identifier(string(from, "name")?)?)
        .docs(from)?
        .set("type", ty(cx, constant_type)?)
        .set("value", constant)
        .build())
}

fn defined_type<'a>(cx: &Context<'a>, at: Located<'a>) -> Result<Value> {
    let from = at.node;
    Ok(node("definedTypeNode")
        .set("identifier", identifier(string(from, "name")?)?)
        .docs(from)?
        .set("type", ty(cx, at.at(child(from, "type")?))?)
        .build())
}

fn error<'a>(_: &Context<'a>, at: Located<'a>) -> Result<Value> {
    Ok(node("errorNode")
        .set("identifier", identifier(string(at.node, "name")?)?)
        .copy(at.node, &["code", "message"])?
        .docs(at.node)?
        .build())
}

pub(crate) fn pda<'a>(cx: &Context<'a>, at: Located<'a>) -> Result<Value> {
    let seeds = list(at.node, "seeds")?
        .iter()
        .map(|seed| pda_seed(cx, at.at(seed)))
        .collect::<Result<Vec<_>>>()?;
    Ok(node("pdaNode")
        .set("identifier", identifier(string(at.node, "name")?)?)
        .copy(at.node, &["programId"])?
        .docs(at.node)?
        .set("seeds", seeds)
        .build())
}

fn pda_seed<'a>(cx: &Context<'a>, at: Located<'a>) -> Result<Value> {
    let from = at.node;
    let kind = kind(from)?;
    let seed_type = at.at(child(from, "type")?);
    Ok(match kind {
        "constantPdaSeedNode" => {
            let seed = child(from, "value")?;
            let converted = if crate::v1::kind(seed)? == "programIdValueNode" {
                node("programIdValueNode").build()
            } else {
                value(cx, at.at(seed), Some(seed_type))?
            };
            node(kind)
                .set("type", ty(cx, seed_type)?)
                .set("value", converted)
                .build()
        }
        "variablePdaSeedNode" => node(kind)
            .set("identifier", identifier(string(from, "name")?)?)
            .docs(from)?
            .set("type", ty(cx, seed_type)?)
            .build(),
        _ => return Err(unexpected(from, "a PDA seed")),
    })
}

/// v1 plugins have a name, and v2 plugins a namespace. The payload is theirs,
/// and is carried as it is.
pub(crate) fn plugin(from: &Value) -> Result<Value> {
    Ok(node("pluginNode")
        .set("namespace", namespace(string(from, "name")?)?)
        .set("payload", optional(from, "payload").cloned())
        .build())
}

pub(crate) fn discriminators<'a>(cx: &Context<'a>, at: Located<'a>) -> Result<Vec<Value>> {
    let discriminator = |from: &'a Value| {
        let kind = kind(from)?;
        Ok(match kind {
            "constantDiscriminatorNode" => node(kind)
                .copy(from, &["offset"])?
                .set(
                    "constant",
                    constant_value(cx, at.at(child(from, "constant")?))?,
                )
                .build(),
            "fieldDiscriminatorNode" => node(kind)
                .set("path", path(string(from, "name")?)?)
                .copy(from, &["offset"])?
                .build(),
            "sizeDiscriminatorNode" => node(kind).copy(from, &["size"])?.build(),
            _ => return Err(unexpected(from, "a discriminator")),
        })
    };
    list(at.node, "discriminators")?
        .iter()
        .map(discriminator)
        .collect()
}

/// A link, and the links it holds.
pub(crate) fn link(from: &Value) -> Result<Value> {
    let kind = kind(from)?;
    let parent = match kind {
        "programLinkNode" => None,
        "instructionAccountLinkNode" => Some("instruction"),
        "accountLinkNode" | "definedTypeLinkNode" | "instructionLinkNode" | "pdaLinkNode" => {
            Some("program")
        }
        _ => return Err(unexpected(from, "a link")),
    };
    let mut converted = node(kind).set("identifier", identifier(string(from, "name")?)?);
    if let Some(parent) = parent {
        let held = optional(from, parent).map(link).transpose()?;
        converted = converted.set(parent, held);
    }
    Ok(converted.build())
}

/// The display of a node, unless it is a number's: those changed, and are
/// converted with the number.
pub(crate) fn display(of: &Value) -> Result<Option<Value>> {
    let Some(from) = optional(of, "display") else {
        return Ok(None);
    };
    let kind = kind(from)?;
    let attributes: &[&str] = match kind {
        "enumVariantDisplayNode" => &["skipInnerData", "label"],
        "instructionAccountDisplayNode" => &["skip", "label"],
        "instructionDisplayNode" => &["intent", "interpolatedIntent"],
        "stringDisplayNode" => &["sliceStart", "sliceEnd"],
        "structFieldDisplayNode" => &["skip", "flatten", "label", "flattenPrefix"],
        _ => return Err(unexpected(from, "a display")),
    };
    Ok(Some(node(kind).copy(from, attributes)?.build()))
}
