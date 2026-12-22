//! What an IDL, or bytes, written to do harm get. Each runs on a stack the size
//! of a main thread's on Windows, where the window explains a transaction.

use codama_dynamic_codecs_v2::{get_node_codec, NodeCodec, Value};
use codama_dynamic_core::{get_linkables_from_node, DynamicError, DynamicResult, NodePath};
use codama_nodes::{NodeRef, RootNode};
use serde_json::{json, Value as Json};
use std::rc::Rc;
use std::time::{Duration, Instant};

/// Far more than any of these takes, in a debug build on a busy machine.
const LONG: Duration = Duration::from_secs(20);

fn on_a_main_threads_stack(run: impl FnOnce() + Send + 'static) {
    let start = Instant::now();
    std::thread::Builder::new()
        .stack_size(1024 * 1024)
        .spawn(run)
        .unwrap()
        .join()
        .unwrap();
    assert!(start.elapsed() < LONG, "took {:?}", start.elapsed());
}

/// Runs `check` with the codec of the first of these types.
fn with_codec(types: Vec<Json>, check: impl FnOnce(DynamicResult<NodeCodec>) + Send + 'static) {
    let types: Vec<Json> = types
        .into_iter()
        .enumerate()
        .map(|(index, ty)| {
            json!({ "kind": "definedTypeNode", "identifier": format!("t{index}"), "type": ty })
        })
        .collect();
    let root = json!({
        "kind": "rootNode", "standard": "codama", "version": "2.0.0",
        "program": {
            "kind": "programNode", "identifier": "p", "publicKey": "1111", "version": "1.0.0",
            "definedTypes": types,
        },
    });
    on_a_main_threads_stack(move || {
        let root: RootNode = serde_json::from_str(&root.to_string()).unwrap();
        let path = NodePath::from(vec![
            NodeRef::from(&root),
            NodeRef::from(&root.program),
            NodeRef::from(&root.program.defined_types[0]),
        ]);
        let linkables = Rc::new(get_linkables_from_node(&root));
        check(get_node_codec(&path, &linkables));
    });
}

fn link(index: usize) -> Json {
    json!({ "kind": "definedTypeLinkNode", "identifier": format!("t{index}") })
}

fn integer(format: &str) -> Json {
    json!({ "kind": "integerTypeNode", "format": format, "endian": "le" })
}

fn bytes_type() -> Json {
    json!({ "kind": "bytesTypeNode" })
}

fn structure(fields: Vec<(&str, Json)>) -> Json {
    let fields = fields
        .into_iter()
        .map(|(name, ty)| json!({ "kind": "structFieldTypeNode", "identifier": name, "type": ty }));
    json!({ "kind": "structTypeNode", "fields": fields.collect::<Vec<_>>() })
}

fn list(kind: &str, item: Json, count: Json) -> Json {
    json!({ "kind": kind, "item": item, "count": count })
}

fn prefixed(format: &str) -> Json {
    json!({ "kind": "prefixedCountNode", "prefix": integer(format) })
}

fn fixed(count: u64) -> Json {
    json!({ "kind": "fixedCountNode", "value": count })
}

fn remainder() -> Json {
    json!({ "kind": "remainderCountNode" })
}

fn option(item: Json) -> Json {
    json!({ "kind": "optionTypeNode", "item": item, "prefix": integer("u8") })
}

fn transformed(mut ty: Json, transforms: Vec<Json>) -> Json {
    ty["transforms"] = json!(transforms);
    ty
}

fn size_prefix() -> Json {
    json!({ "kind": "sizePrefixTransformNode", "prefix": integer("u32") })
}

fn constant(ty: Json, value: Json) -> Json {
    json!({ "kind": "constantValueNode", "type": ty, "value": value })
}

fn hex(data: &str) -> Json {
    constant(
        bytes_type(),
        json!({ "kind": "bytesValueNode", "data": data, "encoding": "base16" }),
    )
}

fn hidden(constants: Vec<Json>) -> Json {
    json!({ "kind": "hiddenPrefixTransformNode", "prefix": constants })
}

fn offset(kind: &str, offset: i64, strategy: &str) -> Json {
    json!({ "kind": kind, "offset": offset, "strategy": strategy })
}

#[track_caller]
fn too_deep<T: std::fmt::Debug>(result: DynamicResult<T>) {
    fn inner(error: &DynamicError) -> &DynamicError {
        match error {
            DynamicError::Field { source, .. } => inner(source),
            error => error,
        }
    }
    let error = result.expect_err("it goes too deep");
    assert!(
        matches!(
            inner(&error),
            DynamicError::ValueTooDeep(_) | DynamicError::TypeTooDeep(_)
        ),
        "{error}"
    );
}

#[track_caller]
fn too_much<T: std::fmt::Debug>(result: DynamicResult<T>) {
    let error = result.expect_err("it takes too much work");
    assert!(
        matches!(
            error,
            DynamicError::TooMuchWork | DynamicError::TypeTooLarge(_)
        ),
        "{error}"
    );
}

/// Every kind of type that can hold itself, read as deep as its bytes say.
#[test]
fn bytes_do_not_decide_how_deep_a_value_goes() {
    let enumeration = json!({ "kind": "enumTypeNode", "size": integer("u8"), "variants": [
        { "kind": "enumVariantTypeNode", "identifier": "end" },
        { "kind": "enumVariantTypeNode", "identifier": "more", "data": link(0) },
    ]});
    let map = json!({
        "kind": "mapTypeNode", "key": integer("u8"), "value": link(0), "count": prefixed("u8"),
    });
    let kept = |ty: Json| {
        transformed(
            ty,
            vec![
                offset("preOffsetTransformNode", 0, "relative"),
                offset("postOffsetTransformNode", 0, "relative"),
                hidden(vec![]),
            ],
        )
    };
    for ty in [
        option(link(0)),
        structure(vec![("next", option(link(0)))]),
        structure(vec![(
            "next",
            json!({
                "kind": "tupleTypeNode", "items": [option(structure(vec![("next", link(0))]))],
            }),
        )]),
        list("arrayTypeNode", link(0), prefixed("u8")),
        list("setTypeNode", link(0), prefixed("u8")),
        list(
            "arrayTypeNode",
            kept(structure(vec![("next", link(0))])),
            prefixed("u8"),
        ),
        kept(option(kept(link(0)))),
        map,
        enumeration,
    ] {
        with_codec(vec![ty], |codec| {
            let codec = codec.unwrap();
            for byte in [1, 2, 3] {
                if let Ok(value) = codec.decode(&vec![byte; 1 << 20]) {
                    panic!("read {value:?}");
                }
            }
            too_deep(codec.decode(&vec![1; 1 << 20]));
            // A few levels are a value like any other.
            let mut bytes = vec![1; 8];
            bytes.extend([0; 8]);
            let value = codec.decode(&bytes).unwrap();
            let written = codec.encode(&value).unwrap();
            assert_eq!(written, bytes[..written.len()]);
        });
    }
}

#[test]
fn a_value_is_written_no_deeper_than_it_is_read() {
    with_codec(vec![option(link(0))], |codec| {
        let codec = codec.unwrap();
        let nested = |levels| {
            (0..levels).fold(Value::Option(None), |value, _| {
                Value::Option(Some(Box::new(value)))
            })
        };
        codec.encode(&nested(30)).unwrap();
        too_deep(codec.encode(&nested(1_000)));
    });
    // Each level is measured, then written on its own.
    let sized = transformed(option(link(0)), vec![size_prefix()]);
    with_codec(vec![sized], |codec| {
        let codec = codec.unwrap();
        let nested = (0..1_000).fold(Value::Option(None), |value, _| {
            Value::Option(Some(Box::new(value)))
        });
        too_deep(codec.encode(&nested));
    });
}

/// Such a type gets a codec, as only its bytes say that it does not end.
#[test]
fn a_type_without_end_can_be_neither_read_nor_written() {
    for types in [
        vec![link(0)],
        vec![link(1), link(0)],
        vec![structure(vec![("next", link(0))])],
        vec![json!({ "kind": "tupleTypeNode", "items": [link(0), link(0)] })],
        vec![list("arrayTypeNode", link(0), fixed(2))],
    ] {
        with_codec(types, |codec| {
            let codec = codec.unwrap();
            codec.decode(&[1; 64]).unwrap_err();
            let mut value = Value::from(1u8);
            for _ in 0..300 {
                value = Value::struct_from([("next".to_string(), value)]);
            }
            codec.encode(&value).unwrap_err();
        });
    }
}

#[test]
fn a_chain_of_types_is_followed_up_to_the_limit() {
    for links in [10_000, 70] {
        let mut types: Vec<Json> = (1..=links).map(link).collect();
        types.push(integer("u8"));
        with_codec(types, |codec| too_deep(codec));
    }
    // The deepest one that is.
    let mut types: Vec<Json> = (1..60)
        .map(|next| structure(vec![("a", link(next))]))
        .collect();
    types.truncate(30);
    types.push(integer("u8"));
    with_codec(types, |codec| {
        let codec = codec.unwrap();
        let value = codec.decode(&[7]).unwrap();
        assert_eq!(codec.encode(&value).unwrap(), [7]);
    });
    let doubling = (1..25)
        .map(|next| structure(vec![("a", link(next)), ("b", link(next))]))
        .chain([integer("u8")])
        .collect();
    with_codec(doubling, |codec| too_much(codec));
}

#[test]
fn many_transforms_count_as_depth() {
    let many = transformed(integer("u8"), vec![hidden(vec![]); 10_000]);
    with_codec(vec![many], |codec| too_deep(codec));
    let some = transformed(bytes_type(), vec![size_prefix(); 60]);
    with_codec(vec![some], |codec| {
        let codec = codec.unwrap();
        let written = codec.encode(&Value::Bytes(vec![7])).unwrap();
        assert_eq!(written.len(), 60 * 4 + 1);
        assert_eq!(codec.decode(&written).unwrap(), Value::Bytes(vec![7]));
    });
}

#[test]
fn a_list_of_nothing_is_not_read_for_ever() {
    let nothing = || structure(vec![]);
    for (ty, bytes) in [
        (
            list("arrayTypeNode", nothing(), prefixed("u32")),
            vec![255; 4],
        ),
        (
            list("setTypeNode", nothing(), prefixed("u64")),
            vec![255; 8],
        ),
        (
            list("arrayTypeNode", nothing(), fixed(u64::from(u32::MAX))),
            vec![],
        ),
        // Items that hold a thousand of their own, and those a thousand.
        (
            list(
                "arrayTypeNode",
                list(
                    "arrayTypeNode",
                    list("arrayTypeNode", nothing(), fixed(1_000)),
                    fixed(1_000),
                ),
                fixed(1_000),
            ),
            vec![],
        ),
    ] {
        with_codec(vec![ty], move |codec| {
            too_much(codec.and_then(|codec| codec.decode(&bytes)));
        });
    }
    for item in [
        bytes_type(),
        option(nothing()),
        json!({ "kind": "remainderOptionTypeNode", "item": nothing() }),
    ] {
        // An item may take no bytes only once, at the end.
        let ty = list("arrayTypeNode", item, remainder());
        with_codec(vec![ty], |codec| {
            let _ = codec.map(|codec| codec.decode(&[0; 4_096]));
        });
    }
}

#[test]
fn a_length_past_the_end_takes_no_memory() {
    let huge = json!({ "kind": "fixedSizeTransformNode", "size": u32::MAX });
    for (ty, bytes) in [
        (transformed(bytes_type(), vec![huge.clone()]), vec![1; 64]),
        (transformed(bytes_type(), vec![huge; 3]), vec![1; 64]),
        (
            transformed(bytes_type(), vec![size_prefix()]),
            vec![255; 64],
        ),
        (
            list("arrayTypeNode", integer("u8"), prefixed("u64")),
            vec![255; 64],
        ),
        (
            list("arrayTypeNode", integer("u8"), fixed(u64::from(u32::MAX))),
            vec![1; 64],
        ),
        (
            transformed(
                integer("u8"),
                vec![offset("postOffsetTransformNode", i64::from(i32::MAX), "padded"); 3],
            ),
            vec![1; 64],
        ),
    ] {
        with_codec(vec![ty], move |codec| {
            let codec = codec.unwrap();
            codec.decode(&bytes).unwrap_err();
            for value in [Value::Bytes(vec![1]), Value::from(1u8)] {
                assert!(codec.encode(&value).map_or(0, |bytes| bytes.len()) < 10);
            }
        });
    }
}

#[test]
fn the_same_bytes_are_not_read_over_and_over() {
    // Each item reads the whole input, then goes back to its first byte.
    let whole = transformed(
        list("arrayTypeNode", integer("u8"), remainder()),
        vec![offset("postOffsetTransformNode", 0, "preOffset")],
    );
    let ty = list("arrayTypeNode", whole, fixed(1_000_000));
    with_codec(vec![ty], |codec| {
        too_much(codec.unwrap().decode(&[1; 10_000]));
    });
    let whole = transformed(
        bytes_type(),
        vec![offset("postOffsetTransformNode", 0, "preOffset")],
    );
    let ty = list("arrayTypeNode", whole, fixed(1_000_000));
    with_codec(vec![ty], |codec| {
        too_much(codec.unwrap().decode(&vec![1; 1 << 20]));
    });
    // A sentinel looked for by each item, which is only at the end.
    let ended = transformed(
        structure(vec![]),
        vec![
            json!({ "kind": "sentinelTransformNode", "sentinel": hex("ffff") }),
            offset("postOffsetTransformNode", 0, "preOffset"),
        ],
    );
    let ty = list("arrayTypeNode", ended, fixed(1_000_000));
    with_codec(vec![ty], |codec| {
        let mut bytes = vec![1; 1 << 20];
        bytes.extend([255, 255]);
        too_much(codec.unwrap().decode(&bytes));
    });
}

#[test]
fn an_offset_leads_nowhere_outside() {
    for kind in ["preOffsetTransformNode", "postOffsetTransformNode"] {
        for strategy in ["relative", "absolute", "padded", "preOffset"] {
            if (kind, strategy) == ("preOffsetTransformNode", "preOffset") {
                continue;
            }
            for by in [i64::from(i32::MIN), -9, 9, i64::from(i32::MAX)] {
                let ty = transformed(integer("u16"), vec![offset(kind, by, strategy)]);
                with_codec(vec![ty], move |codec| {
                    let Ok(codec) = codec else { return };
                    let _ = codec.encode(&Value::from(1u8));
                    if let Ok((_, end)) = codec.read(&[1; 8], 3) {
                        assert!(end <= 8, "{kind} {strategy} {by}: {end}");
                    }
                });
            }
        }
    }
}

#[test]
fn constants_are_worked_out_within_a_limit() {
    // A constant whose type hides a constant, whose type hides another.
    let nested = (1..200)
        .map(|next| {
            let inner = constant(
                link(next),
                json!({ "kind": "integerValueNode", "value": "1" }),
            );
            transformed(integer("u8"), vec![hidden(vec![inner])])
        })
        .chain([integer("u8")])
        .collect();
    with_codec(nested, |codec| too_deep(codec));
    let doubling = (1..50)
        .map(|next| {
            let inner = constant(
                link(next),
                json!({ "kind": "integerValueNode", "value": "1" }),
            );
            transformed(integer("u8"), vec![hidden(vec![inner.clone(), inner])])
        })
        .chain([integer("u8")])
        .collect();
    with_codec(doubling, |codec| {
        codec.unwrap_err();
    });
    // One that is of the type it is in.
    let own = constant(link(0), json!({ "kind": "integerValueNode", "value": "1" }));
    with_codec(
        vec![transformed(integer("u8"), vec![hidden(vec![own])])],
        |codec| {
            codec.unwrap_err();
        },
    );
    // Reading base58 takes the square of its length.
    let long =
        json!({ "kind": "bytesValueNode", "data": "z".repeat(1 << 20), "encoding": "base58" });
    let ty = transformed(
        integer("u8"),
        vec![hidden(vec![constant(bytes_type(), long)])],
    );
    with_codec(vec![ty], |codec| too_much(codec));
}

#[test]
fn a_default_is_worked_out_within_a_limit() {
    let field = |ty: Json, default: Json| {
        json!({ "kind": "structTypeNode", "fields": [{
            "kind": "structFieldTypeNode", "identifier": "a", "type": ty, "defaultValue": default,
        }]})
    };
    let empty = || json!({ "kind": "structValueNode", "fields": [] });
    let none = || Value::struct_from([]);

    // A default that is a constant of the very struct it is a default of.
    let own = field(bytes_type(), constant(link(0), empty()));
    with_codec(vec![own], move |codec| {
        too_deep(codec.unwrap().encode(&none()));
    });
    // A default that leaves out the same field again, one struct further in.
    let again = field(link(0), empty());
    with_codec(vec![again], move |codec| {
        too_deep(codec.unwrap().encode(&none()));
    });
    // Each default is written twice by the one around it.
    let doubling = (1..60)
        .map(|next| {
            let part = constant(link(next), empty());
            let parts = json!({ "kind": "arrayValueNode", "items": [part.clone(), part] });
            field(list("arrayTypeNode", bytes_type(), prefixed("u8")), parts)
        })
        .chain([structure(vec![])])
        .collect();
    with_codec(doubling, move |codec| {
        codec.unwrap().encode(&none()).unwrap_err();
    });
    // A default as large as a file, in every item of a list.
    let large =
        json!({ "kind": "bytesValueNode", "data": "00".repeat(1 << 18), "encoding": "base16" });
    let ty = list("arrayTypeNode", field(bytes_type(), large), prefixed("u32"));
    with_codec(vec![ty], move |codec| {
        let items = Value::Array(vec![none(); 10_000]);
        codec.unwrap().encode(&items).unwrap_err();
    });
}

#[test]
fn sets_in_sets_are_written_within_a_limit() {
    // Each item is written once to tell it from the others, at every level.
    let ty = list("setTypeNode", link(0), prefixed("u8"));
    with_codec(vec![ty], |codec| {
        let codec = codec.unwrap();
        let nested =
            |levels| (0..levels).fold(Value::Set(vec![]), |value, _| Value::Set(vec![value]));
        codec.encode(&nested(10)).unwrap();
        codec.encode(&nested(60)).unwrap_err();
    });
}
