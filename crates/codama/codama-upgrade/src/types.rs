//! Types. A v1 wrapper becomes a transform on the type it wraps, and a v1
//! number becomes an integer, a float, or a type saying what it counts.

use crate::definitions::{display, link};
use crate::v1::{
    child, invalid, kind, list, optional, string, unexpected, unwrap, Context, Located,
};
use crate::v2::{identifier, integer_string, node, Node};
use crate::values::{constant_value, value};
use crate::Result;
use serde_json::Value;

pub(crate) fn ty<'a>(cx: &Context<'a>, ty: Located<'a>) -> Result<Value> {
    cx.spend(1)?;
    let (inner, wrappers) = unwrap(ty.node)?;
    let converted = standalone_type(cx, ty.at(inner))?;
    with_transforms(converted, transforms(cx, ty, &wrappers)?)
}

/// A number where v2 takes only integers, such as a size prefix. What it said
/// about dates and durations is dropped.
fn integer_type<'a>(cx: &Context<'a>, ty: Located<'a>) -> Result<Value> {
    cx.spend(1)?;
    let (number, wrappers) = unwrap(ty.node)?;
    if kind(number)? != "numberTypeNode" || is_float(number)? {
        return Err(unexpected(number, "an integer"));
    }
    let converted = number_type(cx, ty.at(number), false)?;
    with_transforms(converted, transforms(cx, ty, &wrappers)?)
}

fn standalone_type<'a>(cx: &Context<'a>, at: Located<'a>) -> Result<Value> {
    let from = at.node;
    let kind = kind(from)?;
    let nested = |attribute| ty(cx, at.at(child(from, attribute)?));
    let integer = |attribute| integer_type(cx, at.at(child(from, attribute)?));
    let count = || count(cx, at.at(child(from, "count")?));
    Ok(match kind {
        "amountTypeNode" => {
            let decimals = from
                .get("decimals")
                .filter(|decimals| decimals.is_number())
                .ok_or_else(|| invalid(from, "decimals"))?;
            quantity_type(cx, at, decimals, optional(from, "unit"))?
        }
        "solAmountTypeNode" => quantity_type(cx, at, &9.into(), Some(&"SOL".into()))?,
        "dateTimeTypeNode" => date_time_type(cx, at)?,
        "numberTypeNode" => number_type(cx, at, true)?,
        "definedTypeLinkNode" => link(from)?,
        "bytesTypeNode" | "publicKeyTypeNode" => node(kind).build(),
        "arrayTypeNode" | "setTypeNode" => node(kind)
            .set("item", nested("item")?)
            .set("count", count()?)
            .build(),
        "mapTypeNode" => node(kind)
            .set("key", nested("key")?)
            .set("value", nested("value")?)
            .set("count", count()?)
            .build(),
        "booleanTypeNode" => node(kind).set("size", integer("size")?).build(),
        "enumTypeNode" => {
            let variants = list(from, "variants")?
                .iter()
                .map(|variant| enum_variant(cx, at.at(variant)))
                .collect::<Result<Vec<_>>>()?;
            node(kind)
                .set("variants", variants)
                .set("size", integer("size")?)
                .build()
        }
        "optionTypeNode" => node(kind)
            .copy(from, &["fixed"])?
            .set("item", nested("item")?)
            .set("prefix", integer("prefix")?)
            .build(),
        "remainderOptionTypeNode" => node(kind).set("item", nested("item")?).build(),
        "zeroableOptionTypeNode" => {
            let zero = optional(from, "zeroValue")
                .map(|zero| constant_value(cx, at.at(zero)))
                .transpose()?;
            node(kind)
                .set("item", nested("item")?)
                .set("zeroValue", zero)
                .build()
        }
        "stringTypeNode" => node(kind)
            .copy(from, &["encoding"])?
            .set("display", display(from)?)
            .build(),
        "structTypeNode" => {
            let fields = list(from, "fields")?
                .iter()
                .map(|field| struct_field(cx, at.at(field)))
                .collect::<Result<Vec<_>>>()?;
            node(kind).set("fields", fields).build()
        }
        "tupleTypeNode" => {
            let items = list(from, "items")?
                .iter()
                .map(|item| ty(cx, at.at(item)))
                .collect::<Result<Vec<_>>>()?;
            node(kind).set("items", items).build()
        }
        _ => return Err(unexpected(from, "a type")),
    })
}

fn struct_field<'a>(cx: &Context<'a>, at: Located<'a>) -> Result<Value> {
    let field = at.node;
    let field_type = at.at(child(field, "type")?);
    let default = optional(field, "defaultValue")
        .map(|default| value(cx, at.at(default), Some(field_type)))
        .transpose()?;
    Ok(node("structFieldTypeNode")
        .set("identifier", identifier(string(field, "name")?)?)
        .copy(field, &["defaultValueStrategy"])?
        .docs(field)?
        .set("type", ty(cx, field_type)?)
        .set("defaultValue", default)
        .set("display", display(field)?)
        .build())
}

/// The type of what an enum variant holds, if it holds anything.
pub(crate) fn variant_data(variant: &Value) -> Result<Option<&Value>> {
    match kind(variant)? {
        "enumEmptyVariantTypeNode" => Ok(None),
        "enumStructVariantTypeNode" => child(variant, "struct").map(Some),
        "enumTupleVariantTypeNode" => child(variant, "tuple").map(Some),
        _ => Err(unexpected(variant, "an enum variant")),
    }
}

fn enum_variant<'a>(cx: &Context<'a>, at: Located<'a>) -> Result<Value> {
    let variant = at.node;
    let data = variant_data(variant)?
        .map(|data| ty(cx, at.at(data)))
        .transpose()?;
    Ok(node("enumVariantTypeNode")
        .set("identifier", identifier(string(variant, "name")?)?)
        .copy(variant, &["discriminator"])?
        .set("data", data)
        .set("display", display(variant)?)
        .build())
}

fn count<'a>(cx: &Context<'a>, at: Located<'a>) -> Result<Value> {
    let kind = kind(at.node)?;
    Ok(match kind {
        "fixedCountNode" => node(kind).copy(at.node, &["value"])?.build(),
        "prefixedCountNode" => node(kind)
            .set(
                "prefix",
                integer_type(cx, at.at(child(at.node, "prefix")?))?,
            )
            .build(),
        "remainderCountNode" => node(kind).build(),
        _ => return Err(unexpected(at.node, "a count")),
    })
}

fn is_float(number: &Value) -> Result<bool> {
    Ok(matches!(string(number, "format")?, "f32" | "f64"))
}

/// An integer or a float with nothing said about what it counts.
fn plain_number(number: &Value) -> Result<Node> {
    let kind = if is_float(number)? {
        "floatTypeNode"
    } else {
        "integerTypeNode"
    };
    node(kind).copy(number, &["format", "endian"])
}

/// A v1 number. What v1 took for a way to show a date or a duration, v2 takes
/// for a type around the integer, which `allow_times` lets through.
fn number_type<'a>(cx: &Context<'a>, at: Located<'a>, allow_times: bool) -> Result<Value> {
    let number = at.node;
    let shown = optional(number, "display").map(|shown| at.at(shown));
    let shown_kind = shown.map(|shown| kind(shown.node)).transpose()?;
    let amount = shown.filter(|_| shown_kind == Some("amountNumberDisplayNode"));
    if is_float(number)? {
        // A float has a unit and no scale, and is no date.
        let unit = amount
            .map(|amount| unit_display(cx, amount))
            .transpose()?
            .flatten();
        return Ok(plain_number(number)?.set("display", unit).build());
    }
    let amount = amount
        .map(|amount| amount_display(cx, amount))
        .transpose()?
        .flatten();
    let integer = plain_number(number)?.set("display", amount).build();
    let times = match shown_kind {
        Some("dateTimeNumberDisplayNode") => "dateTimeTypeNode",
        Some("durationNumberDisplayNode") => "durationTypeNode",
        _ => return Ok(integer),
    };
    match shown {
        Some(shown) if allow_times => Ok(node(times)
            .copy(shown.node, &["ticksPerSecond"])?
            .set("number", integer)
            .build()),
        _ => Ok(integer),
    }
}

/// A v1 amount that states no decimals only has a unit.
fn amount_display<'a>(cx: &Context<'a>, at: Located<'a>) -> Result<Option<Value>> {
    let Some(decimals) = optional(at.node, "decimals") else {
        return unit_display(cx, at);
    };
    let decimals = match kind(decimals)? {
        "numberValueNode" => {
            let number = decimals.get("number").and_then(Value::as_number);
            let written = integer_string(number.ok_or_else(|| invalid(decimals, "number"))?)?;
            cx.spend(written.len())?;
            node("integerValueNode").set("value", written).build()
        }
        "injectedValueNode" => value(cx, at.at(decimals), None)?,
        _ => return Err(unexpected(decimals, "a number of decimals")),
    };
    Ok(Some(
        node("amountNumberDisplayNode")
            .set("decimals", decimals)
            .set("unit", unit(cx, at)?)
            .build(),
    ))
}

fn unit_display<'a>(cx: &Context<'a>, at: Located<'a>) -> Result<Option<Value>> {
    let unit = unit(cx, at)?;
    Ok(unit.map(|unit| node("unitNumberDisplayNode").set("unit", unit).build()))
}

fn unit<'a>(cx: &Context<'a>, at: Located<'a>) -> Result<Option<Value>> {
    let Some(unit) = optional(at.node, "unit") else {
        return Ok(None);
    };
    match kind(unit)? {
        "stringValueNode" | "injectedValueNode" => value(cx, at.at(unit), None).map(Some),
        _ => Err(unexpected(unit, "a unit")),
    }
}

/// An amount: a fixed point number, or an integer when it has no decimals. v2
/// scales only integers of a fixed size, so a `shortU16` keeps its decimals in
/// its display, and a float keeps only its unit.
fn quantity_type<'a>(
    cx: &Context<'a>,
    at: Located<'a>,
    decimals: &Value,
    unit: Option<&Value>,
) -> Result<Value> {
    let (number, wrappers) = quantity_number(at.node)?;
    let transforms = transforms(cx, at, &wrappers)?;
    let unit = unit
        .map(|unit| unit.as_str().ok_or_else(|| invalid(at.node, "unit")))
        .transpose()?;
    let plain = plain_number(number)?;
    let quantity = if is_float(number)? || decimals.as_f64() == Some(0.0) {
        plain.set("unit", unit)
    } else if string(number, "format")? == "shortU16" {
        let scale = decimals.as_number().map(integer_string).transpose()?;
        let unit = unit
            .filter(|unit| !unit.is_empty())
            .map(|unit| node("stringValueNode").set("string", unit).build());
        let scale = node("integerValueNode").set("value", scale).build();
        let display = node("amountNumberDisplayNode")
            .set("decimals", scale)
            .set("unit", unit)
            .build();
        plain.set("display", display)
    } else {
        node("fixedPointTypeNode")
            .set("scale", decimals.clone())
            .set("unit", unit)
            .set("number", plain.build())
    };
    Ok(quantity.set("transforms", transforms).build())
}

/// The number of a v1 amount or date, and its wrappers.
pub(crate) fn quantity_number(quantity: &Value) -> Result<(&Value, Vec<&Value>)> {
    let (number, wrappers) = unwrap(child(quantity, "number")?)?;
    if kind(number)? != "numberTypeNode" {
        return Err(unexpected(number, "a number"));
    }
    Ok((number, wrappers))
}

/// A v1 date. Its number says at most how many ticks a second has: any other
/// display is dropped. A float is no date in v2, and stays a float.
fn date_time_type<'a>(cx: &Context<'a>, at: Located<'a>) -> Result<Value> {
    let (number, wrappers) = quantity_number(at.node)?;
    let transforms = transforms(cx, at, &wrappers)?;
    let converted = number_type(cx, at.at(number), true)?;
    if matches!(
        converted["kind"].as_str(),
        Some("dateTimeTypeNode" | "floatTypeNode")
    ) {
        return with_transforms(converted, transforms);
    }
    Ok(node("dateTimeTypeNode")
        .set("number", plain_number(number)?.build())
        .set("transforms", transforms)
        .build())
}

/// The transforms of wrappers given outermost first: v2 lists the innermost
/// first.
fn transforms<'a>(cx: &Context<'a>, at: Located<'a>, wrappers: &[&'a Value]) -> Result<Vec<Value>> {
    wrappers
        .iter()
        .rev()
        .map(|wrapper| transform(cx, at.at(wrapper)))
        .collect()
}

fn transform<'a>(cx: &Context<'a>, at: Located<'a>) -> Result<Value> {
    cx.spend(1)?;
    let wrapper = at.node;
    let constants = |attribute| {
        list(wrapper, attribute)?
            .iter()
            .map(|constant| constant_value(cx, at.at(constant)))
            .collect::<Result<Vec<_>>>()
    };
    Ok(match kind(wrapper)? {
        "fixedSizeTypeNode" => node("fixedSizeTransformNode").copy(wrapper, &["size"])?,
        "hiddenPrefixTypeNode" => {
            node("hiddenPrefixTransformNode").set("prefix", constants("prefix")?)
        }
        "hiddenSuffixTypeNode" => {
            node("hiddenSuffixTransformNode").set("suffix", constants("suffix")?)
        }
        "postOffsetTypeNode" => {
            node("postOffsetTransformNode").copy(wrapper, &["offset", "strategy"])?
        }
        "preOffsetTypeNode" => {
            node("preOffsetTransformNode").copy(wrapper, &["offset", "strategy"])?
        }
        "sentinelTypeNode" => {
            let sentinel = constant_value(cx, at.at(child(wrapper, "sentinel")?))?;
            node("sentinelTransformNode").set("sentinel", sentinel)
        }
        "sizePrefixTypeNode" => {
            let prefix = integer_type(cx, at.at(child(wrapper, "prefix")?))?;
            node("sizePrefixTransformNode").set("prefix", prefix)
        }
        _ => return Err(unexpected(wrapper, "a wrapper")),
    }
    .build())
}

/// Adds transforms after those the type has, which apply first.
fn with_transforms(mut ty: Value, transforms: Vec<Value>) -> Result<Value> {
    if !transforms.is_empty() {
        match ty.get_mut("transforms").and_then(Value::as_array_mut) {
            Some(existing) => existing.extend(transforms),
            None => ty["transforms"] = transforms.into(),
        }
    }
    Ok(ty)
}
