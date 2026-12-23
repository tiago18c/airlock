use crate::{DynamicError, DynamicResult};
use codama_errors::CodamaError;
use codama_nodes::{
    Identifier, InjectedValueNode, Node, NodeKinds, NodeRef, ProvidedNode, ValueNode,
};
use codama_visitors_core::{NodePath, ProvidedScope as UpstreamScope};
use std::cell::{Cell, RefCell};

/// How many nodes a value may hold with its injections filled in, those looked
/// up on the way included.
pub const MAX_RESOLVED_NODES: usize = 1 << 13;

/// How deep such a value may nest. Upstream recurses into each injection from
/// within the node that holds it, and this has to fit a main thread's 1 MiB in
/// a debug build.
pub const MAX_RESOLVED_DEPTH: usize = 32;

/// Resolves injected values from what the instructions around them provide.
///
/// Upstream's `ProvidedScope`, which says how a key is looked up, with a limit:
/// the value is measured before it is written out. An injection is replaced by
/// a copy of what is provided, which may hold injections of its own, so each
/// level of a small IDL can multiply the size of the one before.
#[derive(Debug, Default)]
pub struct ProvidedScope<'a> {
    /// What each instruction provides, the outermost first. Upstream keeps the
    /// same list and does not show it.
    frames: RefCell<Vec<&'a [ProvidedNode]>>,
    scope: UpstreamScope<'a>,
}

/// What an injection stands for, and where the injections inside it resolve from.
#[derive(Debug)]
pub struct Provided<'a> {
    pub node: NodeRef<'a>,
    pub scope: ProvidedScope<'a>,
}

impl Clone for ProvidedScope<'_> {
    fn clone(&self) -> Self {
        Self::new(self.frames.borrow().iter().copied())
    }
}

impl<'a> ProvidedScope<'a> {
    pub fn new(frames: impl IntoIterator<Item = &'a [ProvidedNode]>) -> Self {
        let frames: Vec<_> = frames.into_iter().collect();
        Self {
            scope: UpstreamScope::new(frames.iter().copied()),
            frames: RefCell::new(frames),
        }
    }

    /// The scope of the last node of `path`: what every instruction around it
    /// provides.
    pub fn from_path(path: &NodePath<'a>) -> Self {
        Self::new(path.nodes().iter().filter_map(|node| match node {
            NodeRef::Instruction(instruction) => Some(instruction.provides.as_slice()),
            _ => None,
        }))
    }

    /// Enters an instruction.
    pub fn push(&self, provides: &'a [ProvidedNode]) {
        self.frames.borrow_mut().push(provides);
        self.scope.push(provides);
    }

    /// Leaves the last instruction entered.
    pub fn pop(&self) {
        self.frames.borrow_mut().pop();
        self.scope.pop();
    }

    /// How many values are provided. Looking one up may go through them all.
    pub fn count(&self) -> usize {
        self.frames.borrow().iter().map(|frame| frame.len()).sum()
    }

    /// What is provided under `key`, its own injections not resolved.
    pub fn get(&self, key: &Identifier) -> Option<&'a ProvidedNode> {
        self.scope.get(key)
    }

    /// The node `injected` stands for, not copied and its own injections left as
    /// they are: a reader that goes on into it resolves them from the scope that
    /// comes with it. `None` when nothing is provided and there is no fallback.
    ///
    /// That reader has to limit itself, as [`Self::resolve`] does.
    pub fn find(&self, injected: &'a InjectedValueNode) -> DynamicResult<Option<Provided<'a>>> {
        let frames = self.frames.borrow();
        let measure = Measure {
            frames: &frames,
            nodes: Cell::new(0),
        };
        let found = measure.lookup(injected, frames.len(), 0)?;
        Ok(found.map(|(node, around, _)| Provided {
            node,
            scope: Self::new(frames[..around].iter().copied()),
        }))
    }

    /// `node` with every injection in it filled in, itself included. `None` when
    /// one of them is not provided and has no fallback.
    pub fn resolve<'n, T>(&self, node: impl Into<NodeRef<'n>>) -> DynamicResult<Option<T>>
    where
        'a: 'n,
        T: NodeKinds + TryFrom<Node>,
        T::Error: Into<CodamaError>,
    {
        let node = node.into();
        self.measure(node)?;
        Ok(self.scope.resolve(node)?)
    }

    /// [`Self::resolve`], where an injection that is not provided is an error.
    pub fn resolve_or_err<'n, T>(&self, node: impl Into<NodeRef<'n>>) -> DynamicResult<T>
    where
        'a: 'n,
        T: NodeKinds + TryFrom<Node>,
        T::Error: Into<CodamaError>,
    {
        let node = node.into();
        self.measure(node)?;
        Ok(self.scope.resolve_or_err(node)?)
    }

    /// Walks what [`Self::resolve`] would write out, and counts its nodes.
    fn measure(&self, node: NodeRef<'_>) -> DynamicResult<usize> {
        let measure = Measure {
            frames: &self.frames.borrow(),
            nodes: Cell::new(0),
        };
        measure.node(node, measure.frames.len(), 0)?;
        Ok(measure.nodes.get())
    }
}

struct Measure<'s, 'a> {
    frames: &'s [&'a [ProvidedNode]],
    nodes: Cell<usize>,
}

impl<'a> Measure<'_, 'a> {
    fn count(&self, depth: usize) -> DynamicResult<()> {
        if depth >= MAX_RESOLVED_DEPTH {
            return Err(DynamicError::ProvidedValueTooDeep(MAX_RESOLVED_DEPTH));
        }
        if self.nodes.get() >= MAX_RESOLVED_NODES {
            return Err(DynamicError::ProvidedValueTooLarge(MAX_RESOLVED_NODES));
        }
        self.nodes.set(self.nodes.get() + 1);
        Ok(())
    }

    /// Counts a node whose injections resolve from the first `frames` frames.
    fn node<'n>(&self, node: NodeRef<'n>, frames: usize, depth: usize) -> DynamicResult<()>
    where
        'a: 'n,
    {
        if let NodeRef::InjectedValue(injected) = node {
            return match self.lookup(injected, frames, depth)? {
                Some((found, frames, depth)) => self.node(found, frames, depth),
                // Nothing is written out when a value is missing.
                None => Ok(()),
            };
        }
        self.count(depth)?;
        node.children()
            .into_iter()
            .try_for_each(|child| self.node(child, frames, depth + 1))
    }

    /// The node an injection stands for, the frames its own injections resolve
    /// from, and how deep it is. It looks where upstream looks: at the innermost
    /// frame with the key, whose value resolves from the frames around it, and
    /// then at the fallback.
    fn lookup<'n>(
        &self,
        injected: &'n InjectedValueNode,
        frames: usize,
        depth: usize,
    ) -> DynamicResult<Option<(NodeRef<'n>, usize, usize)>>
    where
        'a: 'n,
    {
        self.count(depth)?;
        let provider = self.frames[..frames]
            .iter()
            .enumerate()
            .rev()
            .find_map(|(index, frame)| {
                let provider = frame.iter().find(|item| item.identifier == injected.key)?;
                Some((index, provider))
            });
        if let Some((around, provider)) = provider {
            match &*provider.node {
                Node::InjectedValue(chained) => {
                    let found = self.lookup(chained, around, depth + 1)?;
                    if found.is_some() {
                        return Ok(found);
                    }
                }
                provided => return Ok(Some((NodeRef::from(provided), around, depth + 1))),
            }
        }
        match &*injected.fallback {
            None => Ok(None),
            Some(ValueNode::Injected(fallback)) => self.lookup(fallback, frames, depth + 1),
            Some(fallback) => Ok(Some((NodeRef::from(fallback), frames, depth + 1))),
        }
    }
}
