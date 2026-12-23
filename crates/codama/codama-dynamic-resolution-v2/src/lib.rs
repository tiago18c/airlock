//! The addresses of an instruction's accounts, from an IDL of spec 2.0.
//!
//! Rust counterpart of TypeScript's `@codama/dynamic-address-resolution` 2.0. A
//! [`Resolver`] is given the accounts and the data somebody provides for an
//! instruction, and works out the rest from its defaults: addresses derived
//! from seeds, conditions, and what other accounts hold.
//!
//! ```
//! use codama_dynamic_core::{get_linkables_from_node, NodePath};
//! use codama_dynamic_resolution_v2::{Pubkey, Resolver};
//! use codama_nodes::RootNode;
//! use std::rc::Rc;
//!
//! let root: RootNode = serde_json::from_str(r#"{
//!     "kind": "rootNode", "standard": "codama", "version": "2.0.0",
//!     "program": {
//!         "kind": "programNode", "identifier": "bank", "version": "1.0.0",
//!         "publicKey": "TokenkegQfeZyiNwAJbNbGKPFXCWuBvf9Ss623VQ5DA",
//!         "pdas": [{ "kind": "pdaNode", "identifier": "vault", "seeds": [
//!             { "kind": "variablePdaSeedNode", "identifier": "owner", "type": { "kind": "publicKeyTypeNode" } }
//!         ] }],
//!         "instructions": [{ "kind": "instructionNode", "identifier": "open", "accounts": [
//!             { "kind": "instructionAccountNode", "identifier": "owner", "isSigner": true, "isWritable": false },
//!             { "kind": "instructionAccountNode", "identifier": "vault", "isSigner": false, "isWritable": true,
//!               "defaultValue": { "kind": "pdaValueNode",
//!                 "pda": { "kind": "pdaLinkNode", "identifier": "vault" },
//!                 "seeds": [{ "kind": "pdaSeedValueNode", "identifier": "owner",
//!                   "value": { "kind": "accountValueNode", "identifier": "owner" } }] } }
//!         ] }]
//!     }
//! }"#).unwrap();
//! let path = NodePath::from(vec![
//!     (&root).into(),
//!     (&root.program).into(),
//!     (&root.program.instructions[0]).into(),
//! ]);
//! let owner = Pubkey::new_from_array([7; 32]);
//! let accounts = Resolver::new(&path, &Rc::new(get_linkables_from_node(&root)))
//!     .unwrap()
//!     .account("owner", owner)
//!     .resolve_accounts()
//!     .unwrap();
//! let program = root.program.public_key.parse().unwrap();
//! let (vault, _) = Pubkey::find_program_address(&[owner.as_ref()], &program);
//! assert_eq!(accounts, [Some(owner), Some(vault)]);
//! ```
//!
//! The IDL may be anybody's: see the limits of `codama-dynamic-core` and
//! `codama-dynamic-codecs-v2`, which hold here.

mod compare;
mod pda;
mod reads;
mod resolver;
mod values;

pub use codama_dynamic_codecs_v2::ResolvedDefaults;
pub use pda::resolve_standalone_pda;
pub use resolver::Resolver;
pub use solana_pubkey::Pubkey;

use codama_dynamic_codecs_v2::Value;
use codama_dynamic_core::{DynamicError, DynamicResult};

/// The address a value is: a public key, or one in base58.
pub fn value_to_address(value: &Value) -> DynamicResult<Pubkey> {
    match value {
        Value::PublicKey(key) => Ok(Pubkey::new_from_array(*key)),
        Value::String(text) => parse_address(text),
        _ => Err(DynamicError::UnexpectedAddressType(
            "it is not a public key".into(),
        )),
    }
}

fn parse_address(text: &str) -> DynamicResult<Pubkey> {
    text.parse().map_err(|_| {
        let start: String = text.chars().take(64).collect();
        DynamicError::UnexpectedAddressType(format!("`{start}` is not an address"))
    })
}
