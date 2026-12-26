//! Whether bytes are those of a node, as far as its discriminators tell.

use codama_dynamic_codecs_v2::{Constants, Linkables};
use codama_dynamic_core::{
    resolve_type_path_within, DynamicError, DynamicResult, NodePath, ProvidedScope,
    ResolveTypePathOptions,
};
use codama_errors::CodamaError;
use codama_nodes::{DiscriminatorNode, FieldDiscriminatorNode, HasKind, NodeRef, TypeNode};

/// What an account's data must be for a discriminator to match, as a filter of
/// a `getProgramAccounts` request.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum DataFilter {
    /// The data has `bytes` at `offset`.
    Memcmp { offset: u64, bytes: Vec<u8> },
    /// The data has this length.
    DataSize(u64),
}

impl DataFilter {
    /// Whether `data` passes. No bytes at all match anywhere, past the end too,
    /// as in Kit.
    pub fn matches(&self, data: &[u8]) -> bool {
        match self {
            DataFilter::Memcmp { offset, bytes } => usize::try_from(*offset)
                .ok()
                .and_then(|offset| data.get(offset..))
                .unwrap_or_default()
                .starts_with(bytes),
            DataFilter::DataSize(size) => data.len() as u64 == *size,
        }
    }
}

/// What tells an account, an event or an instruction apart: its discriminators,
/// and the type of its data, which an instruction may not have.
pub(crate) struct Candidate<'a> {
    pub discriminators: &'a [DiscriminatorNode],
    pub data: Option<&'a TypeNode>,
}

impl<'a> Candidate<'a> {
    pub(crate) fn of(node: NodeRef<'a>) -> DynamicResult<Self> {
        let (discriminators, data) = match node {
            NodeRef::Account(node) => (&node.discriminators, Some(&*node.data)),
            NodeRef::Event(node) => (&node.discriminators, Some(&*node.data)),
            NodeRef::Instruction(node) => (&node.discriminators, node.data.as_ref().as_ref()),
            other => return Err(DynamicError::UnsupportedNodeKind(other.kind().to_string())),
        };
        Ok(Self {
            discriminators,
            data,
        })
    }
}

/// Works out discriminators. One of these serves a whole identification, so that
/// all of them together are held to the work of making one codec.
pub(crate) struct Discriminators<'a, 'l> {
    linkables: &'l Linkables<'a>,
    constants: Constants<'a>,
}

impl<'a, 'l> Discriminators<'a, 'l> {
    pub(crate) fn new(linkables: &'l Linkables<'a>) -> Self {
        Self {
            linkables,
            constants: Constants::new(linkables),
        }
    }

    /// Whether `bytes` match every discriminator of the node at the end of
    /// `path`, and it has any. The first that does not match settles it: those
    /// after it are not looked at.
    pub(crate) fn all_match(
        &self,
        path: &NodePath<'a>,
        candidate: &Candidate<'a>,
        bytes: &[u8],
    ) -> DynamicResult<bool> {
        for discriminator in candidate.discriminators {
            if !self.filter(path, candidate, discriminator)?.matches(bytes) {
                return Ok(false);
            }
        }
        Ok(!candidate.discriminators.is_empty())
    }

    pub(crate) fn filter(
        &self,
        path: &NodePath<'a>,
        candidate: &Candidate<'a>,
        discriminator: &'a DiscriminatorNode,
    ) -> DynamicResult<DataFilter> {
        Ok(match discriminator {
            DiscriminatorNode::Constant(node) => DataFilter::Memcmp {
                offset: node.offset,
                bytes: self.constants.bytes(&path.child(&node.constant))?,
            },
            DiscriminatorNode::Field(node) => {
                let field = self.field(path, candidate, node)?;
                let scope = ProvidedScope::from_path(path);
                DataFilter::Memcmp {
                    offset: node.offset,
                    bytes: self.constants.default_bytes(&field, scope)?,
                }
            }
            DiscriminatorNode::Size(node) => DataFilter::DataSize(node.size),
            _ => {
                return Err(DynamicError::UnsupportedNodeKind(
                    discriminator.kind().to_string(),
                ))
            }
        })
    }

    /// The struct field a discriminator names, where it is defined. The data of
    /// other accounts is out of its reach: only these bytes are at hand.
    fn field(
        &self,
        path: &NodePath<'a>,
        candidate: &Candidate<'a>,
        discriminator: &FieldDiscriminatorNode,
    ) -> DynamicResult<NodePath<'a>> {
        let not_found = || DynamicError::DiscriminatorFieldNotFound(discriminator.path.to_string());
        let data = path.child(candidate.data.ok_or_else(not_found)?);
        let field = resolve_type_path_within(
            &data,
            &discriminator.path,
            self.linkables,
            ResolveTypePathOptions::default(),
            |work| self.constants.spend(work),
        );
        match field {
            Ok(field) if matches!(field.last(), Some(NodeRef::StructFieldType(_))) => Ok(field),
            Ok(_) | Err(DynamicError::Codama(CodamaError::CannotResolvePath { .. })) => {
                Err(not_found())
            }
            Err(error) => Err(error),
        }
    }
}
