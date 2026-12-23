use codama_dynamic_core::{DynamicError, DynamicResult};
use std::cell::Cell;

/// How deep building, reading or writing one codec may go, in calls. A type may
/// hold itself, so its bytes decide how deep its values nest. It has to fit a
/// main thread's 1 MiB in a debug build, where it takes up to 700 KiB.
pub const MAX_DEPTH: usize = 128;

/// How many bytes one value may take. An account holds up to 10 MiB.
pub const MAX_ENCODED_BYTES: usize = 1 << 24;

/// The work of building a codec, constants included.
const BUILD_WORK: usize = 1 << 20;
/// The work of writing one value. What a person or a program passes in is as
/// large as it is: this is for defaults an IDL writes many times over.
const ENCODE_WORK: usize = 1 << 22;
/// The work of reading: so much, and more for each byte there is. A list can say
/// it has billions of items that take no bytes, and an offset can go back to
/// read the same bytes again.
const DECODE_WORK: usize = 1 << 16;
const DECODE_WORK_PER_BYTE: usize = 8;

/// What is left of the depth and the work of one build, one read or one write,
/// with everything they lead to: a write may build the codec of a constant.
#[derive(Debug)]
pub(crate) struct Limits {
    depth: Cell<usize>,
    work: Cell<usize>,
}

/// A level entered. Dropping it leaves the level.
#[must_use = "the level is left when this is dropped"]
pub struct Level<'l>(&'l Cell<usize>);

impl Drop for Level<'_> {
    fn drop(&mut self) {
        self.0.set(self.0.get() + 1);
    }
}

impl Limits {
    fn new(work: usize) -> Self {
        Self {
            depth: Cell::new(MAX_DEPTH),
            work: Cell::new(work),
        }
    }

    pub(crate) fn to_build() -> Self {
        Self::new(BUILD_WORK)
    }

    pub(crate) fn to_encode() -> Self {
        Self::new(ENCODE_WORK)
    }

    pub(crate) fn to_decode(bytes: usize) -> Self {
        Self::new(bytes.saturating_mul(DECODE_WORK_PER_BYTE) + DECODE_WORK)
    }

    /// [`Self::to_decode`], for bytes read from within this.
    pub(crate) fn to_decode_within(&self, bytes: usize) -> Self {
        let limits = Self::to_decode(bytes);
        limits.depth.set(self.depth.get());
        limits
    }

    pub(crate) fn enter(&self) -> DynamicResult<Level<'_>> {
        let left = self.depth.get();
        if left == 0 {
            return Err(DynamicError::ValueTooDeep(MAX_DEPTH));
        }
        self.depth.set(left - 1);
        Ok(Level(&self.depth))
    }

    pub(crate) fn spend(&self, work: usize) -> DynamicResult<()> {
        match self.work.get().checked_sub(work) {
            Some(left) => {
                self.work.set(left);
                Ok(())
            }
            None => {
                self.work.set(0);
                Err(DynamicError::TooMuchWork)
            }
        }
    }

    /// Copying or comparing that many bytes.
    pub(crate) fn spend_bytes(&self, bytes: usize) -> DynamicResult<()> {
        self.spend(bytes / 16)
    }
}
