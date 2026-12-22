//! Types that hold no other: numbers, text, bytes and keys.

use crate::codec::{cannot_decode, cannot_encode, put, take, unexpected, Codec, Layout};
use crate::encoding::{decode_bytes, encode_bytes, encoding_work};
use crate::limits::Limits;
use crate::value::{NumberValue, Value};
use codama_dynamic_core::{DynamicError, DynamicResult};
use codama_nodes::{BytesEncoding, FloatFormat, IntegerFormat};
use indexmap::IndexMap;

fn number(value: Option<&Value>) -> DynamicResult<NumberValue> {
    match value {
        Some(Value::Number(number)) => Ok(*number),
        other => Err(unexpected("a number", other)),
    }
}

pub(crate) struct Integer {
    pub format: IntegerFormat,
    pub big_endian: bool,
}

impl Integer {
    pub(crate) fn codec<'a>(format: IntegerFormat, big_endian: bool) -> DynamicResult<Codec<'a>> {
        let size = match format {
            IntegerFormat::U8 | IntegerFormat::I8 => Some(1),
            IntegerFormat::U16 | IntegerFormat::I16 => Some(2),
            IntegerFormat::U32 | IntegerFormat::I32 => Some(4),
            IntegerFormat::U64 | IntegerFormat::I64 => Some(8),
            IntegerFormat::U128 | IntegerFormat::I128 => Some(16),
            IntegerFormat::ShortU16 => None,
            _ => {
                return Err(DynamicError::InvalidType(format!(
                    "the integer format {format:?} is not known"
                )))
            }
        };
        Ok(Codec::new(size, Integer { format, big_endian }))
    }

    /// The bytes of `n`. One the format cannot hold is refused: cut to size, it
    /// would be another number.
    fn bytes(&self, n: NumberValue) -> DynamicResult<Vec<u8>> {
        let little = match self.format {
            IntegerFormat::U8 => n.to_integer::<u8>().map(|n| n.to_le_bytes().to_vec()),
            IntegerFormat::U16 => n.to_integer::<u16>().map(|n| n.to_le_bytes().to_vec()),
            IntegerFormat::U32 => n.to_integer::<u32>().map(|n| n.to_le_bytes().to_vec()),
            IntegerFormat::U64 => n.to_integer::<u64>().map(|n| n.to_le_bytes().to_vec()),
            IntegerFormat::U128 => n.to_integer::<u128>().map(|n| n.to_le_bytes().to_vec()),
            IntegerFormat::I8 => n.to_integer::<i8>().map(|n| n.to_le_bytes().to_vec()),
            IntegerFormat::I16 => n.to_integer::<i16>().map(|n| n.to_le_bytes().to_vec()),
            IntegerFormat::I32 => n.to_integer::<i32>().map(|n| n.to_le_bytes().to_vec()),
            IntegerFormat::I64 => n.to_integer::<i64>().map(|n| n.to_le_bytes().to_vec()),
            IntegerFormat::I128 => n.to_integer::<i128>().map(|n| n.to_le_bytes().to_vec()),
            // It has no byte order.
            IntegerFormat::ShortU16 => {
                if let Some(n) = n.to_integer::<u16>() {
                    return Ok(short_u16_bytes(n));
                }
                None
            }
            _ => None,
        };
        let mut bytes = little.ok_or_else(|| {
            let format = format!("{:?}", self.format).to_lowercase();
            let number = Value::Number(n).describe();
            cannot_encode(format!("{number} does not fit in {format}"))
        })?;
        if self.big_endian {
            bytes.reverse();
        }
        Ok(bytes)
    }
}

impl Layout for Integer {
    fn read(&self, _: &Limits, bytes: &[u8], at: usize) -> DynamicResult<(Value, usize)> {
        let size = match self.format {
            IntegerFormat::U8 | IntegerFormat::I8 => 1,
            IntegerFormat::U16 | IntegerFormat::I16 => 2,
            IntegerFormat::U32 | IntegerFormat::I32 => 4,
            IntegerFormat::U64 | IntegerFormat::I64 => 8,
            IntegerFormat::U128 | IntegerFormat::I128 => 16,
            _ => {
                let (n, at) = read_short_u16(bytes, at)?;
                return Ok((n.into(), at));
            }
        };
        let mut little = [0u8; 16];
        little[..size].copy_from_slice(take(bytes, at, size)?);
        if self.big_endian {
            little[..size].reverse();
        }
        let signed = matches!(
            self.format,
            IntegerFormat::I8
                | IntegerFormat::I16
                | IntegerFormat::I32
                | IntegerFormat::I64
                | IntegerFormat::I128
        );
        let value = if signed {
            // Up to the top, so that the sign comes along on the way back.
            let shift = 128 - 8 * size as u32;
            Value::from((i128::from_le_bytes(little) << shift) >> shift)
        } else {
            Value::from(u128::from_le_bytes(little))
        };
        Ok((value, at + size))
    }

    fn size(&self, _: &Limits, value: Option<&Value>) -> DynamicResult<usize> {
        Ok(self.bytes(number(value)?)?.len())
    }

    fn write(
        &self,
        _: &Limits,
        value: Option<&Value>,
        out: &mut [u8],
        at: usize,
    ) -> DynamicResult<usize> {
        put(out, at, &self.bytes(number(value)?)?)
    }
}

fn short_u16_bytes(mut value: u16) -> Vec<u8> {
    let mut bytes = Vec::with_capacity(3);
    while value > 0x7f {
        bytes.push((value & 0x7f) as u8 | 0x80);
        value >>= 7;
    }
    bytes.push(value as u8);
    bytes
}

fn read_short_u16(bytes: &[u8], at: usize) -> DynamicResult<(u16, usize)> {
    let mut value = 0u32;
    for index in 0..3 {
        let byte = take(bytes, at + index, 1)?[0];
        value |= u32::from(byte & 0x7f) << (index * 7);
        if byte & 0x80 == 0 {
            // A last byte of zero adds nothing: the value fits in fewer bytes,
            // and Agave refuses the longer spelling.
            if index > 0 && byte == 0 {
                return Err(cannot_decode("shortU16 is longer than its value needs"));
            }
            let value =
                u16::try_from(value).map_err(|_| cannot_decode("shortU16 is over 65535"))?;
            return Ok((value, at + index + 1));
        }
    }
    Err(cannot_decode("shortU16 is over three bytes"))
}

pub(crate) struct Float {
    double: bool,
    big_endian: bool,
}

impl Float {
    pub(crate) fn codec<'a>(format: FloatFormat, big_endian: bool) -> DynamicResult<Codec<'a>> {
        let double = match format {
            FloatFormat::F32 => false,
            FloatFormat::F64 => true,
            _ => {
                return Err(DynamicError::InvalidType(format!(
                    "the float format {format:?} is not known"
                )))
            }
        };
        let size = if double { 8 } else { 4 };
        Ok(Codec::new(Some(size), Float { double, big_endian }))
    }
}

impl Layout for Float {
    fn read(&self, _: &Limits, bytes: &[u8], at: usize) -> DynamicResult<(Value, usize)> {
        let size = if self.double { 8 } else { 4 };
        let mut little = [0u8; 8];
        little[..size].copy_from_slice(take(bytes, at, size)?);
        if self.big_endian {
            little[..size].reverse();
        }
        let value = if self.double {
            f64::from_le_bytes(little)
        } else {
            f64::from(f32::from_bits(u64::from_le_bytes(little) as u32))
        };
        Ok((value.into(), at + size))
    }

    fn size(&self, _: &Limits, _: Option<&Value>) -> DynamicResult<usize> {
        Ok(if self.double { 8 } else { 4 })
    }

    fn write(
        &self,
        _: &Limits,
        value: Option<&Value>,
        out: &mut [u8],
        at: usize,
    ) -> DynamicResult<usize> {
        let n = number(value)?.as_f64();
        let mut bytes = if self.double {
            n.to_le_bytes().to_vec()
        } else {
            (n as f32).to_le_bytes().to_vec()
        };
        if self.big_endian {
            bytes.reverse();
        }
        put(out, at, &bytes)
    }
}

pub(crate) struct Boolean<'a> {
    pub size: Codec<'a>,
}

impl Layout for Boolean<'_> {
    fn read(&self, limits: &Limits, bytes: &[u8], at: usize) -> DynamicResult<(Value, usize)> {
        let (number, at) = self.size.read_number(limits, bytes, at)?;
        Ok((Value::Bool(!number.is_zero()), at))
    }

    fn size(&self, limits: &Limits, value: Option<&Value>) -> DynamicResult<usize> {
        self.size.size(limits, Some(&flag(value)?))
    }

    fn write(
        &self,
        limits: &Limits,
        value: Option<&Value>,
        out: &mut [u8],
        at: usize,
    ) -> DynamicResult<usize> {
        self.size.write(limits, Some(&flag(value)?), out, at)
    }
}

fn flag(value: Option<&Value>) -> DynamicResult<Value> {
    match value {
        Some(Value::Bool(b)) => Ok(u8::from(*b).into()),
        other => Err(unexpected("a boolean", other)),
    }
}

/// Bytes up to the end.
pub(crate) struct Bytes;

impl Bytes {
    fn of(value: Option<&Value>) -> DynamicResult<&[u8]> {
        match value {
            Some(Value::Bytes(bytes)) => Ok(bytes),
            other => Err(unexpected("bytes", other)),
        }
    }
}

impl Layout for Bytes {
    fn read(&self, limits: &Limits, bytes: &[u8], at: usize) -> DynamicResult<(Value, usize)> {
        let rest = take(bytes, at, bytes.len().saturating_sub(at))?;
        limits.spend_bytes(rest.len())?;
        Ok((Value::Bytes(rest.to_vec()), bytes.len()))
    }

    fn size(&self, _: &Limits, value: Option<&Value>) -> DynamicResult<usize> {
        Ok(Self::of(value)?.len())
    }

    fn write(
        &self,
        limits: &Limits,
        value: Option<&Value>,
        out: &mut [u8],
        at: usize,
    ) -> DynamicResult<usize> {
        let bytes = Self::of(value)?;
        limits.spend_bytes(bytes.len())?;
        put(out, at, bytes)
    }
}

/// Text up to the end, whose bytes are those its encoding stands for.
pub(crate) struct Text {
    pub encoding: BytesEncoding,
}

impl Text {
    fn bytes(&self, limits: &Limits, value: Option<&Value>) -> DynamicResult<Vec<u8>> {
        match value {
            Some(Value::String(text)) => {
                limits.spend(encoding_work(self.encoding, text.len()))?;
                decode_bytes(self.encoding, text)
            }
            other => Err(unexpected("a string", other)),
        }
    }
}

impl Layout for Text {
    fn read(&self, limits: &Limits, bytes: &[u8], at: usize) -> DynamicResult<(Value, usize)> {
        let rest = take(bytes, at, bytes.len().saturating_sub(at))?;
        limits.spend(encoding_work(self.encoding, rest.len()))?;
        Ok((
            Value::String(encode_bytes(self.encoding, rest)?),
            bytes.len(),
        ))
    }

    fn size(&self, limits: &Limits, value: Option<&Value>) -> DynamicResult<usize> {
        Ok(self.bytes(limits, value)?.len())
    }

    fn write(
        &self,
        limits: &Limits,
        value: Option<&Value>,
        out: &mut [u8],
        at: usize,
    ) -> DynamicResult<usize> {
        put(out, at, &self.bytes(limits, value)?)
    }
}

pub(crate) struct PublicKey;

/// The key an address in base58 spells.
pub(crate) fn parse_address(address: &str) -> DynamicResult<[u8; 32]> {
    let mut key = [0; 32];
    // The longest address has 44 digits. It is decoded into the 32 bytes there
    // are, so a longer text costs no more.
    match bs58::decode(address.as_bytes()).onto(&mut key) {
        Ok(32) if address.len() <= 44 => Ok(key),
        _ => Err(unexpected(
            "an address",
            Some(&Value::String(address.chars().take(64).collect())),
        )),
    }
}

impl Layout for PublicKey {
    fn read(&self, _: &Limits, bytes: &[u8], at: usize) -> DynamicResult<(Value, usize)> {
        let mut key = [0; 32];
        key.copy_from_slice(take(bytes, at, 32)?);
        Ok((Value::PublicKey(key), at + 32))
    }

    fn size(&self, _: &Limits, _: Option<&Value>) -> DynamicResult<usize> {
        Ok(32)
    }

    fn write(
        &self,
        _: &Limits,
        value: Option<&Value>,
        out: &mut [u8],
        at: usize,
    ) -> DynamicResult<usize> {
        match value {
            Some(Value::PublicKey(key)) => put(out, at, key),
            Some(Value::String(address)) => put(out, at, &parse_address(address)?),
            other => Err(unexpected("a public key", other)),
        }
    }
}

/// An instruction without data.
pub(crate) struct Unit;

impl Layout for Unit {
    fn read(&self, _: &Limits, _: &[u8], at: usize) -> DynamicResult<(Value, usize)> {
        Ok((Value::Struct(IndexMap::new()), at))
    }

    fn size(&self, _: &Limits, _: Option<&Value>) -> DynamicResult<usize> {
        Ok(0)
    }

    fn write(
        &self,
        _: &Limits,
        value: Option<&Value>,
        _: &mut [u8],
        at: usize,
    ) -> DynamicResult<usize> {
        match value {
            None => Ok(at),
            Some(Value::Struct(fields)) if fields.is_empty() => Ok(at),
            // Nothing would be written of it.
            other => Err(unexpected("no data", other)),
        }
    }
}
