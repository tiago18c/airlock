//! Codecs made from the type nodes of an IDL of spec 2.0, at run time.
//!
//! Rust counterpart of TypeScript's `@codama/dynamic-codecs` 2.0, for the part
//! that turns bytes into values and back. A codec is made for the node at the
//! end of a path from the root, so that its links and injected values resolve:
//!
//! ```
//! use codama_dynamic_codecs_v2::{get_node_codec, Value};
//! use codama_dynamic_core::{get_linkables_from_node, NodePath};
//! use codama_nodes::{DefinedTypeNode, IntegerTypeNode, NodeRef, ProgramNode, RootNode, U16};
//! use std::rc::Rc;
//!
//! let root = RootNode::new(ProgramNode {
//!     defined_types: vec![DefinedTypeNode::new("amount", IntegerTypeNode::le(U16))],
//!     ..ProgramNode::new("token", "TokenkegQfeZyiNwAJbNbGKPFXCWuBvf9Ss623VQ5DA")
//! });
//! let path = NodePath::from(vec![
//!     NodeRef::from(&root),
//!     NodeRef::from(&root.program),
//!     NodeRef::from(&root.program.defined_types[0]),
//! ]);
//! let codec = get_node_codec(&path, &Rc::new(get_linkables_from_node(&root))).unwrap();
//! assert_eq!(codec.encode(&Value::from(513u16)).unwrap(), [1, 2]);
//! assert_eq!(codec.decode(&[1, 2]).unwrap(), Value::from(513u128));
//! ```
//!
//! The IDL may be anybody's, and so may the bytes. Neither can make a codec run
//! away: past [`MAX_DEPTH`], [`MAX_ENCODED_BYTES`], the limits on types of
//! `codama-dynamic-core` or a limit on the work done, it gives an error.

mod builder;
mod codec;
mod constants;
mod containers;
mod encoding;
mod evaluator;
mod limits;
mod scalars;
mod transforms;
mod value;
mod values;

pub use builder::Linkables;
pub use constants::Constants;
pub use encoding::{decode_bytes, encode_bytes};
pub use evaluator::{Entered, Evaluator};
pub use limits::{MAX_DEPTH, MAX_ENCODED_BYTES};
pub use value::{NumberValue, Value};

use builder::Builder;
use codama_dynamic_core::{DynamicError, DynamicResult, NodePath, ProvidedScope};
use codama_errors::CodamaError;
use codama_nodes::{NodeRef, StructFieldTypeNode};
use limits::Limits;
use std::fmt;

/// Reads and writes the values of one node.
#[derive(Clone)]
pub struct NodeCodec<'a>(codec::Codec<'a>);

impl NodeCodec<'_> {
    /// The value at the start of `bytes`. What follows it is not looked at.
    pub fn decode(&self, bytes: &[u8]) -> DynamicResult<Value> {
        self.read(bytes, 0).map(|(value, _)| value)
    }

    /// The value at `at`, and where the cursor is after it.
    pub fn read(&self, bytes: &[u8], at: usize) -> DynamicResult<(Value, usize)> {
        if at > bytes.len() {
            return Err(codec::cannot_decode(format!("there is no byte {at}")));
        }
        self.0.read(&Limits::to_decode(bytes.len()), bytes, at)
    }

    /// The bytes of a value. A field left out of a struct gets its default, and
    /// an option left out holds nothing.
    pub fn encode(&self, value: &Value) -> DynamicResult<Vec<u8>> {
        self.0.encode(&Limits::to_encode(), Some(value))
    }

    /// How many bytes every value takes, when they all take the same.
    pub fn fixed_size(&self) -> Option<usize> {
        self.0.fixed_size()
    }
}

impl fmt::Debug for NodeCodec<'_> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("NodeCodec")
            .field("fixed_size", &self.fixed_size())
            .finish_non_exhaustive()
    }
}

/// The codec of the node at the end of `path`: an account, an event, an
/// instruction's data, a defined type or any type, or a link to one of them.
///
/// `path` starts at the root whose `linkables` these are.
pub fn get_node_codec<'a>(
    path: &NodePath<'a>,
    linkables: &Linkables<'a>,
) -> DynamicResult<NodeCodec<'a>> {
    at_end_of(path, linkables, |builder, node| {
        builder.codec(node).map(NodeCodec)
    })
}

/// The defaults of fields that no codec can work out, such as the decimals of a
/// mint, with what each stands for. `codama-dynamic-resolution-v2` makes them.
pub type ResolvedDefaults<'a> = Vec<(&'a StructFieldTypeNode, Value)>;

/// [`get_node_codec`], where the fields among `defaults` have these for their
/// default.
pub fn get_node_codec_with_defaults<'a>(
    path: &NodePath<'a>,
    linkables: &Linkables<'a>,
    defaults: &ResolvedDefaults<'a>,
) -> DynamicResult<NodeCodec<'a>> {
    at_end_of(path, linkables, |builder, node| {
        builder.resolved.extend(
            defaults
                .iter()
                .map(|(field, value)| (std::ptr::from_ref(*field), value.clone())),
        );
        builder.codec(node).map(NodeCodec)
    })
}

/// The value of the value node at the end of `path`. The instructions on the
/// path provide what is injected into it.
pub fn get_value<'a>(path: &NodePath<'a>, linkables: &Linkables<'a>) -> DynamicResult<Value> {
    at_end_of(path, linkables, |builder, node| builder.value(node))
}

/// The bytes of the constant at the end of `path`, such as a discriminator.
pub fn get_constant_bytes<'a>(
    path: &NodePath<'a>,
    linkables: &Linkables<'a>,
) -> DynamicResult<Vec<u8>> {
    Constants::new(linkables).bytes(path)
}

fn at_end_of<'a, T>(
    path: &NodePath<'a>,
    linkables: &Linkables<'a>,
    run: impl FnOnce(&mut Builder<'a, '_>, NodeRef<'a>) -> DynamicResult<T>,
) -> DynamicResult<T> {
    let mut around = path.clone();
    let node = around
        .pop()
        .ok_or(DynamicError::Codama(CodamaError::NodeNotFound))?;
    let scope = ProvidedScope::from_path(&around);
    let limits = Limits::to_build();
    run(
        &mut Builder::new(linkables.clone(), around, scope, &limits),
        node,
    )
}
