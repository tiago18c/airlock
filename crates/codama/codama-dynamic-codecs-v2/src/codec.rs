use crate::limits::{Limits, MAX_ENCODED_BYTES};
use crate::value::{NumberValue, Value};
use codama_dynamic_core::{DynamicError, DynamicResult};
use std::rc::Rc;

/// How one kind of type is laid out.
///
/// Bytes are read and written by position, as in `@solana/codecs`: an offset may
/// move the cursor back, or to a place counted from the end. A value is measured
/// before it is written, for the same reason.
pub(crate) trait Layout {
    /// Reads from `at`, and says where the next type starts. `at` is never past
    /// the end, nor is what this gives.
    fn read(&self, limits: &Limits, bytes: &[u8], at: usize) -> DynamicResult<(Value, usize)>;

    /// How many bytes `value` takes. Only asked of a codec without a fixed size.
    fn size(&self, limits: &Limits, value: Option<&Value>) -> DynamicResult<usize>;

    /// Writes at `at`, and says where the next type goes. `None` is a value left
    /// out, which a default or an option may stand in for.
    fn write(
        &self,
        limits: &Limits,
        value: Option<&Value>,
        out: &mut [u8],
        at: usize,
    ) -> DynamicResult<usize>;
}

/// A codec within another.
#[derive(Clone)]
pub(crate) struct Codec<'a>(Rc<Laid<dyn Layout + 'a>>);

struct Laid<L: ?Sized> {
    fixed_size: Option<usize>,
    layout: L,
}

impl<'a> Codec<'a> {
    pub(crate) fn new(fixed_size: Option<usize>, layout: impl Layout + 'a) -> Self {
        Self(Rc::new(Laid { fixed_size, layout }))
    }

    pub(crate) fn fixed_size(&self) -> Option<usize> {
        self.0.fixed_size
    }

    pub(crate) fn read(
        &self,
        limits: &Limits,
        bytes: &[u8],
        at: usize,
    ) -> DynamicResult<(Value, usize)> {
        let _level = limits.enter()?;
        limits.spend(1)?;
        self.0.layout.read(limits, bytes, at)
    }

    pub(crate) fn size(&self, limits: &Limits, value: Option<&Value>) -> DynamicResult<usize> {
        if let Some(size) = self.0.fixed_size {
            return Ok(size);
        }
        let _level = limits.enter()?;
        limits.spend(1)?;
        self.0.layout.size(limits, value)
    }

    pub(crate) fn write(
        &self,
        limits: &Limits,
        value: Option<&Value>,
        out: &mut [u8],
        at: usize,
    ) -> DynamicResult<usize> {
        let _level = limits.enter()?;
        limits.spend(1)?;
        self.0.layout.write(limits, value, out, at)
    }

    /// The bytes of a value on its own.
    pub(crate) fn encode(&self, limits: &Limits, value: Option<&Value>) -> DynamicResult<Vec<u8>> {
        let size = self.size(limits, value)?;
        if size > MAX_ENCODED_BYTES {
            return Err(DynamicError::CannotEncode(format!(
                "{size} bytes, over the {MAX_ENCODED_BYTES} a value may take"
            )));
        }
        limits.spend_bytes(size)?;
        let mut out = vec![0; size];
        self.write(limits, value, &mut out, 0)?;
        Ok(out)
    }

    /// Reads a length, a count, a discriminator or a flag.
    pub(crate) fn read_number(
        &self,
        limits: &Limits,
        bytes: &[u8],
        at: usize,
    ) -> DynamicResult<(NumberValue, usize)> {
        match self.read(limits, bytes, at)? {
            (Value::Number(number), at) => Ok((number, at)),
            (other, _) => Err(DynamicError::UnexpectedValue {
                expected: "a number".into(),
                actual: other.describe(),
            }),
        }
    }

    /// [`Self::read_number`], for a length or a count. One no input can have is
    /// refused: cut to size, 2^64 would read as 0.
    pub(crate) fn read_length(
        &self,
        limits: &Limits,
        bytes: &[u8],
        at: usize,
    ) -> DynamicResult<(usize, usize)> {
        let (number, at) = self.read_number(limits, bytes, at)?;
        let length = number
            .to_integer()
            .ok_or_else(|| cannot_decode("a length or a count is out of range"))?;
        Ok((length, at))
    }
}

pub(crate) fn cannot_decode(message: impl Into<String>) -> DynamicError {
    DynamicError::CannotDecode(message.into())
}

pub(crate) fn cannot_encode(message: impl Into<String>) -> DynamicError {
    DynamicError::CannotEncode(message.into())
}

pub(crate) fn unexpected(expected: &str, actual: Option<&Value>) -> DynamicError {
    DynamicError::UnexpectedValue {
        expected: expected.into(),
        actual: actual.map_or_else(|| "no value".into(), Value::describe),
    }
}

/// `length` bytes from `at`.
pub(crate) fn take(bytes: &[u8], at: usize, length: usize) -> DynamicResult<&[u8]> {
    let rest = bytes.get(at..).unwrap_or_default();
    rest.get(..length).ok_or_else(|| {
        cannot_decode(format!(
            "{length} bytes needed at {at}, and {} are left",
            rest.len()
        ))
    })
}

/// Writes `bytes` at `at`, over what is there.
pub(crate) fn put(out: &mut [u8], at: usize, bytes: &[u8]) -> DynamicResult<usize> {
    if bytes.is_empty() {
        return Ok(at);
    }
    let end = at.saturating_add(bytes.len());
    out.get_mut(at..end)
        .ok_or_else(|| cannot_encode("an offset moved a value past its end"))?
        .copy_from_slice(bytes);
    Ok(end)
}

/// The size of parts one after the other, when each has a fixed one.
pub(crate) fn fixed_sum(sizes: impl IntoIterator<Item = Option<usize>>) -> Option<usize> {
    sizes
        .into_iter()
        .try_fold(0usize, |sum, size| Some(sum.saturating_add(size?)))
}
