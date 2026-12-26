//! Value nodes into [`Value`]s.

use crate::builder::{Builder, Linkables};
use crate::encoding::{decode_bytes, encoding_work};
use crate::limits::Limits;
use crate::scalars::parse_address;
use crate::value::{NumberValue, Value};
use codama_dynamic_core::{DynamicError, DynamicResult, NodePath, ProvidedScope};
use codama_errors::CodamaError;
use codama_nodes::{
    BytesValueNode, EnumValueNode, HasKind, InjectedValueNode, IntegerValueNode, MapValueNode,
    NodeRef, StructValueNode, TypeNode, ValueNode,
};
use indexmap::IndexMap;
use std::cell::OnceCell;
use std::rc::Rc;

/// The default of a field, worked out when it is first needed: one that nothing
/// provides is an error only for who leaves the field out.
pub(crate) struct DefaultValue<'a> {
    pub node: &'a ValueNode,
    pub linkables: Linkables<'a>,
    /// Where the field is, from which links and injections resolve.
    pub path: NodePath<'a>,
    pub scope: ProvidedScope<'a>,
    pub value: OnceCell<Value>,
}

impl DefaultValue<'_> {
    pub(crate) fn get(&self, limits: &Limits) -> DynamicResult<&Value> {
        if let Some(value) = self.value.get() {
            return Ok(value);
        }
        let _level = limits.enter()?;
        let builder = Builder::new(
            self.linkables.clone(),
            self.path.clone(),
            self.scope.clone(),
            limits,
        );
        let value = builder.value(NodeRef::from(self.node))?;
        Ok(self.value.get_or_init(|| value))
    }
}

impl<'a> Builder<'a, '_> {
    /// The value of a value node.
    pub(crate) fn value(&self, node: NodeRef<'a>) -> DynamicResult<Value> {
        let _level = self.limits.enter()?;
        self.limits.spend(1)?;
        self.stack.push(node);
        let value = self.value_of(node);
        self.stack.pop();
        value
    }

    fn values(&self, nodes: &'a [ValueNode]) -> DynamicResult<Vec<Value>> {
        nodes
            .iter()
            .map(|node| self.value(NodeRef::from(node)))
            .collect()
    }

    /// As in the builder, the arms that need room have a function of their own.
    fn value_of(&self, node: NodeRef<'a>) -> DynamicResult<Value> {
        Ok(match node {
            NodeRef::ArrayValue(node) => Value::Array(self.values(&node.items)?),
            NodeRef::BooleanValue(node) => Value::Bool(node.boolean),
            NodeRef::BytesValue(node) => self.bytes_value(node)?,
            // The constant is what its type writes.
            NodeRef::ConstantValue(node) => Value::Bytes(self.constant(node)?),
            NodeRef::EnumValue(node) => self.enum_value(node)?,
            NodeRef::FloatValue(node) => node.value.to_f64().into(),
            NodeRef::InjectedValue(node) => self.injected(node)?,
            NodeRef::IntegerValue(node) => integer_value(node)?,
            NodeRef::MapValue(node) => self.map_value(node)?,
            NodeRef::NoneValue(_) => Value::Option(None),
            NodeRef::PublicKeyValue(node) => Value::PublicKey(parse_address(&node.public_key)?),
            NodeRef::SetValue(node) => Value::Set(self.values(&node.items)?),
            NodeRef::SomeValue(node) => {
                Value::Option(Some(Box::new(self.value(NodeRef::from(&*node.value))?)))
            }
            NodeRef::StringValue(node) => {
                self.limits.spend_bytes(node.string.len())?;
                Value::String(node.string.clone())
            }
            NodeRef::StructValue(node) => self.struct_value(node)?,
            NodeRef::TupleValue(node) => Value::Tuple(self.values(&node.items)?),
            other => {
                return Err(DynamicError::UnsupportedNodeKind(other.kind().to_string()));
            }
        })
    }

    fn bytes_value(&self, node: &BytesValueNode) -> DynamicResult<Value> {
        self.limits
            .spend(encoding_work(node.encoding, node.data.len()))?;
        Ok(Value::Bytes(decode_bytes(node.encoding, &node.data)?))
    }

    fn map_value(&self, node: &'a MapValueNode) -> DynamicResult<Value> {
        let mut entries = Vec::new();
        for entry in &node.entries {
            let key = self.value(NodeRef::from(&*entry.key))?;
            entries.push((key, self.value(NodeRef::from(&*entry.value))?));
        }
        Ok(Value::Map(entries))
    }

    fn struct_value(&self, node: &'a StructValueNode) -> DynamicResult<Value> {
        let mut fields = IndexMap::new();
        for field in &node.fields {
            let name = field.identifier.as_ref();
            self.limits.spend_bytes(name.len())?;
            fields.insert(name.to_string(), self.value(NodeRef::from(&*field.value))?);
        }
        Ok(Value::Struct(fields))
    }

    fn enum_value(&self, node: &'a EnumValueNode) -> DynamicResult<Value> {
        let link = self.stack.get_path().child(&node.r#enum);
        let path = self.linkables.get_path_or_err(&link)?;
        let variants = match path.last() {
            Some(NodeRef::DefinedType(defined)) => match &*defined.r#type {
                TypeNode::Enum(node) => &node.variants,
                other => {
                    return Err(CodamaError::UnexpectedNodeKind {
                        expected_kinds: "enumTypeNode".into(),
                        path: path.child(other).to_string(),
                    }
                    .into())
                }
            },
            _ => return Err(CodamaError::NodeNotFound.into()),
        };
        self.limits.spend(variants.len() / 16)?;
        if !variants
            .iter()
            .any(|variant| variant.identifier == node.variant)
        {
            return Err(DynamicError::EnumVariantNotFound {
                variant: node.variant.to_string(),
                path: path.to_string(),
            });
        }
        let data = match &*node.value {
            Some(data) => Some(Box::new(self.value(NodeRef::from(data))?)),
            None => None,
        };
        let variant = node.variant.to_string();
        Ok(Value::Enum { variant, data })
    }

    fn injected(&self, node: &'a InjectedValueNode) -> DynamicResult<Value> {
        let scope = self.scope.borrow().clone();
        self.limits.spend(scope.count())?;
        let found = scope
            .find(node)?
            .ok_or_else(|| CodamaError::InjectedValueNotProvided {
                key: node.key.to_string(),
                path: self.stack.to_string(),
            })?;
        // What is provided has injections of its own, for what is around it.
        let here = self.scope.replace(Rc::new(found.scope));
        let value = self.value(found.node);
        self.scope.replace(here);
        value
    }
}

fn integer_value(node: &IntegerValueNode) -> DynamicResult<Value> {
    let digits = node.value.to_string();
    let number = match digits.parse() {
        Ok(number) => NumberValue::Unsigned(number),
        Err(_) => NumberValue::Signed(
            digits
                .parse()
                .map_err(|_| DynamicError::InvalidType(format!("{digits} is not an integer")))?,
        ),
    };
    Ok(Value::Number(number))
}
