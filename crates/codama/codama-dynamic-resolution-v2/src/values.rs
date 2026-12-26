//! What a default reads: the data of the instruction, and of accounts.

use crate::resolver::{missing, unsupported, Run};
use crate::value_to_address;
use codama_dynamic_codecs_v2::{ResolvedDefaults, Value};
use codama_dynamic_core::{
    resolve_type_path_within, DynamicError, DynamicResult, NodePath, Provided, ProvidedScope,
    ResolveTypePathOptions, MAX_TYPE_DEPTH,
};
use codama_errors::CodamaError;
use codama_nodes::{
    AccountDataValueNode, AccountNode, DefaultValueStrategy, DefinedTypeNode, InjectedValueNode,
    NodeRef, Path, PathSegment, StructFieldTypeNode, ValueNode,
};
use solana_pubkey::Pubkey;
use std::borrow::Cow;

impl<'a> Run<'_, 'a> {
    /// What stands behind an injection. There has to be something.
    pub(crate) fn injected(
        &self,
        node: &'a InjectedValueNode,
        scope: &ProvidedScope<'a>,
    ) -> DynamicResult<Provided<'a>> {
        self.find_injected(node, scope)?.ok_or_else(|| {
            let (key, path) = (node.key.to_string(), self.with.path.to_string());
            CodamaError::InjectedValueNotProvided { key, path }.into()
        })
    }

    fn find_injected(
        &self,
        node: &'a InjectedValueNode,
        scope: &ProvidedScope<'a>,
    ) -> DynamicResult<Option<Provided<'a>>> {
        self.evaluator.spend(1 + scope.count())?;
        scope.find(node)
    }

    /// The value of a node that is no injection. `None` when it is of a field
    /// that has none.
    pub(crate) fn input_value(
        &self,
        node: NodeRef<'a>,
        scope: &ProvidedScope<'a>,
    ) -> DynamicResult<Option<Value>> {
        match node {
            NodeRef::DataValue(node) => self.data_at(&node.path),
            NodeRef::AccountDataValue(node) => self.account_data(node),
            NodeRef::AccountBumpValue(node) => {
                let bump = self.bump(node.identifier.as_str())?;
                Ok(Some(bump.into()))
            }
            node if is_contextual(node) => Err(unsupported(node)),
            node => self.evaluator.value(&self.with.path, scope, node).map(Some),
        }
    }

    /// The bump of an account whose address is derived. A provided address has
    /// to be the one that is derived.
    fn bump(&self, name: &str) -> DynamicResult<u8> {
        let node = self.account_node(name)?;
        let failed = |why| {
            DynamicError::FailedToDerivePda(format!("the bump of the account `{name}`: {why}"))
        };
        let provided = self.with.accounts.get(name).copied().flatten();
        let found = match (provided, &*node.default_value) {
            (Some(_), Some(default)) => self.once(name.to_string(), || {
                self.default_of(node, NodeRef::from(default), &self.with.scope)
            })?,
            _ => self.account_named(name)?,
        };
        let found = found.ok_or_else(|| missing(node))?;
        if provided.is_some_and(|provided| provided != found.address) {
            return Err(failed("its address is not the one its seeds give"));
        }
        found.bump.ok_or_else(|| failed("it is not derived"))
    }

    /// The value at `path` in the instruction's data. A field that takes its
    /// default has it here too, as its codec writes it. `None` when there is
    /// none.
    pub(crate) fn data_at(&self, path: &Path) -> DynamicResult<Option<Value>> {
        let Some(data) = self.with.node.data.as_ref() else {
            return Err(DynamicError::ArgumentMissing(path.to_string()));
        };
        let source = self.with.path.child(data);
        let value = self.with.data.as_ref().map(Cow::Borrowed);
        self.walk(source, value, path, true)
    }

    /// What an account of the instruction holds, or the value at a path in it.
    pub(crate) fn account_data(
        &self,
        node: &'a AccountDataValueNode,
    ) -> DynamicResult<Option<Value>> {
        let account = self.account_node(node.account.as_str())?;
        let link = account
            .account_link
            .as_ref()
            .ok_or_else(|| DynamicError::AccountLinkMissing(node.account.to_string()))?;
        let path = self.with.path.child(account).child(link);
        let path = self.with.linkables.get_path_or_err(&path)?;
        let found = self
            .account_named(node.account.as_str())?
            .ok_or_else(|| missing(account))?;
        let (source, value) = self.read(&found.address, &path)?;
        match &node.path {
            Some(path) => self.walk(source, Some(Cow::Owned(value)), path, false),
            None => Ok(Some(value)),
        }
    }

    /// The path of the type of an account's data, and what it holds.
    fn read(&self, address: &Pubkey, path: &NodePath<'a>) -> DynamicResult<(NodePath<'a>, Value)> {
        let account = path.last().ok_or(CodamaError::NodeNotFound)?;
        let account = <&AccountNode>::try_from(account)?;
        let bytes = self
            .with
            .loaded
            .get(address)
            .ok_or(DynamicError::AccountDataNotLoaded(*address))?;
        let value = self.evaluator.decode(path, bytes)?;
        Ok((path.child(&*account.data), value))
    }

    /// Goes along `path` through a value and its type, which is at the end of
    /// `at`. A `.data` after a public key with an account link goes on into that
    /// account. What an account holds is all there, so only the instruction's
    /// data (`is_data`) has defaults.
    fn walk<'v>(
        &self,
        mut at: NodePath<'a>,
        mut value: Option<Cow<'v, Value>>,
        path: &Path,
        mut is_data: bool,
    ) -> DynamicResult<Option<Value>> {
        let segments = path.segments();
        if segments.len() > MAX_TYPE_DEPTH {
            return Err(DynamicError::TypeTooDeep(MAX_TYPE_DEPTH));
        }
        for (index, segment) in segments.into_iter().enumerate() {
            if segment == PathSegment::Field("data") {
                if let Some(account) = self.linked_account(&at)? {
                    let Some(address) = value.filter(|value| **value != Value::Option(None)) else {
                        return Ok(None);
                    };
                    let (data, held) = self.read(&value_to_address(&address)?, &account)?;
                    (at, value, is_data) = (data, Some(Cow::Owned(held)), false);
                    continue;
                }
            }
            let one: Path = segment.to_string().parse()?;
            at = resolve_type_path_within(
                &at,
                &one,
                &self.with.linkables,
                ResolveTypePathOptions::default(),
                |work| self.evaluator.spend(work),
            )?;
            value = value.and_then(|value| step(value, segment));
            let Some(NodeRef::StructFieldType(field)) = at.last() else {
                continue;
            };
            if is_data && takes_default(field, value.is_some()) {
                let is_nested = index > 0;
                value = self.default_value(field, &at, is_nested)?.map(Cow::Owned);
            }
        }
        Ok(value.map(Cow::into_owned))
    }

    /// The default of the field at the end of `at`.
    fn default_value(
        &self,
        field: &'a StructFieldTypeNode,
        at: &NodePath<'a>,
        is_nested: bool,
    ) -> DynamicResult<Option<Value>> {
        let Some(default) = &*field.default_value else {
            return Ok(None);
        };
        let Some(found) = self.contextual(default)? else {
            let mut around = at.clone();
            around.pop();
            let value = self.evaluator.value(&around, &self.with.scope, default)?;
            return Ok(Some(value));
        };
        // Codecs are given those of the data's own fields and no others, see
        // `defaults`. What is read here is what they write.
        if is_nested {
            return Err(unsupported(found.node));
        }
        let name = format!("data.{}", field.identifier.as_str());
        self.once(name, || self.input_value(found.node, &found.scope))
    }

    /// What a default comes from when no codec can work it out.
    fn contextual(&self, default: &'a ValueNode) -> DynamicResult<Option<Provided<'a>>> {
        let ValueNode::Injected(node) = default else {
            return Ok(None);
        };
        let found = self.find_injected(node, &self.with.scope)?;
        Ok(found.filter(|found| is_contextual(found.node)))
    }

    pub(crate) fn defaults(&self) -> DynamicResult<ResolvedDefaults<'a>> {
        let mut defaults = Vec::new();
        for path in self.fields()? {
            let Some(NodeRef::StructFieldType(field)) = path.last() else {
                continue;
            };
            let given = match &self.with.data {
                Some(Value::Struct(fields)) => fields.contains_key(field.identifier.as_str()),
                _ => false,
            };
            let Some(default) = field.default_value.as_ref() else {
                continue;
            };
            if takes_default(field, given) && self.contextual(default)?.is_some() {
                let value = self.default_value(field, &path, false)?;
                defaults.push((field, value.unwrap_or(Value::Option(None))));
            }
        }
        Ok(defaults)
    }

    /// The paths of the fields of the instruction's data, when it is a struct
    /// or a link to one.
    pub(crate) fn fields(&self) -> DynamicResult<Vec<NodePath<'a>>> {
        let Some(data) = self.with.node.data.as_ref() else {
            return Ok(Vec::new());
        };
        let path = self.follow(self.with.path.child(data))?;
        let Some(NodeRef::StructType(node)) = path.last() else {
            return Ok(Vec::new());
        };
        self.evaluator.spend(node.fields.len())?;
        Ok(node.fields.iter().map(|field| path.child(field)).collect())
    }

    /// The account the type at the end of `path` is the address of.
    fn linked_account(&self, path: &NodePath<'a>) -> DynamicResult<Option<NodePath<'a>>> {
        let path = self.follow(path.clone())?;
        let Some(NodeRef::PublicKeyType(node)) = path.last() else {
            return Ok(None);
        };
        let Some(link) = &node.account_link else {
            return Ok(None);
        };
        Ok(Some(
            self.with.linkables.get_path_or_err(&path.child(link))?,
        ))
    }

    /// The type a field or a link stands for.
    fn follow(&self, mut path: NodePath<'a>) -> DynamicResult<NodePath<'a>> {
        for _ in 0..=MAX_TYPE_DEPTH {
            self.evaluator.spend(1)?;
            match path.last() {
                Some(NodeRef::StructFieldType(field)) => path.push(&*field.r#type),
                Some(NodeRef::DefinedTypeLink(_)) => {
                    path = self.with.linkables.get_path_or_err(&path)?;
                    let defined = path.last().ok_or(CodamaError::NodeNotFound)?;
                    path.push(&*<&DefinedTypeNode>::try_from(defined)?.r#type);
                }
                _ => return Ok(path),
            }
        }
        Err(DynamicError::TypeTooDeep(MAX_TYPE_DEPTH))
    }
}

/// As the codec of the field decides it.
fn takes_default(field: &StructFieldTypeNode, is_given: bool) -> bool {
    field.default_value.is_some()
        && (!is_given || field.default_value_strategy == Some(DefaultValueStrategy::Omitted))
}

/// What only an instruction being built can tell.
fn is_contextual(node: NodeRef<'_>) -> bool {
    matches!(
        node,
        NodeRef::AccountBumpValue(_)
            | NodeRef::AccountDataValue(_)
            | NodeRef::AccountValue(_)
            | NodeRef::ConditionalValue(_)
            | NodeRef::DataValue(_)
            | NodeRef::IdentityValue(_)
            | NodeRef::PayerValue(_)
            | NodeRef::PdaValue(_)
            | NodeRef::ProgramIdValue(_)
            | NodeRef::ProgramLink(_)
    )
}

/// A field or an item of a value, without a copy of the rest of it.
fn step<'v>(value: Cow<'v, Value>, segment: PathSegment<'_>) -> Option<Cow<'v, Value>> {
    match (value, segment) {
        (Cow::Borrowed(Value::Struct(fields)), PathSegment::Field(name)) => {
            fields.get(name).map(Cow::Borrowed)
        }
        (Cow::Owned(Value::Struct(mut fields)), PathSegment::Field(name)) => {
            fields.swap_remove(name).map(Cow::Owned)
        }
        (
            Cow::Borrowed(Value::Array(items) | Value::Set(items) | Value::Tuple(items)),
            PathSegment::Index(index),
        ) => items.get(index).map(Cow::Borrowed),
        (
            Cow::Owned(Value::Array(mut items) | Value::Set(mut items) | Value::Tuple(mut items)),
            PathSegment::Index(index),
        ) => (index < items.len()).then(|| Cow::Owned(items.swap_remove(index))),
        _ => None,
    }
}
