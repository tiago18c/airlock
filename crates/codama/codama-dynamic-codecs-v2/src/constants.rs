use crate::builder::{Builder, Linkables};
use crate::limits::Limits;
use codama_dynamic_core::{DynamicError, DynamicResult, NodePath, ProvidedScope};
use codama_errors::CodamaError;
use codama_nodes::{ConstantValueNode, NodeRef, StructFieldTypeNode};

/// The bytes of many constants, such as every discriminator of a program, for
/// no more work in all than making one codec may take.
pub struct Constants<'a> {
    linkables: Linkables<'a>,
    limits: Limits,
}

impl<'a> Constants<'a> {
    pub fn new(linkables: &Linkables<'a>) -> Self {
        Self {
            linkables: linkables.clone(),
            limits: Limits::to_build(),
        }
    }

    /// The bytes of the constant at the end of `path`.
    pub fn bytes(&self, path: &NodePath<'a>) -> DynamicResult<Vec<u8>> {
        let (around, node) = split(path)?;
        let scope = ProvidedScope::from_path(&around);
        self.builder(around, scope)
            .constant(<&ConstantValueNode>::try_from(node)?)
    }

    /// The bytes of the default of the struct field at the end of `path`. That
    /// path goes to where the field is defined, which may be a type of another
    /// program, so the instruction that provides what is injected is not on it:
    /// `scope` is of the node the field was found from.
    pub fn default_bytes(
        &self,
        path: &NodePath<'a>,
        scope: ProvidedScope<'a>,
    ) -> DynamicResult<Vec<u8>> {
        let (_, node) = split(path)?;
        let field = <&StructFieldTypeNode>::try_from(node)?;
        self.builder(path.clone(), scope).default_bytes(field)
    }

    /// Takes work of the caller's own from what is left.
    pub fn spend(&self, work: usize) -> DynamicResult<()> {
        self.limits.spend(work)
    }

    fn builder(&self, around: NodePath<'a>, scope: ProvidedScope<'a>) -> Builder<'a, '_> {
        Builder::new(self.linkables.clone(), around, scope, &self.limits)
    }
}

fn split<'a>(path: &NodePath<'a>) -> DynamicResult<(NodePath<'a>, NodeRef<'a>)> {
    let mut around = path.clone();
    let node = around
        .pop()
        .ok_or(DynamicError::Codama(CodamaError::NodeNotFound))?;
    Ok((around, node))
}
