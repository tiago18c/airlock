//! Type nodes into codecs.

use crate::codec::Codec;
use crate::containers::{
    Count, Defaulted, Defined, Enum, List, Map, Optional, Presence, Recursive, Slot, Struct, Tuple,
    Variant, Zero,
};
use crate::limits::Limits;
use crate::scalars::{Boolean, Bytes, Float, Integer, PublicKey, Text, Unit};
use crate::transforms::{check_sentinel, FixedSize, Hidden, Move, Offset, Sentinel, SizePrefix};
use crate::value::Value;
use crate::values::DefaultValue;
use codama_dynamic_core::{
    DynamicError, DynamicResult, LinkableDictionary, NodePath, NodeStack, ProvidedScope, TypeLimits,
};
use codama_errors::CodamaError;
use codama_nodes::{
    BooleanTypeNode, ConstantValueNode, CountNode, DefaultValueStrategy, DefinedTypeNode,
    Endianness, EnumTypeNode, EnumVariantTypeNode, HasKind, InstructionNode, NodeRef,
    OptionTypeNode, RemainderOptionTypeNode, SentinelCountStrategy, StructFieldTypeNode,
    StructTypeNode, TransformNode, TupleTypeNode, TypeNode, ZeroableOptionTypeNode,
};
use std::cell::{OnceCell, RefCell};
use std::collections::HashMap;
use std::rc::Rc;

/// The nodes links lead to. Shared, because a codec keeps them for the defaults
/// it may have to work out.
pub type Linkables<'a> = Rc<LinkableDictionary<'a>>;

/// The work of visiting one type, against that of one call or 16 bytes.
const TYPE_WORK: usize = 16;

pub(crate) struct Builder<'a, 'l> {
    pub linkables: Linkables<'a>,
    /// The nodes around the one being visited.
    pub stack: NodeStack<'a>,
    /// What the instructions around it provide.
    pub scope: RefCell<Rc<ProvidedScope<'a>>>,
    pub limits: &'l Limits,
    /// The defaults worked out beforehand, by the field each is of.
    pub resolved: HashMap<*const StructFieldTypeNode, Value>,
    types: TypeLimits,
    /// The defined types being built, for a link back to one of them.
    in_progress: RefCell<Vec<(&'a DefinedTypeNode, Slot<'a>)>>,
}

impl<'a, 'l> Builder<'a, 'l> {
    pub(crate) fn new(
        linkables: Linkables<'a>,
        around: NodePath<'a>,
        scope: ProvidedScope<'a>,
        limits: &'l Limits,
    ) -> Self {
        Self {
            linkables,
            stack: NodeStack::new(around),
            scope: RefCell::new(Rc::new(scope)),
            limits,
            resolved: HashMap::new(),
            types: TypeLimits::default(),
            in_progress: RefCell::default(),
        }
    }

    /// The codec of an account, an event, an instruction or a type, or of what a
    /// link to one leads to.
    pub(crate) fn codec(&self, node: impl Into<NodeRef<'a>>) -> DynamicResult<Codec<'a>> {
        let node = node.into();
        self.limits.spend(TYPE_WORK)?;
        self.stack.push(node);
        let codec = self.visit(node);
        self.stack.pop();
        codec
    }

    fn visit(&self, node: NodeRef<'a>) -> DynamicResult<Codec<'a>> {
        match node {
            NodeRef::Account(node) => self.codec(&*node.data),
            NodeRef::Event(node) => self.codec(&*node.data),
            NodeRef::Instruction(node) => self.instruction(node),
            NodeRef::AccountLink(_) | NodeRef::InstructionLink(_) => {
                let path = self.linkables.get_path_or_err(&self.stack.get_path())?;
                self.follow(path)
            }
            NodeRef::DefinedType(node) => self.defined_type(node),
            NodeRef::StructFieldType(node) => {
                drop(self.types.open()?);
                self.field(node)
            }
            NodeRef::EnumVariantType(node) => {
                drop(self.types.open()?);
                self.variant_alone(node)
            }
            node => self.transformed(node),
        }
    }

    fn instruction(&self, node: &'a InstructionNode) -> DynamicResult<Codec<'a>> {
        let scope = self.scope.borrow().clone();
        scope.push(&node.provides);
        let codec = match &*node.data {
            Some(data) => self.codec(data),
            None => Ok(Codec::new(Some(0), Unit)),
        };
        scope.pop();
        codec
    }

    /// A type, with its transforms around it. Those nest as types do.
    fn transformed(&self, node: NodeRef<'a>) -> DynamicResult<Codec<'a>> {
        let transforms = transforms_of(node)
            .ok_or_else(|| DynamicError::UnsupportedNodeKind(node.kind().to_string()))?;
        // Building one takes the stack of two calls.
        let _levels = (self.limits.enter()?, self.limits.enter()?);
        let _open = self.types.open()?;
        let _around = transforms
            .iter()
            .map(|_| self.types.open())
            .collect::<DynamicResult<Vec<_>>>()?;
        let codec = self.bare(node)?;
        transforms
            .iter()
            .try_fold(codec, |codec, transform| self.transform(codec, transform))
    }

    /// The type without its transforms. The arms that need room have a function
    /// of their own: in a debug build this one, which every level of a type goes
    /// through, has room for the locals of all its arms.
    fn bare(&self, node: NodeRef<'a>) -> DynamicResult<Codec<'a>> {
        match node {
            NodeRef::ArrayType(node) => self.list(&node.item, &node.count, false),
            NodeRef::SetType(node) => self.list(&node.item, &node.count, true),
            NodeRef::MapType(node) => self.map(&node.key, &node.value, &node.count),
            NodeRef::BooleanType(node) => self.boolean(node),
            NodeRef::BytesType(_) => Ok(Codec::new(None, Bytes)),
            NodeRef::StringType(node) => {
                let encoding = node.encoding;
                Ok(Codec::new(None, Text { encoding }))
            }
            NodeRef::PublicKeyType(_) => Ok(Codec::new(Some(32), PublicKey)),
            NodeRef::IntegerType(node) => {
                Integer::codec(node.format, node.endian == Some(Endianness::Be))
            }
            NodeRef::FloatType(node) => {
                Float::codec(node.format, node.endian == Some(Endianness::Be))
            }
            // Numbers with a meaning, which their bytes do not show.
            NodeRef::DateTimeType(node) => self.codec(&node.number),
            NodeRef::DurationType(node) => self.codec(&node.number),
            NodeRef::FixedPointType(node) => self.codec(&node.number),
            NodeRef::DefinedTypeLink(_) => self.defined_type_link(),
            NodeRef::EnumType(node) => self.enumeration(node),
            NodeRef::StructType(node) => self.structure(node),
            NodeRef::TupleType(node) => self.tuple(node),
            NodeRef::OptionType(node) => self.option(node),
            NodeRef::RemainderOptionType(node) => self.remainder_option(node),
            NodeRef::ZeroableOptionType(node) => self.zeroable_option(node),
            other => Err(DynamicError::UnsupportedNodeKind(other.kind().to_string())),
        }
    }

    fn boolean(&self, node: &'a BooleanTypeNode) -> DynamicResult<Codec<'a>> {
        let size = self.codec(&node.size)?;
        Ok(Codec::new(size.fixed_size(), Boolean { size }))
    }

    fn structure(&self, node: &'a StructTypeNode) -> DynamicResult<Codec<'a>> {
        let mut fields = Vec::new();
        for field in &node.fields {
            fields.push((field.identifier.as_ref(), self.codec(field)?));
        }
        Ok(Struct::codec(fields))
    }

    fn tuple(&self, node: &'a TupleTypeNode) -> DynamicResult<Codec<'a>> {
        let mut items = Vec::new();
        for item in &node.items {
            items.push(self.codec(item)?);
        }
        Ok(Tuple::codec(items))
    }

    fn option(&self, node: &'a OptionTypeNode) -> DynamicResult<Codec<'a>> {
        let item = self.codec(&*node.item)?;
        let prefix = self.codec(&node.prefix)?;
        let fixed = node.fixed.unwrap_or(false);
        if fixed {
            fixed_item(&item)?;
        }
        Ok(Optional::codec(item, Presence::Flag { prefix, fixed }))
    }

    fn remainder_option(&self, node: &'a RemainderOptionTypeNode) -> DynamicResult<Codec<'a>> {
        let item = self.codec(&*node.item)?;
        Ok(Optional::codec(item, Presence::Remainder))
    }

    fn zeroable_option(&self, node: &'a ZeroableOptionTypeNode) -> DynamicResult<Codec<'a>> {
        let item = self.codec(&*node.item)?;
        let size = fixed_item(&item)?;
        let zero = match &node.zero_value {
            Some(constant) => Zero::Bytes(self.constant(constant)?),
            None => Zero::Zeros(size),
        };
        Ok(Optional::codec(item, Presence::Zero(zero)))
    }

    // ------------------------------------------------------------ links

    /// Visits the last node of `path` from where it is, so that links in it lead
    /// where they do there.
    fn follow(&self, mut path: NodePath<'a>) -> DynamicResult<Codec<'a>> {
        let node = path.pop().ok_or(CodamaError::NodeNotFound)?;
        self.stack.push_path(path);
        let codec = self.codec(node);
        self.stack.pop_path();
        codec
    }

    fn defined_type_link(&self) -> DynamicResult<Codec<'a>> {
        let path = self.linkables.get_path_or_err(&self.stack.get_path())?;
        if let Some(NodeRef::DefinedType(defined)) = path.last() {
            let in_progress = self.in_progress.borrow();
            let open = in_progress
                .iter()
                .find(|(other, _)| std::ptr::eq(*other, defined));
            if let Some((_, slot)) = open {
                return Ok(Codec::new(None, Recursive(Rc::downgrade(slot))));
            }
        }
        self.follow(path)
    }

    fn defined_type(&self, node: &'a DefinedTypeNode) -> DynamicResult<Codec<'a>> {
        let slot: Slot<'a> = Rc::new(OnceCell::new());
        self.in_progress.borrow_mut().push((node, slot.clone()));
        let codec = self.codec(&*node.r#type);
        self.in_progress.borrow_mut().pop();
        let codec = codec?;
        if Rc::weak_count(&slot) == 0 {
            return Ok(codec);
        }
        let size = codec.fixed_size();
        let _ = slot.set(codec);
        Ok(Codec::new(size, Defined(slot)))
    }

    // ------------------------------------------------------------ structs and enums

    fn field(&self, node: &'a StructFieldTypeNode) -> DynamicResult<Codec<'a>> {
        let inner = self.codec(&*node.r#type)?;
        let Some(default) = &*node.default_value else {
            return Ok(inner);
        };
        let default = DefaultValue {
            node: default,
            linkables: self.linkables.clone(),
            path: self.stack.get_path(),
            scope: ProvidedScope::clone(&self.scope.borrow()),
            value: match self.resolved.get(&std::ptr::from_ref(node)) {
                Some(value) => OnceCell::from(value.clone()),
                None => OnceCell::new(),
            },
        };
        let omitted = node.default_value_strategy == Some(DefaultValueStrategy::Omitted);
        Ok(Codec::new(
            inner.fixed_size(),
            Defaulted {
                inner,
                default,
                omitted,
            },
        ))
    }

    fn enumeration(&self, node: &'a EnumTypeNode) -> DynamicResult<Codec<'a>> {
        let size = self.codec(&node.size)?;
        let mut variants = Vec::new();
        for (index, variant) in node.variants.iter().enumerate() {
            drop(self.types.open()?);
            // One without a discriminator has its position, not the number after
            // the one before it.
            let discriminator = variant.discriminator.unwrap_or(index as u32);
            let prefix = size.encode(self.limits, Some(&discriminator.into()))?;
            self.stack.push(variant);
            let codec = self.variant(variant, prefix);
            self.stack.pop();
            variants.push((variant.identifier.as_ref(), discriminator, codec?));
        }
        Ok(Enum::codec(size, variants))
    }

    fn variant(&self, node: &'a EnumVariantTypeNode, prefix: Vec<u8>) -> DynamicResult<Codec<'a>> {
        let data = match &*node.data {
            Some(data) => Some(self.codec(data)?),
            None => None,
        };
        let name = node.identifier.as_ref();
        Ok(Variant { name, prefix, data }.codec())
    }

    /// A variant asked for by its path. It has its discriminator when the enum
    /// is on that path.
    fn variant_alone(&self, node: &'a EnumVariantTypeNode) -> DynamicResult<Codec<'a>> {
        let path = self.stack.get_path();
        let around = path.nodes().iter().rev().nth(1).copied();
        let Some(NodeRef::EnumType(parent)) = around else {
            return self.variant(node, Vec::new());
        };
        let index = parent
            .variants
            .iter()
            .position(|variant| variant.identifier == node.identifier)
            .and_then(|index| u32::try_from(index).ok());
        let discriminator =
            node.discriminator
                .or(index)
                .ok_or_else(|| DynamicError::EnumVariantNotFound {
                    variant: node.identifier.to_string(),
                    path: path.to_string(),
                })?;
        let size = self.codec(&parent.size)?;
        let prefix = size.encode(self.limits, Some(&discriminator.into()))?;
        self.variant(node, prefix)
    }

    // ------------------------------------------------------------ lists

    fn count(&self, node: &'a CountNode) -> DynamicResult<Count<'a>> {
        Ok(match node {
            CountNode::Fixed(node) => {
                Count::Fixed(usize::try_from(node.value).unwrap_or(usize::MAX))
            }
            CountNode::Prefixed(node) => Count::Prefixed(self.codec(&node.prefix)?),
            CountNode::Remainder(_) => Count::Remainder,
            CountNode::Sentinel(node) => {
                let bytes = self.constant(&node.sentinel)?;
                check_sentinel(&bytes)?;
                let strategy = node.strategy.unwrap_or(SentinelCountStrategy::Required);
                Count::Sentinel { bytes, strategy }
            }
            _ => return Err(DynamicError::InvalidType("the count is not known".into())),
        })
    }

    fn list(
        &self,
        item: &'a TypeNode,
        count: &'a CountNode,
        is_set: bool,
    ) -> DynamicResult<Codec<'a>> {
        let item = self.codec(item)?;
        let count = self.count(count)?;
        count.check_item(item.fixed_size())?;
        let size = count.fixed_size(item.fixed_size());
        let list = List {
            item,
            count,
            is_set,
        };
        Ok(Codec::new(size, list))
    }

    fn map(
        &self,
        key: &'a TypeNode,
        value: &'a TypeNode,
        count: &'a CountNode,
    ) -> DynamicResult<Codec<'a>> {
        let key = self.codec(key)?;
        let value = self.codec(value)?;
        let count = self.count(count)?;
        let entry = crate::codec::fixed_sum([key.fixed_size(), value.fixed_size()]);
        count.check_item(entry)?;
        Ok(Codec::new(
            count.fixed_size(entry),
            Map { key, value, count },
        ))
    }

    // ------------------------------------------------------------ transforms

    fn transform(
        &self,
        inner: Codec<'a>,
        transform: &'a TransformNode,
    ) -> DynamicResult<Codec<'a>> {
        Ok(match transform {
            TransformNode::FixedSize(node) => {
                let size = usize::try_from(node.size).unwrap_or(usize::MAX);
                Codec::new(Some(size), FixedSize { inner, size })
            }
            TransformNode::SizePrefix(node) => SizePrefix::codec(inner, self.codec(&node.prefix)?),
            TransformNode::Sentinel(node) => self.sentinel(inner, &node.sentinel)?,
            TransformNode::HiddenPrefix(node) => self.hidden(&node.prefix, inner, &[])?,
            TransformNode::HiddenSuffix(node) => self.hidden(&[], inner, &node.suffix)?,
            TransformNode::PreOffset(node) => {
                Offset::codec(inner, node.offset, Move::Before(node.strategy))?
            }
            TransformNode::PostOffset(node) => {
                Offset::codec(inner, node.offset, Move::After(node.strategy))?
            }
            _ => {
                return Err(DynamicError::InvalidType(
                    "one of its transforms is not known".into(),
                ))
            }
        })
    }

    fn sentinel(
        &self,
        inner: Codec<'a>,
        sentinel: &'a ConstantValueNode,
    ) -> DynamicResult<Codec<'a>> {
        Sentinel::codec(inner, self.constant(sentinel)?)
    }

    fn hidden(
        &self,
        before: &'a [ConstantValueNode],
        inner: Codec<'a>,
        after: &'a [ConstantValueNode],
    ) -> DynamicResult<Codec<'a>> {
        let before = self.constants(before)?;
        let after = self.constants(after)?;
        let hidden = Hidden {
            before,
            inner,
            after,
        };
        Ok(hidden.codec())
    }

    // ------------------------------------------------------------ constants

    /// The bytes of a constant: its value, as its type writes it.
    pub(crate) fn constant(&self, node: &'a ConstantValueNode) -> DynamicResult<Vec<u8>> {
        self.encoded(&node.r#type, NodeRef::from(&*node.value))
    }

    /// The bytes of the default of the field at the end of the stack.
    pub(crate) fn default_bytes(&self, field: &'a StructFieldTypeNode) -> DynamicResult<Vec<u8>> {
        let default = field.default_value.as_ref().as_ref().ok_or_else(|| {
            DynamicError::DiscriminatorFieldHasNoDefaultValue(field.identifier.to_string())
        })?;
        self.encoded(&field.r#type, NodeRef::from(default))
    }

    fn encoded(&self, ty: &'a TypeNode, value: NodeRef<'a>) -> DynamicResult<Vec<u8>> {
        let _level = self.limits.enter()?;
        let codec = self.codec(ty)?;
        let value: Value = self.value(value)?;
        codec.encode(self.limits, Some(&value))
    }

    fn constants(&self, nodes: &'a [ConstantValueNode]) -> DynamicResult<Vec<u8>> {
        let mut bytes = Vec::new();
        for node in nodes {
            bytes.extend(self.constant(node)?);
        }
        Ok(bytes)
    }
}

fn fixed_item(item: &Codec<'_>) -> DynamicResult<usize> {
    item.fixed_size().ok_or_else(|| {
        DynamicError::InvalidType("an option of a fixed size holds a value without one".into())
    })
}

/// The transforms of a type node, or `None` for any other node.
fn transforms_of(node: NodeRef<'_>) -> Option<&[TransformNode]> {
    Some(match node {
        NodeRef::ArrayType(node) => &node.transforms,
        NodeRef::BooleanType(node) => &node.transforms,
        NodeRef::BytesType(node) => &node.transforms,
        NodeRef::DateTimeType(node) => &node.transforms,
        NodeRef::DefinedTypeLink(node) => &node.transforms,
        NodeRef::DurationType(node) => &node.transforms,
        NodeRef::EnumType(node) => &node.transforms,
        NodeRef::FixedPointType(node) => &node.transforms,
        NodeRef::FloatType(node) => &node.transforms,
        NodeRef::IntegerType(node) => &node.transforms,
        NodeRef::MapType(node) => &node.transforms,
        NodeRef::OptionType(node) => &node.transforms,
        NodeRef::PublicKeyType(node) => &node.transforms,
        NodeRef::RemainderOptionType(node) => &node.transforms,
        NodeRef::SetType(node) => &node.transforms,
        NodeRef::StringType(node) => &node.transforms,
        NodeRef::StructType(node) => &node.transforms,
        NodeRef::TupleType(node) => &node.transforms,
        NodeRef::ZeroableOptionType(node) => &node.transforms,
        _ => return None,
    })
}
