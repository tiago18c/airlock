//! Values. v2 tells integers from floats, so a v1 number needs the type it is
//! a value of.

use crate::definitions::link;
use crate::types::{quantity_number, ty, variant_data};
use crate::v1::{child, invalid, kind, list, optional, string, unexpected, Context, Located};
use crate::v2::{decimal_string, identifier, integer_string, is_integer, node};
use crate::Result;
use serde_json::Value;

/// Converts a value, given the type it is a value of, if that is known. With no
/// type, a whole number is an integer.
pub(crate) fn value<'a>(
    cx: &Context<'a>,
    at: Located<'a>,
    typed: Option<Located<'a>>,
) -> Result<Value> {
    cx.spend(1)?;
    let from = at.node;
    let kind = kind(from)?;
    let nested = |item: &'a Value, item_type| value(cx, at.at(item), item_type);
    // The type inside the value's type, when that is one of `kinds`.
    let inside = |kinds: &[&str], attribute| -> Result<Option<Located<'a>>> {
        Ok(match cx.resolve_type(typed)? {
            Some(ty) if kinds.contains(&crate::v1::kind(ty.node)?) => {
                Some(ty.at(child(ty.node, attribute)?))
            }
            _ => None,
        })
    };
    Ok(match kind {
        "arrayValueNode" | "setValueNode" => {
            let item_type = inside(&["arrayTypeNode", "setTypeNode"], "item")?;
            let items = list(from, "items")?
                .iter()
                .map(|item| nested(item, item_type))
                .collect::<Result<Vec<_>>>()?;
            node(kind).set("items", items).build()
        }
        "booleanValueNode" => node(kind).copy(from, &["boolean"])?.build(),
        "bytesValueNode" => node(kind).copy(from, &["data", "encoding"])?.build(),
        "constantValueNode" => constant_value(cx, at)?,
        "enumValueNode" => enum_value(cx, at)?,
        "injectedValueNode" => {
            let fallback = optional(from, "fallback")
                .map(|fallback| nested(fallback, typed))
                .transpose()?;
            node(kind)
                .set("key", identifier(string(from, "key")?)?)
                .set("fallback", fallback)
                .build()
        }
        "mapValueNode" => {
            let key_type = inside(&["mapTypeNode"], "key")?;
            let value_type = inside(&["mapTypeNode"], "value")?;
            let entries = list(from, "entries")?
                .iter()
                .map(|entry| {
                    Ok(node("mapEntryValueNode")
                        .set("key", nested(child(entry, "key")?, key_type)?)
                        .set("value", nested(child(entry, "value")?, value_type)?)
                        .build())
                })
                .collect::<Result<Vec<_>>>()?;
            node(kind).set("entries", entries).build()
        }
        "noneValueNode" => node(kind).build(),
        "numberValueNode" => number_value(cx, from, typed)?,
        "publicKeyValueNode" => {
            let name = optional(from, "identifier")
                .map(|_| string(from, "identifier"))
                .transpose()?
                .filter(|name| !name.is_empty())
                .map(identifier)
                .transpose()?;
            node(kind)
                .copy(from, &["publicKey"])?
                .set("identifier", name)
                .build()
        }
        "someValueNode" => {
            let options = [
                "optionTypeNode",
                "remainderOptionTypeNode",
                "zeroableOptionTypeNode",
            ];
            let item = nested(child(from, "value")?, inside(&options, "item")?)?;
            node(kind).set("value", item).build()
        }
        "stringValueNode" => node(kind).copy(from, &["string"])?.build(),
        "structValueNode" => struct_value(cx, at, typed)?,
        "tupleValueNode" => {
            let tuple = cx.resolve_type(typed)?;
            let types = match tuple {
                Some(tuple) if crate::v1::kind(tuple.node)? == "tupleTypeNode" => {
                    list(tuple.node, "items")?
                }
                _ => &[],
            };
            let items = list(from, "items")?
                .iter()
                .enumerate()
                .map(|(index, item)| {
                    let item_type = tuple.zip(types.get(index)).map(|(tuple, ty)| tuple.at(ty));
                    nested(item, item_type)
                })
                .collect::<Result<Vec<_>>>()?;
            node(kind).set("items", items).build()
        }
        _ => return Err(unexpected(from, "a value")),
    })
}

fn struct_value<'a>(
    cx: &Context<'a>,
    at: Located<'a>,
    typed: Option<Located<'a>>,
) -> Result<Value> {
    let ty = cx.resolve_type(typed)?;
    let fields = list(at.node, "fields")?
        .iter()
        .map(|field| {
            let name = string(field, "name")?;
            let field_type = ty
                .map(|ty| struct_field_type(cx, ty, name))
                .transpose()?
                .flatten();
            let converted = value(cx, at.at(child(field, "value")?), field_type)?;
            Ok(node("structFieldValueNode")
                .set("identifier", identifier(name)?)
                .set("value", converted)
                .build())
        })
        .collect::<Result<Vec<_>>>()?;
    Ok(node("structValueNode").set("fields", fields).build())
}

/// The type of a struct's field, given the resolved type of the struct.
pub(crate) fn struct_field_type<'a>(
    cx: &Context<'a>,
    ty: Located<'a>,
    name: &str,
) -> Result<Option<Located<'a>>> {
    if kind(ty.node)? != "structTypeNode" {
        return Ok(None);
    }
    named(cx, list(ty.node, "fields")?, name)?
        .map(|field| Ok(ty.at(child(field, "type")?)))
        .transpose()
}

/// The first node of that name.
pub(crate) fn named<'a>(
    cx: &Context<'a>,
    nodes: &'a [Value],
    name: &str,
) -> Result<Option<&'a Value>> {
    let index = nodes
        .iter()
        .position(|node| node.get("name").and_then(Value::as_str) == Some(name));
    cx.spend(index.unwrap_or(nodes.len()))?;
    Ok(index.map(|index| &nodes[index]))
}

/// A constant states its own type.
pub(crate) fn constant_value<'a>(cx: &Context<'a>, at: Located<'a>) -> Result<Value> {
    if kind(at.node)? != "constantValueNode" {
        return Err(unexpected(at.node, "a constant"));
    }
    let constant_type = at.at(child(at.node, "type")?);
    let constant = value(cx, at.at(child(at.node, "value")?), Some(constant_type))?;
    Ok(node("constantValueNode")
        .set("type", ty(cx, constant_type)?)
        .set("value", constant)
        .build())
}

fn number_value<'a>(cx: &Context<'a>, from: &Value, typed: Option<Located<'a>>) -> Result<Value> {
    let number = from
        .get("number")
        .and_then(Value::as_number)
        .ok_or_else(|| invalid(from, "number"))?;
    let float = match cx.resolve_type(typed)? {
        Some(ty) => is_float_type(ty.node)?,
        None => false,
    };
    let (kind, written) = if float || !is_integer(number) {
        ("floatValueNode", decimal_string(number)?)
    } else {
        ("integerValueNode", integer_string(number)?)
    };
    // `1e308` is five characters, and 309 written out.
    cx.spend(written.len())?;
    Ok(node(kind).set("value", written).build())
}

fn is_float_type(ty: &Value) -> Result<bool> {
    let number = match kind(ty)? {
        "numberTypeNode" => ty,
        "amountTypeNode" | "dateTimeTypeNode" | "solAmountTypeNode" => quantity_number(ty)?.0,
        _ => return Ok(false),
    };
    Ok(matches!(string(number, "format")?, "f32" | "f64"))
}

/// An enum value names its enum by a link. What it holds is typed by the
/// variant.
fn enum_value<'a>(cx: &Context<'a>, at: Located<'a>) -> Result<Value> {
    let from = at.node;
    let variant = string(from, "variant")?;
    let enum_link = at.at(child(from, "enum")?);
    let data = optional(from, "value")
        .map(|data| {
            let data_type = variant_type(cx, enum_link, variant)?;
            value(cx, at.at(data), data_type)
        })
        .transpose()?;
    Ok(node("enumValueNode")
        .set("variant", identifier(variant)?)
        .set("enum", link(enum_link.node)?)
        .set("value", data)
        .build())
}

fn variant_type<'a>(
    cx: &Context<'a>,
    enum_link: Located<'a>,
    variant: &str,
) -> Result<Option<Located<'a>>> {
    let Some(defined) = cx.linked_type(enum_link) else {
        return Ok(None);
    };
    let defined_type = defined.at(child(defined.node, "type")?);
    let Some(ty) = cx.resolve_type(Some(defined_type))? else {
        return Ok(None);
    };
    if kind(ty.node)? != "enumTypeNode" {
        return Ok(None);
    }
    let Some(variant) = named(cx, list(ty.node, "variants")?, variant)? else {
        return Ok(None);
    };
    Ok(variant_data(variant)?.map(|data| ty.at(data)))
}
