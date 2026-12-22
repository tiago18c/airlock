//! Upgrades Codama IDLs of spec 1.x to spec 2.0.
//!
//! Port of the TypeScript `@codama/upgrade` package. JSON goes in and JSON
//! comes out: the two specs have different schemas, and the Rust crate of each
//! reads only its own files.
//!
//! What spec 2.0 has no node for moves into `codama.*` plugins, as upstream
//! does it: a resolver becomes a `codama.resolver` plugin, an extra argument a
//! `codama.extraArgument` one. The README beside this crate lists where the
//! port differs from upstream.

mod contextual;
mod definitions;
mod instructions;
mod types;
mod v1;
mod v2;
mod values;

use serde_json::Value;
use v1::{Context, Scope};

/// The spec version an upgraded IDL is stamped with.
pub const CODAMA_VERSION: &str = "2.0.0";

const LATEST_MAJOR: u64 = 2;

/// How deep the JSON of an IDL may nest.
pub const MAX_DEPTH: usize = 64;

/// The most work one upgrade may take: nodes read, links followed, and
/// characters written that the file does not hold itself. A link is followed again by each
/// value typed through it and by each instruction that reaches it, so a small
/// file can ask for work without end. The largest IDL that ships takes a
/// hundredth of this.
pub const MAX_STEPS: usize = 1_000_000;

/// Why an IDL could not be upgraded.
#[derive(Debug, thiserror::Error)]
pub enum UpgradeError {
    #[error("the IDL is not valid JSON: {0}")]
    InvalidJson(#[from] serde_json::Error),
    #[error("the IDL is not a Codama root node")]
    NotARootNode,
    #[error("Codama spec version `{0}` cannot be upgraded")]
    UnsupportedVersion(String),
    #[error("Codama spec version `{0}` is newer than {CODAMA_VERSION}")]
    VersionTooNew(String),
    #[error("a `{kind}` has no valid `{attribute}`")]
    InvalidAttribute {
        kind: String,
        attribute: &'static str,
    },
    #[error("a `{kind}` cannot be used as {expected}")]
    UnexpectedNode {
        kind: String,
        expected: &'static str,
    },
    #[error("`{actual}` is not a valid {expected}")]
    InvalidString {
        actual: String,
        expected: &'static str,
    },
    /// The default of an argument is provided under the argument's name, and
    /// something else in the instruction already uses that name.
    #[error("two different values would be provided as `{0}`")]
    ConflictingProvidedKey(String),
    #[error("the IDL nests more than {MAX_DEPTH} levels deep")]
    TooDeep,
    #[error("the IDL takes too much work to upgrade")]
    TooLarge,
    #[error("{kind} `{name}`: {source}")]
    In {
        kind: &'static str,
        name: String,
        source: Box<UpgradeError>,
    },
}

pub type Result<T> = std::result::Result<T, UpgradeError>;

/// Upgrades a JSON-encoded Codama IDL. See [`upgrade`].
pub fn upgrade_from_json(json: &str) -> Result<Value> {
    upgrade(&serde_json::from_str(json)?)
}

/// Upgrades a Codama IDL of spec 1.x or 2.x to [`CODAMA_VERSION`]. One of 2.x
/// only has its version restamped, and is not checked.
pub fn upgrade(root: &Value) -> Result<Value> {
    if root.get("kind").and_then(Value::as_str) != Some("rootNode") {
        return Err(UpgradeError::NotARootNode);
    }
    let version = root
        .get("version")
        .and_then(Value::as_str)
        .unwrap_or_default();
    match major(version) {
        Some(1) => upgrade_v1_to_v2(root),
        Some(LATEST_MAJOR) => {
            let mut root = root.clone();
            root["version"] = CODAMA_VERSION.into();
            Ok(root)
        }
        Some(major) if major > LATEST_MAJOR => {
            Err(UpgradeError::VersionTooNew(version.to_string()))
        }
        _ => Err(UpgradeError::UnsupportedVersion(version.to_string())),
    }
}

/// Upgrades a Codama IDL of spec 1.x to spec 2.0, whatever version it states.
pub fn upgrade_v1_to_v2(root: &Value) -> Result<Value> {
    upgrade_within(root, MAX_STEPS)
}

fn upgrade_within(root: &Value, steps: usize) -> Result<Value> {
    if !v1::nests_within(root, MAX_DEPTH) {
        return Err(UpgradeError::TooDeep);
    }
    let cx = Context::new(root, steps)?;
    let mut programs = (0..cx.programs.len()).map(|program| {
        let scope = Scope {
            program,
            instruction: None,
        };
        definitions::program(&cx, scope)
    });
    let program = programs
        .next()
        .ok_or_else(|| v1::invalid(root, "program"))??;
    let additional = programs.collect::<Result<Vec<_>>>()?;
    Ok(v2::node("rootNode")
        .set("standard", "codama")
        .set("version", CODAMA_VERSION)
        .set("program", program)
        .set("additionalPrograms", additional)
        .build())
}

/// The digits before the first dot of a version.
fn major(version: &str) -> Option<u64> {
    let (major, _) = version.split_once('.')?;
    if !major.bytes().all(|byte| byte.is_ascii_digit()) {
        return None;
    }
    major.parse().ok()
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::Path;

    #[test]
    fn every_shipped_idl_is_far_from_the_limit() {
        let repository = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../..");
        let mut upgraded = 0;
        for folder in ["resources/idls", "crates/wallet-core/idls"] {
            for entry in std::fs::read_dir(repository.join(folder)).unwrap() {
                let path = entry.unwrap().path();
                if path.extension().is_none_or(|extension| extension != "json") {
                    continue;
                }
                let idl = std::fs::read_to_string(&path).unwrap();
                let root = serde_json::from_str(&idl).unwrap();
                let v2 = upgrade_within(&root, MAX_STEPS / 100)
                    .unwrap_or_else(|error| panic!("{}: {error}", path.display()));
                // The schema of spec 2.0 reads it.
                codama_nodes_v2_reads(&v2)
                    .unwrap_or_else(|error| panic!("{}: {error}", path.display()));
                upgraded += 1;
            }
        }
        assert!(upgraded > 90, "only {upgraded} IDLs found");
    }

    fn codama_nodes_v2_reads(root: &Value) -> serde_json::Result<()> {
        serde_json::from_str::<codama_nodes_v2::RootNode>(&root.to_string()).map(|_| ())
    }
}
