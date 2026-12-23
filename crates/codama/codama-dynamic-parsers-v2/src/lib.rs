//! What the bytes of an account, an event or an instruction are, from an IDL of
//! spec 2.0.
//!
//! Rust counterpart of TypeScript's `@codama/dynamic-parsers` 2.0. A [`Parser`]
//! finds the node whose discriminators match the bytes, and reads them with it:
//!
//! ```
//! use codama_dynamic_codecs_v2::Value;
//! use codama_dynamic_parsers_v2::{ParsableKind, Parser};
//! use codama_nodes::{
//!     AccountNode, IntegerTypeNode, ProgramNode, RootNode, SizeDiscriminatorNode, U16,
//! };
//!
//! let root = RootNode::new(ProgramNode {
//!     accounts: vec![AccountNode {
//!         discriminators: vec![SizeDiscriminatorNode::new(2).into()],
//!         ..AccountNode::new("counter", IntegerTypeNode::le(U16))
//!     }],
//!     ..ProgramNode::new("token", "TokenkegQfeZyiNwAJbNbGKPFXCWuBvf9Ss623VQ5DA")
//! });
//! let parser = Parser::new(&root);
//! let parsed = parser.parse(&[1, 2], &[ParsableKind::Account], None).unwrap().unwrap();
//! assert_eq!(parsed.path.to_string(), "[programNode]token.[accountNode]counter");
//! assert_eq!(parsed.value, Value::from(513u128));
//! ```
//!
//! The IDL may be anybody's, and so may the bytes: see the limits of
//! `codama-dynamic-core` and `codama-dynamic-codecs-v2`, which hold here.

mod accounts;
mod discriminators;

pub use accounts::{identify_accounts, AccountIdentity, ParsedAccount};
pub use discriminators::DataFilter;
pub use solana_instruction::{AccountMeta, Instruction};
pub use solana_pubkey::Pubkey;

use codama_dynamic_codecs_v2::{get_node_codec, Linkables, Value};
use codama_dynamic_core::{get_linkables_from_node, DynamicResult, NodePath};
use codama_nodes::{InstructionNode, NodeRef, ProgramNode, RootNode};
use discriminators::{Candidate, Discriminators};
use std::fmt;
use std::rc::Rc;

/// The kinds of node whose bytes can be identified.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ParsableKind {
    Account,
    Event,
    Instruction,
}

/// All of them, in the order they are searched.
pub const ALL_PARSABLE_KINDS: [ParsableKind; 3] = [
    ParsableKind::Account,
    ParsableKind::Event,
    ParsableKind::Instruction,
];

/// Bytes, read.
#[derive(Debug, Clone)]
pub struct ParsedData<'a> {
    /// The node they were read with: `[root, program, node]`.
    pub path: NodePath<'a>,
    pub value: Value,
    /// How many bytes follow those the node describes. They are not an error,
    /// but whoever shows the value should say that they were not read.
    pub unread: usize,
}

/// An instruction, read.
#[derive(Debug, Clone)]
pub struct ParsedInstruction<'a> {
    pub path: NodePath<'a>,
    /// The instruction at the end of `path`.
    pub node: &'a InstructionNode,
    pub value: Value,
    /// See [`ParsedData::unread`].
    pub unread: usize,
    /// Every account it passes, in its order.
    pub accounts: Vec<ParsedAccount<'a>>,
}

impl<'a> ParsedInstruction<'a> {
    /// The accounts that are there and whose name is certain.
    pub fn named_accounts(&self) -> impl Iterator<Item = (&'a str, &AccountMeta)> {
        self.accounts
            .iter()
            .filter_map(|account| Some((account.name()?, &account.meta)))
    }

    /// The accounts after the named ones.
    pub fn remaining_accounts(&self) -> impl Iterator<Item = &AccountMeta> {
        self.with_identity(AccountIdentity::Remaining)
    }

    /// The accounts that could be more than one thing.
    pub fn unidentified_accounts(&self) -> impl Iterator<Item = &AccountMeta> {
        self.with_identity(AccountIdentity::Unidentified)
    }

    fn with_identity(&self, identity: AccountIdentity<'a>) -> impl Iterator<Item = &AccountMeta> {
        self.accounts
            .iter()
            .filter(move |account| account.identity == identity)
            .map(|account| &account.meta)
    }
}

/// Identifies and reads bytes with one IDL.
#[derive(Clone)]
pub struct Parser<'a> {
    root: &'a RootNode,
    linkables: Linkables<'a>,
}

impl fmt::Debug for Parser<'_> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Parser")
            .field("program", &self.root.program.identifier)
            .finish_non_exhaustive()
    }
}

impl<'a> Parser<'a> {
    pub fn new(root: &'a RootNode) -> Self {
        Self::with_linkables(root, Rc::new(get_linkables_from_node(root)))
    }

    /// For who has the `linkables` of `root` already.
    pub fn with_linkables(root: &'a RootNode, linkables: Linkables<'a>) -> Self {
        Self { root, linkables }
    }

    pub fn root(&self) -> &'a RootNode {
        self.root
    }

    pub fn linkables(&self) -> &Linkables<'a> {
        &self.linkables
    }

    /// The first account, event or instruction, of the `kinds` asked for, whose
    /// discriminators all match `bytes`. `None` when there is none.
    ///
    /// With a `program`, only the programs of that address are searched, and
    /// bytes of one the IDL does not have are never identified: two programs may
    /// well use the same discriminator. Without one, all are, the main program
    /// first.
    ///
    /// When nothing matches, a program's only node of these kinds is taken if it
    /// has no discriminators, like the one instruction of memo v4. Without a
    /// `program` that goes for the main program alone.
    pub fn identify(
        &self,
        bytes: &[u8],
        kinds: &[ParsableKind],
        program: Option<&Pubkey>,
    ) -> DynamicResult<Option<NodePath<'a>>> {
        let address = program.map(Pubkey::to_string);
        let programs = std::iter::once(&self.root.program)
            .chain(&self.root.additional_programs)
            .filter(|program| {
                address
                    .as_ref()
                    .is_none_or(|address| program.public_key == *address)
            });

        let discriminators = Discriminators::new(&self.linkables);
        for program in programs.clone() {
            for node in nodes(program, kinds) {
                let candidate = Candidate::of(node)?;
                let path = self.path(program, node);
                if discriminators.all_match(&path, &candidate, bytes)? {
                    return Ok(Some(path));
                }
            }
        }

        let alone = |program: &'a ProgramNode| -> DynamicResult<Option<NodePath<'a>>> {
            let mut nodes = nodes(program, kinds);
            let (Some(node), None) = (nodes.next(), nodes.next()) else {
                return Ok(None);
            };
            let anything = Candidate::of(node)?.discriminators.is_empty();
            Ok(anything.then(|| self.path(program, node)))
        };
        if address.is_none() {
            return alone(&self.root.program);
        }
        for program in programs {
            if let Some(path) = alone(program)? {
                return Ok(Some(path));
            }
        }
        Ok(None)
    }

    /// Identifies `bytes` as [`Self::identify`] does, and reads them. `None`
    /// when they are not identified, and an error when they are and yet cannot
    /// be read, such as bytes that are cut short.
    pub fn parse(
        &self,
        bytes: &[u8],
        kinds: &[ParsableKind],
        program: Option<&Pubkey>,
    ) -> DynamicResult<Option<ParsedData<'a>>> {
        self.identify(bytes, kinds, program)?
            .map(|path| self.parse_as(path, bytes))
            .transpose()
    }

    /// Reads `bytes` with the node at the end of `path`, whatever its
    /// discriminators, for who knows by other means what they are.
    pub fn parse_as(&self, path: NodePath<'a>, bytes: &[u8]) -> DynamicResult<ParsedData<'a>> {
        let codec = get_node_codec(&path, &self.linkables)?;
        let (value, end) = codec.read(bytes, 0)?;
        Ok(ParsedData {
            path,
            value,
            unread: bytes.len().saturating_sub(end),
        })
    }

    /// Reads an instruction of one of the IDL's programs: its data as
    /// [`Self::parse`] does, and which account each one it passes is.
    pub fn parse_instruction(
        &self,
        instruction: &Instruction,
    ) -> DynamicResult<Option<ParsedInstruction<'a>>> {
        let kinds = [ParsableKind::Instruction];
        let program = Some(&instruction.program_id);
        let Some(parsed) = self.parse(&instruction.data, &kinds, program)? else {
            return Ok(None);
        };
        let Some(NodeRef::Instruction(node)) = parsed.path.last() else {
            return Ok(None);
        };
        Ok(Some(ParsedInstruction {
            node,
            accounts: identify_accounts(node, instruction)?,
            path: parsed.path,
            value: parsed.value,
            unread: parsed.unread,
        }))
    }

    /// Whether `bytes` can be those of the node at the end of `path`, as far as
    /// its discriminators tell. Any can when it has none.
    pub fn matches(&self, path: &NodePath<'a>, bytes: &[u8]) -> DynamicResult<bool> {
        let candidate = candidate_at(path)?;
        Ok(candidate.discriminators.is_empty()
            || Discriminators::new(&self.linkables).all_match(path, &candidate, bytes)?)
    }

    /// The filters that let through what [`Self::matches`] does, for a node to
    /// find a program's accounts with. None when it has no discriminators.
    pub fn filters(&self, path: &NodePath<'a>) -> DynamicResult<Vec<DataFilter>> {
        let candidate = candidate_at(path)?;
        let discriminators = Discriminators::new(&self.linkables);
        candidate
            .discriminators
            .iter()
            .map(|discriminator| discriminators.filter(path, &candidate, discriminator))
            .collect()
    }

    fn path(&self, program: &'a ProgramNode, node: NodeRef<'a>) -> NodePath<'a> {
        NodePath::from(vec![self.root.into(), program.into(), node])
    }
}

fn candidate_at<'a>(path: &NodePath<'a>) -> DynamicResult<Candidate<'a>> {
    let node = path
        .last()
        .ok_or(codama_errors::CodamaError::NodeNotFound)?;
    Candidate::of(node)
}

/// The nodes of `program` of these kinds: its accounts, then its events, then
/// its instructions.
fn nodes<'a>(
    program: &'a ProgramNode,
    kinds: &[ParsableKind],
) -> impl Iterator<Item = NodeRef<'a>> {
    let wanted = |kind| kinds.contains(&kind);
    let accounts =
        wanted(ParsableKind::Account).then(|| program.accounts.iter().map(NodeRef::from));
    let events = wanted(ParsableKind::Event).then(|| program.events.iter().map(NodeRef::from));
    let instructions =
        wanted(ParsableKind::Instruction).then(|| program.instructions.iter().map(NodeRef::from));
    accounts
        .into_iter()
        .flatten()
        .chain(events.into_iter().flatten())
        .chain(instructions.into_iter().flatten())
}
