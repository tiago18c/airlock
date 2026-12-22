//! Types that hold others.

use crate::codec::{cannot_decode, cannot_encode, fixed_sum, put, take, unexpected, Codec, Layout};
use crate::limits::Limits;
use crate::value::{NumberValue, Value};
use crate::values::DefaultValue;
use codama_dynamic_core::{DynamicError, DynamicResult};
use codama_nodes::SentinelCountStrategy;
use indexmap::IndexMap;
use std::cell::OnceCell;
use std::collections::{HashMap, HashSet};
use std::rc::{Rc, Weak};

// ---------------------------------------------------------------- structs

pub(crate) struct Struct<'a> {
    pub fields: Vec<(&'a str, Codec<'a>)>,
}

impl<'a> Struct<'a> {
    pub(crate) fn codec(fields: Vec<(&'a str, Codec<'a>)>) -> Codec<'a> {
        let size = fixed_sum(fields.iter().map(|(_, codec)| codec.fixed_size()));
        Codec::new(size, Struct { fields })
    }

    /// The value of each field. A struct left out has none of them.
    fn values<'v>(
        &'v self,
        value: Option<&'v Value>,
    ) -> DynamicResult<impl Iterator<Item = (&'v str, &'v Codec<'a>, Option<&'v Value>)>> {
        let values = match value {
            None => None,
            Some(Value::Struct(values)) => Some(values),
            other => return Err(unexpected("a struct", other)),
        };
        Ok(self.fields.iter().map(move |(name, codec)| {
            let value = values.and_then(|values| values.get(*name));
            (*name, codec, value)
        }))
    }
}

fn in_field(name: &str) -> impl FnOnce(DynamicError) -> DynamicError + '_ {
    move |source| DynamicError::Field {
        field: name.to_string(),
        source: Box::new(source),
    }
}

impl Layout for Struct<'_> {
    fn read(&self, limits: &Limits, bytes: &[u8], mut at: usize) -> DynamicResult<(Value, usize)> {
        let mut values = IndexMap::new();
        for (name, codec) in &self.fields {
            let value;
            (value, at) = codec.read(limits, bytes, at)?;
            limits.spend_bytes(name.len())?;
            values.insert(name.to_string(), value);
        }
        Ok((Value::Struct(values), at))
    }

    fn size(&self, limits: &Limits, value: Option<&Value>) -> DynamicResult<usize> {
        let mut total = 0usize;
        for (name, codec, value) in self.values(value)? {
            let size = codec.size(limits, value).map_err(in_field(name))?;
            total = total.saturating_add(size);
        }
        Ok(total)
    }

    fn write(
        &self,
        limits: &Limits,
        value: Option<&Value>,
        out: &mut [u8],
        mut at: usize,
    ) -> DynamicResult<usize> {
        for (name, codec, value) in self.values(value)? {
            at = codec
                .write(limits, value, out, at)
                .map_err(in_field(name))?;
        }
        Ok(at)
    }
}

/// A field with a default: written when the value is left out, and always when
/// the field is `omitted`.
pub(crate) struct Defaulted<'a> {
    pub inner: Codec<'a>,
    pub default: DefaultValue<'a>,
    pub omitted: bool,
}

impl Defaulted<'_> {
    fn value<'v>(
        &'v self,
        limits: &Limits,
        value: Option<&'v Value>,
    ) -> DynamicResult<Option<&'v Value>> {
        if self.omitted || value.is_none() {
            return self.default.get(limits).map(Some);
        }
        Ok(value)
    }
}

impl Layout for Defaulted<'_> {
    fn read(&self, limits: &Limits, bytes: &[u8], at: usize) -> DynamicResult<(Value, usize)> {
        self.inner.read(limits, bytes, at)
    }

    fn size(&self, limits: &Limits, value: Option<&Value>) -> DynamicResult<usize> {
        self.inner.size(limits, self.value(limits, value)?)
    }

    fn write(
        &self,
        limits: &Limits,
        value: Option<&Value>,
        out: &mut [u8],
        at: usize,
    ) -> DynamicResult<usize> {
        self.inner
            .write(limits, self.value(limits, value)?, out, at)
    }
}

// ---------------------------------------------------------------- tuples

pub(crate) struct Tuple<'a> {
    pub items: Vec<Codec<'a>>,
}

impl<'a> Tuple<'a> {
    pub(crate) fn codec(items: Vec<Codec<'a>>) -> Codec<'a> {
        let size = fixed_sum(items.iter().map(Codec::fixed_size));
        Codec::new(size, Tuple { items })
    }

    fn values<'v>(&self, value: Option<&'v Value>) -> DynamicResult<&'v [Value]> {
        let values = items_of(value, "a tuple")?;
        if values.len() != self.items.len() {
            return Err(cannot_encode(format!(
                "a tuple of {} items, for one of {}",
                values.len(),
                self.items.len()
            )));
        }
        Ok(values)
    }
}

fn items_of<'v>(value: Option<&'v Value>, expected: &str) -> DynamicResult<&'v [Value]> {
    match value {
        Some(Value::Array(items) | Value::Set(items) | Value::Tuple(items)) => Ok(items),
        other => Err(unexpected(expected, other)),
    }
}

impl Layout for Tuple<'_> {
    fn read(&self, limits: &Limits, bytes: &[u8], mut at: usize) -> DynamicResult<(Value, usize)> {
        let mut values = Vec::with_capacity(self.items.len());
        for codec in &self.items {
            let value;
            (value, at) = codec.read(limits, bytes, at)?;
            values.push(value);
        }
        Ok((Value::Tuple(values), at))
    }

    fn size(&self, limits: &Limits, value: Option<&Value>) -> DynamicResult<usize> {
        let values = self.values(value)?;
        self.items
            .iter()
            .zip(values)
            .try_fold(0usize, |total, (codec, value)| {
                Ok(total.saturating_add(codec.size(limits, Some(value))?))
            })
    }

    fn write(
        &self,
        limits: &Limits,
        value: Option<&Value>,
        out: &mut [u8],
        mut at: usize,
    ) -> DynamicResult<usize> {
        for (codec, value) in self.items.iter().zip(self.values(value)?) {
            at = codec.write(limits, Some(value), out, at)?;
        }
        Ok(at)
    }
}

// ---------------------------------------------------------------- lists and maps

pub(crate) enum Count<'a> {
    Fixed(usize),
    Prefixed(Codec<'a>),
    /// Items up to the end.
    Remainder,
    /// Items up to these bytes, which are never none.
    Sentinel {
        bytes: Vec<u8>,
        strategy: SentinelCountStrategy,
    },
}

impl Count<'_> {
    pub(crate) fn fixed_size(&self, item: Option<usize>) -> Option<usize> {
        match self {
            Count::Fixed(0) => Some(0),
            Count::Fixed(count) => Some(item?.saturating_mul(*count)),
            _ => None,
        }
    }

    /// Items that take no bytes never reach what ends the list.
    pub(crate) fn check_item(&self, item: Option<usize>) -> DynamicResult<()> {
        match self {
            Count::Remainder | Count::Sentinel { .. } if item == Some(0) => {
                Err(DynamicError::InvalidType(
                    "a list that ends where its bytes do holds items of no bytes".into(),
                ))
            }
            _ => Ok(()),
        }
    }

    fn read(
        &self,
        limits: &Limits,
        bytes: &[u8],
        mut at: usize,
        mut read_item: impl FnMut(usize) -> DynamicResult<usize>,
    ) -> DynamicResult<usize> {
        let count = match self {
            Count::Fixed(count) => *count,
            Count::Prefixed(prefix) => {
                let count;
                (count, at) = prefix.read_length(limits, bytes, at)?;
                count
            }
            _ => {
                while !self.ends(limits, bytes, &mut at)? {
                    at = advance(at, read_item(at)?)?;
                }
                return Ok(at);
            }
        };
        for _ in 0..count {
            at = read_item(at)?;
        }
        Ok(at)
    }

    /// Whether a list without a count ends at `at`, which is then moved past
    /// what ends it.
    fn ends(&self, limits: &Limits, bytes: &[u8], at: &mut usize) -> DynamicResult<bool> {
        let Count::Sentinel {
            bytes: sentinel,
            strategy,
        } = self
        else {
            return Ok(*at >= bytes.len());
        };
        limits.spend_bytes(sentinel.len())?;
        match take(bytes, *at, sentinel.len()) {
            Ok(next) if next == sentinel => {
                *at += sentinel.len();
                Ok(true)
            }
            Ok(_) => Ok(false),
            Err(_) if *strategy == SentinelCountStrategy::Required => {
                Err(cannot_decode("a list does not end with its sentinel"))
            }
            Err(_) => Ok(true),
        }
    }

    /// [`Self::check_item`], for an item that could have taken some: it would
    /// not be read back.
    fn check_written(&self, start: usize, end: usize) -> DynamicResult<()> {
        match self {
            Count::Remainder | Count::Sentinel { .. } if end <= start => Err(cannot_encode(
                "an item of a list that ends where its bytes do takes no bytes",
            )),
            _ => Ok(()),
        }
    }

    /// What is written before the items.
    fn prefix(&self, count: usize) -> DynamicResult<Option<(&Codec<'_>, Value)>> {
        match self {
            Count::Fixed(fixed) if *fixed != count => Err(cannot_encode(format!(
                "a list of {count} items, for one of {fixed}"
            ))),
            Count::Prefixed(prefix) => Ok(Some((prefix, (count as u128).into()))),
            _ => Ok(None),
        }
    }

    /// Ends a list written up to `at`, whose items start at `starts`.
    fn finish(&self, out: &mut [u8], at: usize, starts: &[usize]) -> DynamicResult<usize> {
        let at = put(out, at, self.suffix())?;
        if let Count::Sentinel { bytes, .. } = self {
            // It is looked for before each item is read.
            let written = |start: usize| out.get(start..at).unwrap_or_default();
            if starts
                .iter()
                .any(|start| written(*start).starts_with(bytes))
            {
                return Err(cannot_encode("a list holds the sentinel that ends it"));
            }
        }
        Ok(at)
    }

    /// What is written after the items.
    fn suffix(&self) -> &[u8] {
        match self {
            Count::Sentinel { bytes, strategy } if *strategy != SentinelCountStrategy::Omitted => {
                bytes
            }
            _ => &[],
        }
    }

    fn size(
        &self,
        limits: &Limits,
        count: usize,
        items: impl IntoIterator<Item = DynamicResult<usize>>,
    ) -> DynamicResult<usize> {
        let prefix = match self.prefix(count)? {
            Some((prefix, count)) => prefix.size(limits, Some(&count))?,
            None => 0,
        };
        items
            .into_iter()
            .try_fold(prefix + self.suffix().len(), |total, size| {
                Ok(total.saturating_add(size?))
            })
    }
}

fn advance(from: usize, to: usize) -> DynamicResult<usize> {
    if to <= from {
        return Err(cannot_decode(
            "an item of a list that ends where its bytes do took no bytes",
        ));
    }
    Ok(to)
}

/// Refuses an item that is there twice, by its bytes.
#[derive(Default)]
struct Unique(HashSet<Vec<u8>>);

impl Unique {
    fn add(
        &mut self,
        limits: &Limits,
        codec: &Codec<'_>,
        item: &Value,
        index: usize,
    ) -> DynamicResult<()> {
        if self.0.insert(codec.encode(limits, Some(item))?) {
            return Ok(());
        }
        Err(cannot_encode(format!(
            "item {index} is the same as one before it"
        )))
    }
}

pub(crate) struct List<'a> {
    pub item: Codec<'a>,
    pub count: Count<'a>,
    pub is_set: bool,
}

impl List<'_> {
    fn values<'v>(&self, value: Option<&'v Value>) -> DynamicResult<&'v [Value]> {
        items_of(value, if self.is_set { "a set" } else { "an array" })
    }
}

impl Layout for List<'_> {
    fn read(&self, limits: &Limits, bytes: &[u8], at: usize) -> DynamicResult<(Value, usize)> {
        let mut items = Vec::new();
        let at = self.count.read(limits, bytes, at, |at| {
            let (item, at) = self.item.read(limits, bytes, at)?;
            items.push(item);
            Ok(at)
        })?;
        let value = if self.is_set {
            Value::Set(items)
        } else {
            Value::Array(items)
        };
        Ok((value, at))
    }

    fn size(&self, limits: &Limits, value: Option<&Value>) -> DynamicResult<usize> {
        let items = self.values(value)?;
        let sizes = items.iter().map(|item| self.item.size(limits, Some(item)));
        self.count.size(limits, items.len(), sizes)
    }

    fn write(
        &self,
        limits: &Limits,
        value: Option<&Value>,
        out: &mut [u8],
        mut at: usize,
    ) -> DynamicResult<usize> {
        let items = self.values(value)?;
        if let Some((prefix, count)) = self.count.prefix(items.len())? {
            at = prefix.write(limits, Some(&count), out, at)?;
        }
        let mut unique = Unique::default();
        let mut starts = Vec::new();
        for (index, item) in items.iter().enumerate() {
            if self.is_set {
                unique.add(limits, &self.item, item, index)?;
            }
            starts.push(at);
            at = self.item.write(limits, Some(item), out, at)?;
            self.count.check_written(starts[index], at)?;
        }
        self.count.finish(out, at, &starts)
    }
}

pub(crate) struct Map<'a> {
    pub key: Codec<'a>,
    pub value: Codec<'a>,
    pub count: Count<'a>,
}

impl Layout for Map<'_> {
    fn read(&self, limits: &Limits, bytes: &[u8], at: usize) -> DynamicResult<(Value, usize)> {
        let mut entries = Vec::new();
        let at = self.count.read(limits, bytes, at, |at| {
            let (key, at) = self.key.read(limits, bytes, at)?;
            let (value, at) = self.value.read(limits, bytes, at)?;
            entries.push((key, value));
            Ok(at)
        })?;
        Ok((Value::Map(entries), at))
    }

    fn size(&self, limits: &Limits, value: Option<&Value>) -> DynamicResult<usize> {
        let entries = entries_of(value)?;
        let sizes = entries.iter().map(|(key, value)| {
            let key = self.key.size(limits, Some(key))?;
            Ok(key.saturating_add(self.value.size(limits, Some(value))?))
        });
        self.count.size(limits, entries.len(), sizes)
    }

    fn write(
        &self,
        limits: &Limits,
        value: Option<&Value>,
        out: &mut [u8],
        mut at: usize,
    ) -> DynamicResult<usize> {
        let entries = entries_of(value)?;
        if let Some((prefix, count)) = self.count.prefix(entries.len())? {
            at = prefix.write(limits, Some(&count), out, at)?;
        }
        let mut unique = Unique::default();
        let mut starts = Vec::new();
        for (index, (key, value)) in entries.iter().enumerate() {
            unique.add(limits, &self.key, key, index)?;
            starts.push(at);
            at = self.key.write(limits, Some(key), out, at)?;
            at = self.value.write(limits, Some(value), out, at)?;
            self.count.check_written(starts[index], at)?;
        }
        self.count.finish(out, at, &starts)
    }
}

fn entries_of(value: Option<&Value>) -> DynamicResult<&[(Value, Value)]> {
    match value {
        Some(Value::Map(entries)) => Ok(entries),
        other => Err(unexpected("a map", other)),
    }
}

// ---------------------------------------------------------------- enums

pub(crate) struct Variant<'a> {
    pub name: &'a str,
    /// The discriminator as it is written, or nothing when the variant is read
    /// on its own.
    pub prefix: Vec<u8>,
    pub data: Option<Codec<'a>>,
}

impl<'a> Variant<'a> {
    pub(crate) fn codec(self) -> Codec<'a> {
        let data = match &self.data {
            Some(data) => data.fixed_size(),
            None => Some(0),
        };
        let size = fixed_sum([Some(self.prefix.len()), data]);
        Codec::new(size, self)
    }

    fn data<'v>(&self, value: Option<&'v Value>) -> DynamicResult<Option<(&Codec<'a>, &'v Value)>> {
        let data = match value {
            Some(Value::Enum { variant, data }) if variant == self.name => data,
            other => {
                return Err(unexpected(
                    &format!("the enum variant `{}`", self.name),
                    other,
                ))
            }
        };
        match (&self.data, data) {
            (None, None) => Ok(None),
            (Some(codec), Some(data)) => Ok(Some((codec, data))),
            (None, Some(_)) => Err(cannot_encode(format!(
                "the enum variant `{}` has no data",
                self.name
            ))),
            (Some(_), None) => Err(cannot_encode(format!(
                "the enum variant `{}` needs data",
                self.name
            ))),
        }
    }
}

impl Layout for Variant<'_> {
    fn read(&self, limits: &Limits, bytes: &[u8], at: usize) -> DynamicResult<(Value, usize)> {
        let mut at = read_constant(bytes, at, &self.prefix)?;
        let mut data = None;
        if let Some(codec) = &self.data {
            let value;
            (value, at) = codec.read(limits, bytes, at)?;
            data = Some(Box::new(value));
        }
        limits.spend_bytes(self.name.len())?;
        let variant = self.name.to_string();
        Ok((Value::Enum { variant, data }, at))
    }

    fn size(&self, limits: &Limits, value: Option<&Value>) -> DynamicResult<usize> {
        let data = match self.data(value)? {
            Some((codec, data)) => codec.size(limits, Some(data))?,
            None => 0,
        };
        Ok(data.saturating_add(self.prefix.len()))
    }

    fn write(
        &self,
        limits: &Limits,
        value: Option<&Value>,
        out: &mut [u8],
        at: usize,
    ) -> DynamicResult<usize> {
        let data = self.data(value)?;
        let at = put(out, at, &self.prefix)?;
        match data {
            Some((codec, data)) => codec.write(limits, Some(data), out, at),
            None => Ok(at),
        }
    }
}

pub(crate) struct Enum<'a> {
    size: Codec<'a>,
    variants: Vec<Codec<'a>>,
    /// Which variant a name or a discriminator is: the first that has it.
    by_name: HashMap<&'a str, usize>,
    by_discriminator: HashMap<u32, usize>,
}

impl<'a> Enum<'a> {
    pub(crate) fn codec(size: Codec<'a>, variants: Vec<(&'a str, u32, Codec<'a>)>) -> Codec<'a> {
        let mut by_name = HashMap::new();
        let mut by_discriminator = HashMap::new();
        for (index, (name, discriminator, _)) in variants.iter().enumerate() {
            by_name.entry(*name).or_insert(index);
            by_discriminator.entry(*discriminator).or_insert(index);
        }
        let variants: Vec<_> = variants.into_iter().map(|(_, _, codec)| codec).collect();
        let first = variants.first().and_then(Codec::fixed_size);
        let same = variants.iter().all(|codec| codec.fixed_size() == first);
        let layout = Enum {
            size,
            variants,
            by_name,
            by_discriminator,
        };
        Codec::new(first.filter(|_| same), layout)
    }

    fn variant(&self, value: Option<&Value>) -> DynamicResult<(&Codec<'a>, Option<Value>)> {
        // A variant without data may be given by its name.
        let (name, named) = match value {
            Some(Value::Enum { variant, .. }) => (variant, None),
            Some(Value::String(name)) => (name, Some(Value::unit_enum(name.as_str()))),
            other => return Err(unexpected("an enum variant", other)),
        };
        match self.by_name.get(name.as_str()) {
            Some(index) => Ok((&self.variants[*index], named)),
            None => Err(cannot_encode(format!("no enum variant is named `{name}`"))),
        }
    }
}

impl Layout for Enum<'_> {
    fn read(&self, limits: &Limits, bytes: &[u8], at: usize) -> DynamicResult<(Value, usize)> {
        let (discriminator, _) = self.size.read_number(limits, bytes, at)?;
        let index = discriminator
            .to_integer::<u32>()
            .and_then(|discriminator| self.by_discriminator.get(&discriminator))
            .ok_or_else(|| {
                let number = Value::Number(discriminator).describe();
                cannot_decode(format!("no enum variant is {number}"))
            })?;
        // It reads the discriminator again, as its own first bytes.
        self.variants[*index].read(limits, bytes, at)
    }

    fn size(&self, limits: &Limits, value: Option<&Value>) -> DynamicResult<usize> {
        let (codec, named) = self.variant(value)?;
        codec.size(limits, named.as_ref().or(value))
    }

    fn write(
        &self,
        limits: &Limits,
        value: Option<&Value>,
        out: &mut [u8],
        at: usize,
    ) -> DynamicResult<usize> {
        let (codec, named) = self.variant(value)?;
        codec.write(limits, named.as_ref().or(value), out, at)
    }
}

/// Bytes that are always the same. Anything else there is another layout.
pub(crate) fn read_constant(bytes: &[u8], at: usize, constant: &[u8]) -> DynamicResult<usize> {
    if take(bytes, at, constant.len())? != constant {
        return Err(cannot_decode(format!(
            "the {} bytes at {at} are not the constant that belongs there",
            constant.len()
        )));
    }
    Ok(at + constant.len())
}

// ---------------------------------------------------------------- options

/// How a value that is not there is told from one that is.
pub(crate) enum Presence<'a> {
    /// A flag before the value. A `fixed` option takes the room of its value
    /// either way.
    Flag { prefix: Codec<'a>, fixed: bool },
    /// These bytes in its place.
    Zero(Zero),
    /// No bytes left.
    Remainder,
}

pub(crate) enum Zero {
    /// As many zeros as the value has bytes.
    Zeros(usize),
    Bytes(Vec<u8>),
}

impl Zero {
    fn len(&self) -> usize {
        match self {
            Zero::Zeros(length) => *length,
            Zero::Bytes(bytes) => bytes.len(),
        }
    }

    fn is_at(&self, bytes: &[u8], at: usize) -> bool {
        match (self, take(bytes, at, self.len())) {
            (_, Err(_)) => false,
            (Zero::Zeros(_), Ok(found)) => found.iter().all(|byte| *byte == 0),
            (Zero::Bytes(zero), Ok(found)) => found == zero,
        }
    }
}

pub(crate) struct Optional<'a> {
    item: Codec<'a>,
    presence: Presence<'a>,
}

impl<'a> Optional<'a> {
    pub(crate) fn codec(item: Codec<'a>, presence: Presence<'a>) -> Codec<'a> {
        let (prefix, none) = match &presence {
            Presence::Flag {
                prefix,
                fixed: true,
            } => (prefix.fixed_size(), item.fixed_size()),
            Presence::Flag { prefix, .. } => (prefix.fixed_size(), Some(0)),
            Presence::Zero(zero) => (Some(0), Some(zero.len())),
            Presence::Remainder => (Some(0), Some(0)),
        };
        // Its size is fixed when it is the same with and without a value.
        let size = match (none, item.fixed_size()) {
            (Some(none), Some(some)) if none == some => fixed_sum([prefix, Some(some)]),
            _ => None,
        };
        Codec::new(size, Optional { item, presence })
    }

    /// Bytes after the flag when there is no value.
    fn none_size(&self) -> usize {
        match &self.presence {
            Presence::Flag { fixed: true, .. } => self.item.fixed_size().unwrap_or(0),
            Presence::Zero(zero) => zero.len(),
            _ => 0,
        }
    }
}

/// The value in an option. One given bare is there.
fn inside(value: Option<&Value>) -> Option<&Value> {
    match value {
        Some(Value::Option(inner)) => inner.as_deref(),
        bare => bare,
    }
}

impl Layout for Optional<'_> {
    fn read(&self, limits: &Limits, bytes: &[u8], mut at: usize) -> DynamicResult<(Value, usize)> {
        let is_some = match &self.presence {
            Presence::Flag { prefix, .. } => {
                let flag: NumberValue;
                (flag, at) = prefix.read_number(limits, bytes, at)?;
                !flag.is_zero()
            }
            Presence::Zero(zero) => {
                limits.spend_bytes(zero.len().min(bytes.len()))?;
                !zero.is_at(bytes, at)
            }
            Presence::Remainder => at < bytes.len(),
        };
        if is_some {
            let (value, at) = self.item.read(limits, bytes, at)?;
            return Ok((Value::Option(Some(Box::new(value))), at));
        }
        let length = self.none_size();
        take(bytes, at, length)?;
        Ok((Value::Option(None), at + length))
    }

    fn size(&self, limits: &Limits, value: Option<&Value>) -> DynamicResult<usize> {
        let value = inside(value);
        let prefix = match &self.presence {
            Presence::Flag { prefix, .. } => {
                prefix.size(limits, Some(&u8::from(value.is_some()).into()))?
            }
            _ => 0,
        };
        let rest = match value {
            Some(value) => self.item.size(limits, Some(value))?,
            None => self.none_size(),
        };
        Ok(rest.saturating_add(prefix))
    }

    fn write(
        &self,
        limits: &Limits,
        value: Option<&Value>,
        out: &mut [u8],
        mut at: usize,
    ) -> DynamicResult<usize> {
        let value = inside(value);
        if let Presence::Flag { prefix, .. } = &self.presence {
            at = prefix.write(limits, Some(&u8::from(value.is_some()).into()), out, at)?;
        }
        if let Some(value) = value {
            return self.item.write(limits, Some(value), out, at);
        }
        match &self.presence {
            Presence::Zero(Zero::Bytes(bytes)) => put(out, at, bytes),
            // Zeros, which are there already.
            _ => Ok(at.saturating_add(self.none_size())),
        }
    }
}

// ---------------------------------------------------------------- types that hold themselves

/// The codec of a defined type, which links within it lead back to.
pub(crate) type Slot<'a> = Rc<OnceCell<Codec<'a>>>;

/// A type that a link within it leads back to.
pub(crate) struct Defined<'a>(pub Slot<'a>);

/// Such a link. It does not keep the type alive, which holds it.
pub(crate) struct Recursive<'a>(pub Weak<OnceCell<Codec<'a>>>);

impl<'a> Recursive<'a> {
    fn codec(&self) -> DynamicResult<Codec<'a>> {
        self.0
            .upgrade()
            .and_then(|slot| slot.get().cloned())
            .ok_or_else(|| {
                DynamicError::InvalidType("a constant in a type is of that very type".into())
            })
    }
}

impl<'a> Defined<'a> {
    fn codec(&self) -> &Codec<'a> {
        self.0
            .get()
            .expect("the slot is filled before this is made")
    }
}

impl Layout for Defined<'_> {
    fn read(&self, limits: &Limits, bytes: &[u8], at: usize) -> DynamicResult<(Value, usize)> {
        self.codec().read(limits, bytes, at)
    }

    fn size(&self, limits: &Limits, value: Option<&Value>) -> DynamicResult<usize> {
        self.codec().size(limits, value)
    }

    fn write(
        &self,
        limits: &Limits,
        value: Option<&Value>,
        out: &mut [u8],
        at: usize,
    ) -> DynamicResult<usize> {
        self.codec().write(limits, value, out, at)
    }
}

impl Layout for Recursive<'_> {
    fn read(&self, limits: &Limits, bytes: &[u8], at: usize) -> DynamicResult<(Value, usize)> {
        self.codec()?.read(limits, bytes, at)
    }

    fn size(&self, limits: &Limits, value: Option<&Value>) -> DynamicResult<usize> {
        self.codec()?.size(limits, value)
    }

    fn write(
        &self,
        limits: &Limits,
        value: Option<&Value>,
        out: &mut [u8],
        at: usize,
    ) -> DynamicResult<usize> {
        self.codec()?.write(limits, value, out, at)
    }
}
