use crate::{DynamicError, DynamicResult};
use std::cell::Cell;

/// How deep one type may nest, counting the types its links lead to. A link is
/// followed afresh each time, so an IDL could send a walk in a circle until the
/// stack runs out. Well above any program's, and it has to fit the smallest
/// stack a codec is built on: a main thread's 1 MiB in a debug build.
pub const MAX_TYPE_DEPTH: usize = 64;

/// How many type nodes one walk may visit. Without a circle, types that each
/// name the next one twice still double the work at every level.
pub const MAX_TYPE_NODES: usize = 1 << 13;

/// Keeps a walk that follows links within [`MAX_TYPE_DEPTH`] and
/// [`MAX_TYPE_NODES`]. A visitor opens each type it visits, and holds what it
/// gets until it is done with the types inside.
#[derive(Debug, Default)]
pub struct TypeLimits {
    /// Types open now.
    depth: Cell<usize>,
    /// Types opened so far.
    visited: Cell<usize>,
}

/// A type being visited. Dropping it closes the type.
#[derive(Debug)]
#[must_use = "the type closes when this is dropped"]
pub struct OpenType<'l>(&'l Cell<usize>);

impl TypeLimits {
    pub fn open(&self) -> DynamicResult<OpenType<'_>> {
        if self.depth.get() >= MAX_TYPE_DEPTH {
            return Err(DynamicError::TypeTooDeep(MAX_TYPE_DEPTH));
        }
        if self.visited.get() >= MAX_TYPE_NODES {
            return Err(DynamicError::TypeTooLarge(MAX_TYPE_NODES));
        }
        self.depth.set(self.depth.get() + 1);
        self.visited.set(self.visited.get() + 1);
        Ok(OpenType(&self.depth))
    }
}

impl Drop for OpenType<'_> {
    fn drop(&mut self) {
        self.0.set(self.0.get() - 1);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn types_nest_up_to_the_limit() {
        let limits = TypeLimits::default();
        let mut open: Vec<_> = (0..MAX_TYPE_DEPTH)
            .map(|_| limits.open().unwrap())
            .collect();
        assert!(matches!(limits.open(), Err(DynamicError::TypeTooDeep(_))));
        // One closed makes room for one.
        open.pop();
        let _again = limits.open().unwrap();
        assert!(limits.open().is_err());
    }

    #[test]
    fn a_walk_visits_types_up_to_the_limit() {
        let limits = TypeLimits::default();
        for _ in 0..MAX_TYPE_NODES {
            drop(limits.open().unwrap());
        }
        assert!(matches!(limits.open(), Err(DynamicError::TypeTooLarge(_))));
    }
}
