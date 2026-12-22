//! What upstream's `@codama/upgrade` makes of the same IDLs, at the commit the
//! README beside this crate names. `<name>-v1.json` and `<name>-v2.json` are
//! its fixtures. `upstream-cases.json` holds each v1 node its unit tests
//! convert, put into a whole IDL, with the v2 IDL upstream makes of it or the
//! error it gives.

use codama_nodes_v2::RootNode;
use codama_upgrade::{upgrade, upgrade_from_json, upgrade_v1_to_v2, UpgradeError, CODAMA_VERSION};
use serde_json::{json, Value};

fn read_by_the_v2_schema(root: &Value) -> Result<RootNode, serde_json::Error> {
    serde_json::from_str(&root.to_string())
}

/// What a resolver depends on is a set: upstream lists it in the order of the
/// file's attributes, which a parsed JSON object does not keep here.
fn with_sorted_dependencies(mut value: Value) -> Value {
    fn sort(value: &mut Value) {
        match value {
            Value::Array(items) => items.iter_mut().for_each(sort),
            Value::Object(attributes) => {
                if let Some(Value::Array(dependencies)) = attributes.get_mut("dependsOn") {
                    dependencies.sort_by_key(Value::to_string);
                }
                attributes.values_mut().for_each(sort);
            }
            _ => {}
        }
    }
    sort(&mut value);
    value
}

#[test]
fn upstreams_fixtures_upgrade_as_they_do_there() {
    for (name, v1, v2) in [
        (
            "instructions",
            include_str!("fixtures/instructions-v1.json"),
            include_str!("fixtures/instructions-v2.json"),
        ),
        (
            "nodes",
            include_str!("fixtures/nodes-v1.json"),
            include_str!("fixtures/nodes-v2.json"),
        ),
        (
            "resolvers",
            include_str!("fixtures/resolvers-v1.json"),
            include_str!("fixtures/resolvers-v2.json"),
        ),
        (
            "types",
            include_str!("fixtures/types-v1.json"),
            include_str!("fixtures/types-v2.json"),
        ),
    ] {
        let upgraded = upgrade_from_json(v1).unwrap();
        let mut expected: Value = serde_json::from_str(v2).unwrap();
        expected["version"] = CODAMA_VERSION.into();
        read_by_the_v2_schema(&upgraded).unwrap();
        assert_eq!(
            with_sorted_dependencies(upgraded),
            with_sorted_dependencies(expected),
            "{name}"
        );
    }
}

#[test]
fn the_nodes_of_upstreams_tests_upgrade_as_they_do_there() {
    let cases: Vec<Value> =
        serde_json::from_str(include_str!("fixtures/upstream-cases.json")).unwrap();
    assert_eq!(cases.len(), 117);
    for case in cases {
        let name = &case["name"];
        match (upgrade_v1_to_v2(&case["v1"]), case.get("v2")) {
            (Ok(upgraded), Some(expected)) => {
                read_by_the_v2_schema(&upgraded).unwrap_or_else(|error| panic!("{name}: {error}"));
                assert_eq!(
                    with_sorted_dependencies(upgraded),
                    with_sorted_dependencies(expected.clone()),
                    "{name}"
                );
            }
            (Err(error), None) => assert_eq!(cause(&error), case["error"], "{name}"),
            (Ok(_), None) => panic!("{name}: upstream refuses this"),
            (Err(error), Some(_)) => panic!("{name}: {error}"),
        }
    }
}

fn cause(error: &UpgradeError) -> &'static str {
    match error {
        UpgradeError::In { source, .. } => cause(source),
        UpgradeError::UnexpectedNode { .. } => "unexpectedNode",
        UpgradeError::ConflictingProvidedKey(_) => "conflictingProvidedKey",
        _ => "another",
    }
}

fn root(version: &str) -> Value {
    json!({
        "kind": "rootNode", "standard": "codama", "version": version,
        "program": { "kind": "programNode", "name": "p", "publicKey": "1111", "version": "1.0.0" },
    })
}

#[test]
fn only_versions_1_and_2_are_upgraded() {
    let upgraded = upgrade(&root("1.9.0")).unwrap();
    assert_eq!(upgraded["version"], CODAMA_VERSION);
    assert_eq!(upgraded["program"]["identifier"], "p");

    // One of the latest major only has its version changed.
    let latest = upgrade(&root("2.4.2")).unwrap();
    assert_eq!(latest, root(CODAMA_VERSION));

    for version in ["0.21.3", "not-a-version", "", "+1.0.0"] {
        let error = upgrade(&root(version)).unwrap_err();
        assert!(
            matches!(error, UpgradeError::UnsupportedVersion(_)),
            "{version}"
        );
    }
    let error = upgrade(&root("3.4.2")).unwrap_err();
    assert!(matches!(error, UpgradeError::VersionTooNew(_)));
    let error = upgrade(&json!({ "kind": "programNode" })).unwrap_err();
    assert!(matches!(error, UpgradeError::NotARootNode));
}
