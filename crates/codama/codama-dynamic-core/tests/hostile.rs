//! What an IDL written to do harm gets. Each runs on a stack the size of a main
//! thread's on Windows, where the window explains a transaction.

use codama_dynamic_core::{
    get_linkables_from_node, resolve_type_path, DynamicError, NodePath, ProvidedScope,
    ResolveTypePathOptions, MAX_RESOLVED_DEPTH, MAX_RESOLVED_NODES, MAX_TYPE_DEPTH,
};
use codama_nodes::{
    InjectedValueNode, InstructionNode, NodeRef, ProvidedNode, RootNode, ValueNode,
};
use serde_json::{json, Value};

fn on_a_main_threads_stack(run: impl FnOnce() + Send + 'static) {
    std::thread::Builder::new()
        .stack_size(1024 * 1024)
        .spawn(run)
        .unwrap()
        .join()
        .unwrap();
}

fn root(defined_types: Vec<Value>) -> RootNode {
    serde_json::from_str(
        &json!({
            "kind": "rootNode", "standard": "codama", "version": "2.0.0",
            "program": {
                "kind": "programNode", "identifier": "p", "publicKey": "1111", "version": "1.0.0",
                "definedTypes": defined_types,
            },
        })
        .to_string(),
    )
    .unwrap()
}

fn link(name: &str) -> Value {
    json!({ "kind": "definedTypeLinkNode", "identifier": name })
}

fn defined(name: &str, ty: Value) -> Value {
    json!({ "kind": "definedTypeNode", "identifier": name, "type": ty })
}

fn structure(field: &str, ty: Value) -> Value {
    json!({ "kind": "structTypeNode", "fields": [
        { "kind": "structFieldTypeNode", "identifier": field, "type": ty },
    ]})
}

/// Resolves a path from the type of the first defined type.
fn resolve(root: &RootNode, path: &str) -> Result<String, DynamicError> {
    let first = &root.program.defined_types[0];
    let source = NodePath::from(vec![
        NodeRef::from(root),
        NodeRef::from(&root.program),
        NodeRef::from(first),
        NodeRef::from(&*first.r#type),
    ]);
    let linkables = get_linkables_from_node(root);
    let path = path.parse().unwrap();
    resolve_type_path(
        &source,
        &path,
        &linkables,
        ResolveTypePathOptions::default(),
    )
    .map(|path| path.to_string())
}

/// `t0` leads to a struct with a field `a` through that many links.
fn chain(links: usize) -> RootNode {
    let mut types: Vec<Value> = (0..links)
        .map(|index| defined(&format!("t{index}"), link(&format!("t{}", index + 1))))
        .collect();
    types.push(defined(
        &format!("t{links}"),
        structure("a", json!({ "kind": "publicKeyTypeNode" })),
    ));
    root(types)
}

#[test]
fn a_path_follows_links_up_to_the_limit() {
    let end = |links| format!("t{links}.[structTypeNode].[structFieldTypeNode]a");
    assert!(resolve(&chain(0), "a").unwrap().ends_with(&end(0)));
    assert!(resolve(&chain(MAX_TYPE_DEPTH), "a")
        .unwrap()
        .ends_with(&end(MAX_TYPE_DEPTH)));
    on_a_main_threads_stack(|| {
        for links in [MAX_TYPE_DEPTH + 1, 5_000] {
            let error = resolve(&chain(links), "a").unwrap_err();
            assert!(matches!(error, DynamicError::TypeTooDeep(_)), "{error}");
        }
    });
}

#[test]
fn a_path_through_types_that_link_to_themselves_ends() {
    let circle = root(vec![defined("a", link("b")), defined("b", link("a"))]);
    assert!(matches!(
        resolve(&circle, "x"),
        Err(DynamicError::TypeTooDeep(_))
    ));

    // A struct that holds itself is a type like any other, one field at a time.
    let node = root(vec![defined("node", structure("next", link("node")))]);
    let path = |segments: usize| vec!["next"; segments].join(".");
    resolve(&node, &path(MAX_TYPE_DEPTH)).unwrap();
    assert!(matches!(
        resolve(&node, &path(MAX_TYPE_DEPTH + 1)),
        Err(DynamicError::TypeTooDeep(_))
    ));
}

#[test]
fn a_path_that_leads_nowhere_is_an_error_of_the_tree() {
    for (types, path) in [
        (vec![defined("a", link("gone"))], "x"),
        (vec![defined("a", structure("b", link("gone")))], "b.c"),
        (
            vec![defined(
                "a",
                structure("b", json!({ "kind": "publicKeyTypeNode" })),
            )],
            "c",
        ),
        (
            vec![defined(
                "a",
                structure("b", json!({ "kind": "publicKeyTypeNode" })),
            )],
            "[0]",
        ),
    ] {
        let error = resolve(&root(types), path).unwrap_err();
        assert!(matches!(error, DynamicError::Codama(_)), "{path}: {error}");
    }
}

fn inject(key: &str) -> Value {
    json!({ "kind": "injectedValueNode", "key": key })
}

fn array(items: usize, item: Value) -> Value {
    json!({ "kind": "arrayValueNode", "items": vec![item; items] })
}

fn provide(value: Value) -> Vec<ProvidedNode> {
    let node = json!({ "kind": "providedNode", "identifier": "k", "node": value });
    vec![serde_json::from_str(&node.to_string()).unwrap()]
}

fn resolved(
    frames: &[Vec<ProvidedNode>],
    node: &ValueNode,
) -> Result<Option<ValueNode>, DynamicError> {
    ProvidedScope::new(frames.iter().map(Vec::as_slice)).resolve(node)
}

#[test]
fn a_value_that_multiplies_at_each_level_is_refused() {
    on_a_main_threads_stack(|| {
        let key: ValueNode = InjectedValueNode::new("k").into();
        let nested = |levels: usize| {
            let mut frames = vec![provide(json!({ "kind": "noneValueNode" }))];
            frames.extend((0..levels).map(|_| provide(array(10, inject("k")))));
            frames
        };
        let value = resolved(&nested(3), &key).unwrap().unwrap();
        let written = serde_json::to_string(&value).unwrap();
        assert_eq!(written.matches("noneValueNode").count(), 1_000);

        // Upstream would write ten times more for each: 10^12 nodes here.
        for levels in [4, 12] {
            let error = resolved(&nested(levels), &key).unwrap_err();
            assert!(matches!(error, DynamicError::ProvidedValueTooLarge(_)));
        }

        // Or once for each of many injections in one value.
        let frames = [provide(array(1_000, json!({ "kind": "noneValueNode" })))];
        let many: ValueNode = serde_json::from_str(&array(1_000, inject("k")).to_string()).unwrap();
        assert!(matches!(
            resolved(&frames, &many),
            Err(DynamicError::ProvidedValueTooLarge(_))
        ));
    });
}

#[test]
fn an_injection_that_is_looked_for_again_and_again_is_refused() {
    // Each frame looks for the key around it, and then for each fallback.
    let fallbacks = |levels: usize| {
        (0..levels).fold(
            inject("k"),
            |fallback, _| json!({ "kind": "injectedValueNode", "key": "k", "fallback": fallback }),
        )
    };
    let frames: Vec<_> = (0..7).map(|_| provide(fallbacks(3))).collect();
    let error = resolved(&frames, &InjectedValueNode::new("k").into()).unwrap_err();
    assert!(matches!(error, DynamicError::ProvidedValueTooLarge(_)));
}

#[test]
fn a_value_nests_up_to_the_limit() {
    on_a_main_threads_stack(|| {
        let key: ValueNode = InjectedValueNode::new("k").into();
        // Two levels each: the injection, and the list it is replaced with.
        let nested = |levels: usize| {
            let mut frames = vec![provide(json!({ "kind": "noneValueNode" }))];
            frames.extend((1..levels).map(|_| provide(array(1, inject("k")))));
            frames
        };
        let deepest = MAX_RESOLVED_DEPTH / 2;
        assert!(resolved(&nested(deepest), &key).unwrap().is_some());
        for levels in [deepest + 1, 2_000] {
            let error = resolved(&nested(levels), &key).unwrap_err();
            assert!(matches!(error, DynamicError::ProvidedValueTooDeep(_)));
        }
    });
}

#[test]
fn an_injection_resolves_as_upstream_says() {
    let number = |value: &str| json!({ "kind": "integerValueNode", "value": value });
    let or = |value: Value| json!({ "kind": "injectedValueNode", "key": "k", "fallback": value });
    let value = |json: &Value| serde_json::from_str::<ValueNode>(&json.to_string()).unwrap();
    let key = value(&inject("k"));

    // The innermost wins, and one that provides itself takes the one around it.
    let frames = [provide(number("1")), provide(number("2"))];
    assert_eq!(resolved(&frames, &key).unwrap(), Some(value(&number("2"))));
    let frames = [provide(number("1")), provide(inject("k"))];
    assert_eq!(resolved(&frames, &key).unwrap(), Some(value(&number("1"))));

    // The fallback is for a key nobody provides, or that leads nowhere.
    assert_eq!(
        resolved(&[], &value(&or(number("3")))).unwrap(),
        Some(value(&number("3")))
    );
    let frames = [provide(inject("k"))];
    assert_eq!(
        resolved(&frames, &value(&or(number("3")))).unwrap(),
        Some(value(&number("3")))
    );

    // One that is missing takes the value that holds it along.
    assert_eq!(resolved(&[], &key).unwrap(), None);
    assert_eq!(resolved(&[], &value(&array(2, inject("k")))).unwrap(), None);
    let error = ProvidedScope::default()
        .resolve_or_err::<ValueNode>(&key)
        .unwrap_err();
    assert!(matches!(error, DynamicError::Codama(_)));
}

#[test]
fn the_scope_follows_the_instructions_a_walk_enters() {
    let number: ValueNode =
        serde_json::from_str(r#"{"kind":"integerValueNode","value":"1"}"#).unwrap();
    let key: ValueNode = InjectedValueNode::new("k").into();
    let provides = provide(json!({ "kind": "integerValueNode", "value": "1" }));

    let scope = ProvidedScope::default();
    scope.push(&provides);
    assert!(scope.get(&"k".into()).is_some());
    assert_eq!(scope.resolve(&key).unwrap(), Some(number.clone()));
    scope.pop();
    assert_eq!(scope.resolve::<ValueNode>(&key).unwrap(), None);

    let instruction = InstructionNode {
        identifier: "i".into(),
        provides: provides.clone(),
        ..InstructionNode::default()
    };
    let path = NodePath::from(vec![NodeRef::from(&instruction)]);
    let scope = ProvidedScope::from_path(&path);
    assert_eq!(scope.resolve(&key).unwrap(), Some(number));
}

/// The measure has to be at least what upstream writes, whatever the shape.
#[test]
fn nothing_written_out_is_larger_than_the_limit() {
    let mut state = 1u32;
    let mut random = |below: u32| {
        // xorshift32.
        state ^= state << 13;
        state ^= state >> 17;
        state ^= state << 5;
        state % below
    };
    fn value(random: &mut dyn FnMut(u32) -> u32, depth: u32) -> Value {
        match random(if depth == 0 { 2 } else { 5 }) {
            0 => json!({ "kind": "noneValueNode" }),
            1 => inject(["k", "gone"][random(8) as usize / 7]),
            2 => {
                let mut injected = inject(["k", "gone"][random(2) as usize]);
                injected["fallback"] = value(random, depth - 1);
                injected
            }
            _ => {
                let items: Vec<Value> = (0..random(9)).map(|_| value(random, depth - 1)).collect();
                json!({ "kind": "arrayValueNode", "items": items })
            }
        }
    }
    let (mut written, mut refused) = (0, 0);
    for _ in 0..1_500 {
        let mut frames = vec![provide(json!({ "kind": "noneValueNode" }))];
        for _ in 0..random(6) {
            frames.push(provide(value(&mut random, 3)));
        }
        match resolved(&frames, &InjectedValueNode::new("k").into()) {
            Ok(Some(value)) => {
                let nodes = serde_json::to_string(&value)
                    .unwrap()
                    .matches("\"kind\"")
                    .count();
                assert!(nodes <= MAX_RESOLVED_NODES, "{nodes} nodes");
                written += 1;
            }
            Ok(None) => {}
            Err(DynamicError::ProvidedValueTooLarge(_)) => refused += 1,
            Err(error) => panic!("{error}"),
        }
    }
    assert!(
        written > 100 && refused > 10,
        "{written} written, {refused} refused"
    );
}
