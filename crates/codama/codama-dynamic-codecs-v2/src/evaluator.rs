use crate::builder::{Builder, Linkables};
use crate::codec::Codec;
use crate::limits::{Level, Limits};
use crate::value::Value;
use codama_dynamic_core::{DynamicError, DynamicResult, NodePath, ProvidedScope};
use codama_errors::CodamaError;
use codama_nodes::{NodeRef, TypeNode};

/// Works out values and bytes for who goes through an IDL, such as the seeds of
/// an address: all of them for no more work than making one codec may take, and
/// within one [`crate::MAX_DEPTH`].
///
/// Each is given where it is, `around` it, for its links to resolve, and the
/// `scope` its injections resolve from. That one is given apart because a link
/// may have led there, away from the instruction that provides them.
pub struct Evaluator<'a> {
    linkables: Linkables<'a>,
    limits: Limits,
}

/// Levels taken by [`Evaluator::enter`], given back when this is dropped.
#[must_use = "the levels are given back when this is dropped"]
pub struct Entered<'l> {
    _levels: Vec<Level<'l>>,
}

impl<'a> Evaluator<'a> {
    pub fn new(linkables: &Linkables<'a>) -> Self {
        Self {
            linkables: linkables.clone(),
            limits: Limits::to_build(),
        }
    }

    /// The value of the value node `node`.
    pub fn value(
        &self,
        around: &NodePath<'a>,
        scope: &ProvidedScope<'a>,
        node: impl Into<NodeRef<'a>>,
    ) -> DynamicResult<Value> {
        self.builder(around.clone(), scope.clone())
            .value(node.into())
    }

    /// The bytes `ty` writes for `value`.
    pub fn encode(
        &self,
        around: &NodePath<'a>,
        scope: &ProvidedScope<'a>,
        ty: &'a TypeNode,
        value: &Value,
    ) -> DynamicResult<Vec<u8>> {
        let codec = self.builder(around.clone(), scope.clone()).codec(ty)?;
        codec.encode(&self.limits, Some(value))
    }

    /// The value at the start of `bytes`, read with the node at the end of
    /// `path`.
    pub fn decode(&self, path: &NodePath<'a>, bytes: &[u8]) -> DynamicResult<Value> {
        let codec = self.codec(path)?;
        // It has a limit of its own, for each byte. This is its share here.
        self.limits.spend(1 << 12)?;
        self.limits.spend_bytes(bytes.len())?;
        let limits = self.limits.to_decode_within(bytes.len());
        codec.read(&limits, bytes, 0).map(|(value, _)| value)
    }

    /// Takes work of the caller's own from what is left.
    pub fn spend(&self, work: usize) -> DynamicResult<()> {
        self.limits.spend(work)
    }

    /// Goes `levels` deeper, for a caller that recurses on its own and calls
    /// this from within: they share one stack.
    pub fn enter(&self, levels: usize) -> DynamicResult<Entered<'_>> {
        let levels = (0..levels).map(|_| self.limits.enter());
        Ok(Entered {
            _levels: levels.collect::<DynamicResult<_>>()?,
        })
    }

    fn codec(&self, path: &NodePath<'a>) -> DynamicResult<Codec<'a>> {
        let mut around = path.clone();
        let node = around
            .pop()
            .ok_or(DynamicError::Codama(CodamaError::NodeNotFound))?;
        let scope = ProvidedScope::from_path(&around);
        self.builder(around, scope).codec(node)
    }

    fn builder(&self, around: NodePath<'a>, scope: ProvidedScope<'a>) -> Builder<'a, '_> {
        Builder::new(self.linkables.clone(), around, scope, &self.limits)
    }
}
