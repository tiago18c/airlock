use crate::parse_address;
use codama_dynamic_codecs_v2::{Evaluator, Linkables, ResolvedDefaults, Value};
use codama_dynamic_core::{DynamicError, DynamicResult, NodePath, ProvidedScope};
use codama_errors::CodamaError;
use codama_nodes::{
    ConditionalValueCondition, ConditionalValueNode, HasKind, InstructionAccountNode,
    InstructionNode, NodeRef, OptionalAccountStrategy, ProgramLinkNode, ProgramNode,
};
use solana_pubkey::Pubkey;
use std::cell::RefCell;
use std::collections::HashMap;
use std::fmt;

/// How many calls deep one account that needs another goes, of the
/// `codama_dynamic_codecs_v2::MAX_DEPTH` there are.
const LEVELS: usize = 3;

/// Works out what an instruction needs and nobody provided.
///
/// An address that is provided is always used. Any other account has its
/// default, and one that is optional and [`left_out`](Self::left_out) what the
/// instruction's strategy says.
///
/// Every call starts afresh, and stops at the first thing it cannot do.
#[derive(Clone)]
pub struct Resolver<'a> {
    /// The path of the instruction, from the root.
    pub(crate) path: NodePath<'a>,
    pub(crate) node: &'a InstructionNode,
    pub(crate) linkables: Linkables<'a>,
    /// What the instruction and those around it provide.
    pub(crate) scope: ProvidedScope<'a>,
    /// The first account of each name.
    pub(crate) nodes: HashMap<&'a str, &'a InstructionAccountNode>,
    /// `None` for one that is left out.
    pub(crate) accounts: HashMap<String, Option<Pubkey>>,
    pub(crate) data: Option<Value>,
    pub(crate) loaded: HashMap<Pubkey, Vec<u8>>,
}

impl fmt::Debug for Resolver<'_> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Resolver")
            .field("instruction", &self.path.to_string())
            .field("accounts", &self.accounts)
            .finish_non_exhaustive()
    }
}

impl<'a> Resolver<'a> {
    /// For the instruction at the end of `path`, which starts at the root whose
    /// `linkables` these are.
    pub fn new(path: &NodePath<'a>, linkables: &Linkables<'a>) -> DynamicResult<Self> {
        let node = path.last().ok_or(CodamaError::NodeNotFound)?;
        let node = <&InstructionNode>::try_from(node)?;
        let mut nodes = HashMap::new();
        for account in &node.accounts {
            nodes
                .entry(account.identifier.as_str())
                .or_insert_with(|| account);
        }
        Ok(Self {
            path: path.clone(),
            node,
            linkables: linkables.clone(),
            scope: ProvidedScope::from_path(path),
            nodes,
            accounts: HashMap::new(),
            data: None,
            loaded: HashMap::new(),
        })
    }

    /// The path of the instruction.
    pub fn path(&self) -> &NodePath<'a> {
        &self.path
    }

    pub fn linkables(&self) -> &Linkables<'a> {
        &self.linkables
    }

    /// Provides the address of an account.
    pub fn account(mut self, name: impl Into<String>, address: Pubkey) -> Self {
        self.accounts.insert(name.into(), Some(address));
        self
    }

    /// Leaves an optional account out. One that is not provided is not left out
    /// by itself: without a default, it is an error.
    pub fn left_out(mut self, name: impl Into<String>) -> Self {
        self.accounts.insert(name.into(), None);
        self
    }

    /// Provides the data of the instruction, as its codec takes it.
    pub fn data(mut self, data: Value) -> Self {
        self.data = Some(data);
        self
    }

    /// Gives what the account at `address` holds. When something depends on an
    /// account that was not given, the error is
    /// [`DynamicError::AccountDataNotLoaded`], with its address: fetch it, give
    /// it and ask again.
    ///
    /// The bytes are read as the account the IDL links to. That its program
    /// owns the account, and that its discriminator matches, is for the caller
    /// to check.
    pub fn account_data(mut self, address: Pubkey, data: Vec<u8>) -> Self {
        self.loaded.insert(address, data);
        self
    }

    /// The address of one account. `None` when it is left out of an instruction
    /// whose strategy is `omitted`.
    pub fn resolve_account(&self, name: &str) -> DynamicResult<Option<Pubkey>> {
        let found = Run::new(self).account_named(name)?;
        Ok(found.map(|found| found.address))
    }

    /// The address of every account, in the order of the instruction. `None`
    /// for one that is not passed.
    pub fn resolve_accounts(&self) -> DynamicResult<Vec<Option<Pubkey>>> {
        let run = Run::new(self);
        let accounts = self.node.accounts.iter();
        accounts
            .map(|account| Ok(run.account(account)?.map(|found| found.address)))
            .collect()
    }

    /// The defaults of the data's fields that its codec cannot work out, for
    /// `codama_dynamic_codecs_v2::get_node_codec_with_defaults`: those that come
    /// from an account or from another field. Only of the fields of the data
    /// itself, and only of those that take their default.
    pub fn resolve_defaults(&self) -> DynamicResult<ResolvedDefaults<'a>> {
        Run::new(self).defaults()
    }

    /// Whether the instruction may need what an account holds, as far as the
    /// IDL alone tells. It may still need none, when what has such a default is
    /// provided.
    pub fn reads_account_data(&self) -> DynamicResult<bool> {
        crate::reads::reads_account_data(self)
    }
}

/// An address, and its bump when it was derived.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Found {
    pub address: Pubkey,
    pub bump: Option<u8>,
}

impl From<Pubkey> for Found {
    fn from(address: Pubkey) -> Self {
        Self {
            address,
            bump: None,
        }
    }
}

/// One call of a [`Resolver`].
pub(crate) struct Run<'r, 'a> {
    pub with: &'r Resolver<'a>,
    pub evaluator: Evaluator<'a>,
    /// What was found so far. Without this, accounts that each need the next
    /// one twice double the work at every step.
    found: RefCell<HashMap<*const InstructionAccountNode, Option<Found>>>,
    /// The accounts and fields being worked out, each for the one before it.
    open: RefCell<Vec<String>>,
}

impl<'r, 'a> Run<'r, 'a> {
    pub(crate) fn new(with: &'r Resolver<'a>) -> Self {
        Self {
            with,
            evaluator: Evaluator::new(&with.linkables),
            found: RefCell::default(),
            open: RefCell::default(),
        }
    }

    /// Runs `find` for `name`, unless that is what is being worked out already.
    pub(crate) fn once<T>(
        &self,
        name: String,
        find: impl FnOnce() -> DynamicResult<T>,
    ) -> DynamicResult<T> {
        let _levels = self.evaluator.enter(LEVELS)?;
        if self.open.borrow().contains(&name) {
            let open = self.open.borrow();
            let chain = open.iter().chain([&name]).map(String::as_str);
            return Err(DynamicError::CircularAccountDependency {
                chain: chain.collect::<Vec<_>>().join(" -> "),
            });
        }
        self.open.borrow_mut().push(name);
        let found = find();
        self.open.borrow_mut().pop();
        found
    }

    pub(crate) fn account_node(&self, name: &str) -> DynamicResult<&'a InstructionAccountNode> {
        self.with.nodes.get(name).copied().ok_or_else(|| {
            let accounts = self.with.node.accounts.iter();
            let names: Vec<_> = accounts.map(|node| node.identifier.as_str()).collect();
            DynamicError::AccountNotFound {
                name: name.to_string(),
                available: names.join(", "),
            }
        })
    }

    pub(crate) fn account_named(&self, name: &str) -> DynamicResult<Option<Found>> {
        match self.with.accounts.get(name) {
            Some(Some(address)) => Ok(Some((*address).into())),
            _ => self.account(self.account_node(name)?),
        }
    }

    fn account(&self, node: &'a InstructionAccountNode) -> DynamicResult<Option<Found>> {
        self.evaluator.spend(1)?;
        let name = node.identifier.as_str();
        if let Some(Some(address)) = self.with.accounts.get(name) {
            return Ok(Some((*address).into()));
        }
        let key = std::ptr::from_ref(node);
        if let Some(found) = self.found.borrow().get(&key) {
            return Ok(*found);
        }
        let found = self.once(name.to_string(), || self.not_provided(node))?;
        self.found.borrow_mut().insert(key, found);
        Ok(found)
    }

    fn not_provided(&self, node: &'a InstructionAccountNode) -> DynamicResult<Option<Found>> {
        let is_optional = node.is_optional == Some(true);
        let is_left_out = self.with.accounts.contains_key(node.identifier.as_str());
        if is_optional && is_left_out {
            return self.left_out();
        }
        if let Some(default) = &*node.default_value {
            let default = NodeRef::from(default);
            if let Some(found) = self.default_of(node, default, &self.with.scope)? {
                return Ok(Some(found));
            }
            // A default may be nothing: a branch that is not there, or an
            // account that is left out.
            if is_optional {
                return self.left_out();
            }
        }
        Err(missing(node))
    }

    fn left_out(&self) -> DynamicResult<Option<Found>> {
        match self.with.node.optional_account_strategy {
            Some(OptionalAccountStrategy::Omitted) => Ok(None),
            Some(OptionalAccountStrategy::ProgramId) | None => {
                Ok(Some(program_address(&self.with.path)?.into()))
            }
            Some(_) => Err(DynamicError::InvalidType(
                "how an optional account is left out is not known".into(),
            )),
        }
    }

    /// The address `value` is, as the default of `node` or as a part of it, with
    /// what is injected into it from `scope`. `None` when it is nothing.
    pub(crate) fn default_of(
        &self,
        node: &'a InstructionAccountNode,
        value: NodeRef<'a>,
        scope: &ProvidedScope<'a>,
    ) -> DynamicResult<Option<Found>> {
        self.evaluator.spend(1)?;
        let address = match value {
            NodeRef::AccountValue(value) => return self.account_named(value.identifier.as_str()),
            NodeRef::ConditionalValue(value) => {
                let _levels = self.evaluator.enter(LEVELS)?;
                return match self.branch(value, scope)? {
                    Some(branch) => self.default_of(node, branch, scope),
                    None => Ok(None),
                };
            }
            NodeRef::InjectedValue(value) => {
                let _levels = self.evaluator.enter(LEVELS)?;
                let found = self.injected(value, scope)?;
                return self.default_of(node, found.node, &found.scope);
            }
            NodeRef::PdaValue(value) => return self.pda(value, scope).map(Some),
            NodeRef::AccountDataValue(value) => address_in(self.account_data(value)?)?,
            NodeRef::DataValue(value) => address_in(self.data_at(&value.path)?)?,
            NodeRef::ProgramIdValue(_) => program_address(&self.with.path)?,
            NodeRef::ProgramLink(value) => self.linked_program(node, value)?,
            NodeRef::PublicKeyValue(value) => parse_address(&value.public_key)?,
            // Who pays and who signs is for the caller to say.
            NodeRef::PayerValue(_) | NodeRef::IdentityValue(_) => return Err(missing(node)),
            other => return Err(unsupported(other)),
        };
        Ok(Some(address.into()))
    }

    fn linked_program(
        &self,
        node: &'a InstructionAccountNode,
        link: &'a ProgramLinkNode,
    ) -> DynamicResult<Pubkey> {
        let link = self.with.path.child(node).child(link);
        program_address(&self.with.linkables.get_path_or_err(&link)?)
    }

    /// The branch a condition takes, if it has that one.
    fn branch(
        &self,
        node: &'a ConditionalValueNode,
        scope: &ProvidedScope<'a>,
    ) -> DynamicResult<Option<NodeRef<'a>>> {
        let (if_true, if_false) = (node.if_true.as_ref(), node.if_false.as_ref());
        if node.value.is_none() && if_true.is_none() && if_false.is_none() {
            return Err(DynamicError::InvalidType(
                "a condition has neither a value nor a branch".into(),
            ));
        }
        let actual = match &*node.condition {
            ConditionalValueCondition::AccountValue(node) => {
                self.account_if_any(node.identifier.as_str())?
            }
            ConditionalValueCondition::DataValue(node) => self.data_at(&node.path)?,
            other => return Err(unsupported(other.into())),
        };
        let holds = match (&*node.value, actual) {
            (Some(expected), actual) => {
                let expected = self.evaluator.value(&self.with.path, scope, expected)?;
                match actual {
                    Some(actual) => self.equal(&actual, &expected)?,
                    None => false,
                }
            }
            (None, actual) => !matches!(actual, None | Some(Value::Option(None))),
        };
        let branch = if holds { if_true } else { if_false };
        Ok(branch.as_ref().map(NodeRef::from))
    }

    /// The address of an account, or `None` when there is none to be had: it is
    /// left out, or neither provided nor given a default.
    fn account_if_any(&self, name: &str) -> DynamicResult<Option<Value>> {
        let is_none = match self.with.accounts.get(name) {
            Some(address) => address.is_none(),
            None => self.account_node(name)?.default_value.is_none(),
        };
        if is_none {
            return Ok(None);
        }
        let found = self.account_named(name)?;
        Ok(found.map(|found| Value::PublicKey(found.address.to_bytes())))
    }
}

fn address_in(value: Option<Value>) -> DynamicResult<Pubkey> {
    match value {
        Some(value) => crate::value_to_address(&value),
        None => Err(DynamicError::UnexpectedAddressType(
            "there is no value".into(),
        )),
    }
}

pub(crate) fn missing(node: &InstructionAccountNode) -> DynamicError {
    DynamicError::AccountMissing(node.identifier.to_string())
}

pub(crate) fn unsupported(node: NodeRef<'_>) -> DynamicError {
    DynamicError::UnsupportedNodeKind(node.kind().to_string())
}

/// The address of the program `path` goes through.
pub(crate) fn program_address(path: &NodePath<'_>) -> DynamicResult<Pubkey> {
    let program = path
        .find_last::<ProgramNode>()
        .ok_or(CodamaError::NodeNotFound)?;
    parse_address(&program.public_key)
}
