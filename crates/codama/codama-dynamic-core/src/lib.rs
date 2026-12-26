//! What the dynamic Codama crates share to walk an IDL of spec 2.0.
//!
//! Visitors, paths and links are upstream's `codama-visitors-core`. Its authors
//! run it on their own IDLs. Here an IDL may come from the chain, written by
//! whoever controls the program, so this crate exports only what such an IDL
//! cannot make run away, and has versions of its own for two that it can:
//! [`resolve_type_path`] and [`ProvidedScope`].
//!
//! Depend on this crate and not on upstream's. What is left out on purpose:
//!
//! - `get_instruction_data_fields`, `get_resolved_instruction_inputs` and
//!   `has_defined_type_finite_value` recurse once for each link they follow, so
//!   a long chain of types overflows the stack.
//! - Upstream's `ProvidedScope` writes out a provided value at each injection of
//!   it, and injections nest: a file of 3 KB makes megabytes.
//!
//! They all recurse into the nodes of the tree as well. How deep that goes is
//! for the reader of the file to limit, before it becomes a tree.

mod error;
mod limits;
mod provided;
mod type_path;

pub use codama_visitors_core::{
    get_linkables_from_node, visit, IdentityVisitor, LinkableDictionary, MergeVisitor, NodePath,
    NodeStack, ResolveTypePathOptions, Visitor, VisitorExt, VoidVisitor,
};
pub use error::{DynamicError, DynamicResult};
pub use limits::{OpenType, TypeLimits, MAX_TYPE_DEPTH, MAX_TYPE_NODES};
pub use provided::{Provided, ProvidedScope, MAX_RESOLVED_DEPTH, MAX_RESOLVED_NODES};
pub use type_path::{resolve_type_path, resolve_type_path_within};
