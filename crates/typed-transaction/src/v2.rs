//! The v2 message: a v1 message (SIMD-0385) whose version byte is 130.
//!
//! SIMD-0759 changes two things of a v1 transaction: the version byte and
//! the encoding of `Signatures`. Every other field is encoded and sanitized
//! as in v1, so [`Message`] wraps [`solana_message::v1::Message`] and uses
//! its encoder, decoder and `validate` unchanged. Only the version byte, the
//! size limit and what reads or writes them are this module's own.
//!
//! The names here are those of `solana_message::v1`, so that code written
//! against this module moves to an upstream `v2` by changing its imports.

use core::ops::{Deref, DerefMut};

use solana_address::Address;
use solana_hash::Hash;
use solana_instruction::Instruction;
use solana_message::compiled_instruction::CompiledInstruction;
use solana_message::{v1, CompileError, MessageHeader, MESSAGE_VERSION_PREFIX};
use solana_sanitize::{Sanitize, SanitizeError};

pub use solana_message::v1::{
    MessageError, TransactionConfig, TransactionConfigMask, DEFAULT_HEAP_SIZE, FIXED_HEADER_SIZE,
    MAX_ADDRESSES, MAX_HEAP_SIZE, MAX_INSTRUCTIONS, MAX_SIGNATURES, MIN_HEAP_SIZE,
};

use crate::Error;

/// Version byte of v2 messages (decimal 130).
pub const V2_PREFIX: u8 = MESSAGE_VERSION_PREFIX | 2;

/// Maximum transaction size for the v2 format in bytes. It is v2's own
/// limit, whatever v1's is.
pub const MAX_TRANSACTION_SIZE: usize = 8192;

/// A v2 transaction message (SIMD-0759): the fields of a v1 message, signed
/// behind the version byte `0x82`.
///
/// It derefs to [`v1::Message`] for its fields (`header`, `config`,
/// `lifetime_specifier`, `account_keys`, `instructions`) and for the v1
/// methods that read them. [`Message::serialize`] is this type's own and
/// writes `0x82`: called on a `v2::Message` it is always the one reached,
/// before any deref. v1's `serialize`, which writes `0x81`, is reached only
/// by asking for the v1 message by name ([`Message::as_v1`],
/// [`Message::into_v1`], or a `&v1::Message` taken from this one).
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Message(v1::Message);

impl Message {
    /// Create a new v2 message.
    pub fn new(
        header: MessageHeader,
        config: TransactionConfig,
        lifetime_specifier: Hash,
        account_keys: Vec<Address>,
        instructions: Vec<CompiledInstruction>,
    ) -> Self {
        Self(v1::Message::new(
            header,
            config,
            lifetime_specifier,
            account_keys,
            instructions,
        ))
    }

    /// Create a signable transaction message from a `payer` public key,
    /// `recent_blockhash` and list of `instructions`, with no configuration.
    ///
    /// The payer and every other signer are addresses: an Ed25519 public key,
    /// or the typed signer address of a key of another scheme.
    pub fn try_compile(
        payer: &Address,
        instructions: &[Instruction],
        recent_blockhash: Hash,
    ) -> Result<Self, CompileError> {
        Self::try_compile_with_config(
            payer,
            instructions,
            recent_blockhash,
            TransactionConfig::empty(),
        )
    }

    /// Create a signable transaction message from a `payer` public key,
    /// `recent_blockhash`, list of `instructions` and a transaction `config`.
    pub fn try_compile_with_config(
        payer: &Address,
        instructions: &[Instruction],
        recent_blockhash: Hash,
        config: TransactionConfig,
    ) -> Result<Self, CompileError> {
        v1::Message::try_compile_with_config(payer, instructions, recent_blockhash, config)
            .map(Self)
    }

    /// Serialize this message with the v2 version prefix byte. These are the
    /// bytes every signer signs.
    pub fn serialize(&self) -> Vec<u8> {
        // The body is v1's, written by v1's encoder.
        wincode::serialize(&(V2_PREFIX, &self.0))
            .expect("a message in memory always serializes, as in v1")
    }

    /// The bytes [`Self::serialize`] writes: the version byte and the body.
    /// (`size`, reached through deref, is v1's and counts the body alone.)
    pub fn serialized_size(&self) -> usize {
        self.0.size().saturating_add(1)
    }

    /// Reads a message from exactly the bytes [`Self::serialize`] writes:
    /// the version byte `0x82`, then the body, and nothing after it.
    ///
    /// As when v1 deserializes, the message is parsed, not validated: call
    /// [`Self::validate`]. (v1's free `deserialize` takes the body without
    /// its version byte. This one takes what was signed.)
    pub fn deserialize(input: &[u8]) -> Result<Self, Error> {
        let (message, len) = Self::deserialize_prefix(input)?;
        match input.len().checked_sub(len) {
            Some(0) => Ok(message),
            Some(extra) => Err(Error::TrailingBytes(extra)),
            None => Err(Error::MessageTruncated),
        }
    }

    /// Reads the message `input` begins with, and says how many bytes it is.
    /// What follows it, a transaction's signatures, is left alone.
    pub(crate) fn deserialize_prefix(input: &[u8]) -> Result<(Self, usize), Error> {
        let body = match input.split_first() {
            Some((&V2_PREFIX, body)) => body,
            Some((other, _)) => return Err(Error::InvalidVersion(Some(*other))),
            None => return Err(Error::InvalidVersion(None)),
        };
        let message = v1::deserialize(body).map_err(|_| Error::InvalidMessage)?;
        let len = message.size().saturating_add(1);
        if len > input.len() {
            return Err(Error::MessageTruncated);
        }
        Ok((Self(message), len))
    }

    /// The rules of SIMD-0385 for a message, which v2 keeps unchanged.
    pub fn validate(&self) -> Result<(), MessageError> {
        self.0.validate()
    }

    /// The v1 message this one wraps. Its `serialize` writes a v1 message,
    /// version byte `0x81`, which no v2 signature signs.
    pub fn as_v1(&self) -> &v1::Message {
        &self.0
    }

    /// Unwraps the v1 message.
    pub fn into_v1(self) -> v1::Message {
        self.0
    }
}

impl From<v1::Message> for Message {
    /// The same fields as a v2 message. Signatures over one do not verify
    /// for the other: the version byte is signed.
    fn from(message: v1::Message) -> Self {
        Self(message)
    }
}

impl Deref for Message {
    type Target = v1::Message;

    fn deref(&self) -> &v1::Message {
        &self.0
    }
}

impl DerefMut for Message {
    fn deref_mut(&mut self) -> &mut v1::Message {
        &mut self.0
    }
}

impl Sanitize for Message {
    fn sanitize(&self) -> Result<(), SanitizeError> {
        Ok(self.validate()?)
    }
}
