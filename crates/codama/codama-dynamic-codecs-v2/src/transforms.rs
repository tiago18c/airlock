//! What a type's transforms do to its bytes. Each wraps the codec made so far,
//! the first one innermost.

use crate::codec::{cannot_decode, cannot_encode, fixed_sum, put, take, Codec, Layout};
use crate::containers::read_constant;
use crate::limits::Limits;
use crate::value::Value;
use codama_dynamic_core::{DynamicError, DynamicResult};
use codama_nodes::{PostOffsetStrategy, PreOffsetStrategy};

/// Exactly so many bytes, the rest of them zeros.
pub(crate) struct FixedSize<'a> {
    pub inner: Codec<'a>,
    pub size: usize,
}

impl Layout for FixedSize<'_> {
    fn read(&self, limits: &Limits, bytes: &[u8], at: usize) -> DynamicResult<(Value, usize)> {
        let mut own = take(bytes, at, self.size)?;
        if let Some(size) = self.inner.fixed_size() {
            own = take(own, 0, size)?;
        }
        let value = match self.inner.read(limits, own, 0)?.0 {
            // The zeros a text is filled up with are not part of it.
            Value::String(text) => Value::String(text.trim_end_matches('\0').to_string()),
            value => value,
        };
        Ok((value, at + self.size))
    }

    fn size(&self, _: &Limits, _: Option<&Value>) -> DynamicResult<usize> {
        Ok(self.size)
    }

    fn write(
        &self,
        limits: &Limits,
        value: Option<&Value>,
        out: &mut [u8],
        at: usize,
    ) -> DynamicResult<usize> {
        let bytes = self.inner.encode(limits, value)?;
        // Cut to size, it would be another value.
        if bytes.len() > self.size {
            return Err(cannot_encode(format!(
                "{} bytes, for a type of {}",
                bytes.len(),
                self.size
            )));
        }
        put(out, at, &bytes)?;
        // The rest is zeros already.
        Ok(at.saturating_add(self.size))
    }
}

/// How many bytes there are, before them.
pub(crate) struct SizePrefix<'a> {
    pub inner: Codec<'a>,
    pub prefix: Codec<'a>,
}

impl<'a> SizePrefix<'a> {
    pub(crate) fn codec(inner: Codec<'a>, prefix: Codec<'a>) -> Codec<'a> {
        let size = fixed_sum([prefix.fixed_size(), inner.fixed_size()]);
        Codec::new(size, SizePrefix { inner, prefix })
    }
}

impl Layout for SizePrefix<'_> {
    fn read(&self, limits: &Limits, bytes: &[u8], at: usize) -> DynamicResult<(Value, usize)> {
        let (length, at) = self.prefix.read_length(limits, bytes, at)?;
        let own = take(bytes, at, length)?;
        Ok((self.inner.read(limits, own, 0)?.0, at + length))
    }

    fn size(&self, limits: &Limits, value: Option<&Value>) -> DynamicResult<usize> {
        let inner = self.inner.size(limits, value)?;
        let prefix = self.prefix.size(limits, Some(&(inner as u128).into()))?;
        Ok(inner.saturating_add(prefix))
    }

    fn write(
        &self,
        limits: &Limits,
        value: Option<&Value>,
        out: &mut [u8],
        at: usize,
    ) -> DynamicResult<usize> {
        let bytes = self.inner.encode(limits, value)?;
        let length = (bytes.len() as u128).into();
        let at = self.prefix.write(limits, Some(&length), out, at)?;
        put(out, at, &bytes)
    }
}

/// Bytes up to a mark.
pub(crate) struct Sentinel<'a> {
    pub inner: Codec<'a>,
    /// Never empty, and short: it is looked for at every byte.
    pub sentinel: Vec<u8>,
}

/// The longest sentinel a value may end with.
const MAX_SENTINEL: usize = 64;

pub(crate) fn check_sentinel(sentinel: &[u8]) -> DynamicResult<()> {
    match sentinel.len() {
        // It would end every value before its first byte.
        0 => Err(DynamicError::InvalidType(
            "a sentinel holds no bytes".into(),
        )),
        1..=MAX_SENTINEL => Ok(()),
        length => Err(DynamicError::InvalidType(format!(
            "a sentinel holds {length} bytes, over {MAX_SENTINEL}"
        ))),
    }
}

impl<'a> Sentinel<'a> {
    pub(crate) fn codec(inner: Codec<'a>, sentinel: Vec<u8>) -> DynamicResult<Codec<'a>> {
        check_sentinel(&sentinel)?;
        let size = fixed_sum([inner.fixed_size(), Some(sentinel.len())]);
        Ok(Codec::new(size, Sentinel { inner, sentinel }))
    }

    fn find(&self, bytes: &[u8]) -> Option<usize> {
        bytes
            .windows(self.sentinel.len())
            .position(|window| window == self.sentinel)
    }
}

impl Layout for Sentinel<'_> {
    fn read(&self, limits: &Limits, bytes: &[u8], at: usize) -> DynamicResult<(Value, usize)> {
        let rest = &bytes[at..];
        let length = self
            .find(rest)
            .ok_or_else(|| cannot_decode("a value does not end with its sentinel"))?;
        limits.spend_bytes(length)?;
        let value = self.inner.read(limits, &rest[..length], 0)?.0;
        Ok((value, at + length + self.sentinel.len()))
    }

    fn size(&self, limits: &Limits, value: Option<&Value>) -> DynamicResult<usize> {
        let inner = self.inner.size(limits, value)?;
        Ok(inner.saturating_add(self.sentinel.len()))
    }

    fn write(
        &self,
        limits: &Limits,
        value: Option<&Value>,
        out: &mut [u8],
        at: usize,
    ) -> DynamicResult<usize> {
        let mut bytes = self.inner.encode(limits, value)?;
        let length = bytes.len();
        bytes.extend_from_slice(&self.sentinel);
        // It is read up to the first sentinel, which may be inside the value or
        // begin in its last bytes.
        if self.find(&bytes) != Some(length) {
            return Err(cannot_encode("the value holds the sentinel that ends it"));
        }
        put(out, at, &bytes)
    }
}

/// Constants before and after the value, which are checked and not shown.
pub(crate) struct Hidden<'a> {
    pub before: Vec<u8>,
    pub inner: Codec<'a>,
    pub after: Vec<u8>,
}

impl<'a> Hidden<'a> {
    pub(crate) fn codec(self) -> Codec<'a> {
        let size = fixed_sum([
            Some(self.before.len()),
            self.inner.fixed_size(),
            Some(self.after.len()),
        ]);
        Codec::new(size, self)
    }
}

impl Layout for Hidden<'_> {
    fn read(&self, limits: &Limits, bytes: &[u8], at: usize) -> DynamicResult<(Value, usize)> {
        limits.spend_bytes(self.before.len() + self.after.len())?;
        let at = read_constant(bytes, at, &self.before)?;
        let (value, at) = self.inner.read(limits, bytes, at)?;
        Ok((value, read_constant(bytes, at, &self.after)?))
    }

    fn size(&self, limits: &Limits, value: Option<&Value>) -> DynamicResult<usize> {
        let inner = self.inner.size(limits, value)?;
        Ok(inner.saturating_add(self.before.len() + self.after.len()))
    }

    fn write(
        &self,
        limits: &Limits,
        value: Option<&Value>,
        out: &mut [u8],
        at: usize,
    ) -> DynamicResult<usize> {
        let at = put(out, at, &self.before)?;
        let at = self.inner.write(limits, value, out, at)?;
        put(out, at, &self.after)
    }
}

#[derive(Clone, Copy)]
pub(crate) enum Move {
    Before(PreOffsetStrategy),
    After(PostOffsetStrategy),
}

/// A move of the cursor before or after the value. `padded` makes room for it,
/// the others move over what is there.
pub(crate) struct Offset<'a> {
    inner: Codec<'a>,
    offset: i64,
    moves: Move,
}

impl<'a> Offset<'a> {
    pub(crate) fn codec(inner: Codec<'a>, offset: i64, moves: Move) -> DynamicResult<Codec<'a>> {
        let codec = Offset {
            inner,
            offset,
            moves,
        };
        let size = match codec.inner.fixed_size() {
            Some(size) => Some(codec.resize(size)?),
            None => None,
        };
        Ok(Codec::new(size, codec))
    }

    fn resize(&self, size: usize) -> DynamicResult<usize> {
        let padded = matches!(
            self.moves,
            Move::Before(PreOffsetStrategy::Padded) | Move::After(PostOffsetStrategy::Padded)
        );
        if !padded {
            return Ok(size);
        }
        let resized = i128::try_from(size).unwrap_or(i128::MAX) + i128::from(self.offset);
        if resized < 0 {
            return Err(DynamicError::InvalidType(format!(
                "a padding of {} on {size} bytes",
                self.offset
            )));
        }
        Ok(usize::try_from(resized).unwrap_or(usize::MAX))
    }

    /// The cursor after the move that comes before the value.
    fn before(&self, at: usize, length: usize) -> DynamicResult<usize> {
        match self.moves {
            Move::After(_) => Ok(at),
            Move::Before(PreOffsetStrategy::Absolute) => self.absolute(length),
            Move::Before(PreOffsetStrategy::Padded | PreOffsetStrategy::Relative) => {
                self.from(at, length)
            }
            Move::Before(strategy) => Err(unknown(strategy)),
        }
    }

    /// The cursor after the move that comes after the value, which started at
    /// `start` and ended at `end`.
    fn after(&self, start: usize, end: usize, length: usize) -> DynamicResult<usize> {
        match self.moves {
            // The value may have moved it past the end.
            Move::Before(_) if end > length => Err(self.outside(length)),
            Move::Before(_) => Ok(end),
            Move::After(PostOffsetStrategy::Absolute) => self.absolute(length),
            Move::After(PostOffsetStrategy::PreOffset) => self.from(start, length),
            Move::After(PostOffsetStrategy::Padded | PostOffsetStrategy::Relative) => {
                self.from(end, length)
            }
            Move::After(strategy) => Err(unknown(strategy)),
        }
    }

    fn from(&self, at: usize, length: usize) -> DynamicResult<usize> {
        usize::try_from(at as i128 + i128::from(self.offset))
            .ok()
            .filter(|at| *at <= length)
            .ok_or_else(|| self.outside(length))
    }

    /// A place counted from the start, or from the end when negative.
    fn absolute(&self, length: usize) -> DynamicResult<usize> {
        if self.offset >= 0 {
            return self.from(0, length);
        }
        match i128::try_from(length) {
            Ok(length) if length > 0 => Ok(i128::from(self.offset).rem_euclid(length) as usize),
            _ => Ok(0),
        }
    }

    fn outside(&self, length: usize) -> DynamicError {
        DynamicError::InvalidType(format!(
            "an offset of {} leaves the {length} bytes there are",
            self.offset
        ))
    }
}

fn unknown(strategy: impl std::fmt::Debug) -> DynamicError {
    DynamicError::InvalidType(format!("the offset strategy {strategy:?} is not known"))
}

impl Layout for Offset<'_> {
    fn read(&self, limits: &Limits, bytes: &[u8], at: usize) -> DynamicResult<(Value, usize)> {
        let start = self.before(at, bytes.len())?;
        let (value, end) = self.inner.read(limits, bytes, start)?;
        Ok((value, self.after(at, end, bytes.len())?))
    }

    fn size(&self, limits: &Limits, value: Option<&Value>) -> DynamicResult<usize> {
        self.resize(self.inner.size(limits, value)?)
    }

    fn write(
        &self,
        limits: &Limits,
        value: Option<&Value>,
        out: &mut [u8],
        at: usize,
    ) -> DynamicResult<usize> {
        let start = self.before(at, out.len())?;
        let end = self.inner.write(limits, value, out, start)?;
        self.after(at, end, out.len())
    }
}
