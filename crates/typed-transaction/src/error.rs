//! What can be wrong with a v2 transaction, its bytes or a typed signer.

use solana_address::Address;
use solana_message::v1::MessageError;
use solana_sanitize::SanitizeError;

/// An error from parsing, building or addressing a v2 transaction.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum Error {
    /// The transaction is longer than [`MAX_TRANSACTION_SIZE`](crate::v2::MAX_TRANSACTION_SIZE).
    #[error("transaction is {0} bytes, more than the 8192 a v2 transaction may be")]
    TransactionTooLarge(usize),
    /// The bytes do not begin with the v2 version byte. A legacy, v0 or v1
    /// transaction, or no bytes at all (`None`).
    #[error("not a v2 transaction: it begins with {0:?}, not 0x82")]
    InvalidVersion(Option<u8>),
    /// The message ends before its own counts say it does.
    #[error("the message is cut short")]
    MessageTruncated,
    /// The message's bytes do not parse as a v1 message body.
    #[error("the message does not parse")]
    InvalidMessage,
    /// The message's configuration mask has a bit this crate does not know,
    /// or one of the two priority fee bits without the other.
    #[error("invalid transaction config mask")]
    InvalidConfigMask,
    /// The message breaks a rule of SIMD-0385.
    #[error("invalid message: {0}")]
    Message(MessageError),
    /// A scheme identifier this crate does not know.
    #[error("unknown signature scheme 0x{0:02x}")]
    UnknownScheme(u8),
    /// The transaction ends inside the signature entry at this index, or
    /// before it.
    #[error("the transaction ends before signature entry {0} does")]
    SignaturesTruncated(usize),
    /// Bytes follow the last signature entry.
    #[error("{0} bytes follow the last signature entry")]
    TrailingBytes(usize),
    /// A bump, public key or signature of the wrong length for its scheme.
    #[error("wrong length for a {0} of this scheme")]
    InvalidLength(&'static str),
    /// Ed25519 signers have no typed signer address: their address is their
    /// public key.
    #[error("an Ed25519 signer's address is its public key, not a typed signer address")]
    NoTypedSignerAddress,
    /// The bump gives an address on the Ed25519 curve, which a typed signer's
    /// address must not be.
    #[error("the bump gives an address on the Ed25519 curve")]
    InvalidBump,
    /// No bump from 255 to 0 gives an address off the curve. For a real key
    /// this does not happen (the chance is 2^-256).
    #[error("no bump gives an address off the Ed25519 curve")]
    NoValidBump,
    /// The address is not one of the message's required signers.
    #[error("{0} is not a signer of this transaction")]
    SignerNotFound(Address),
    /// A required signer whose address is off the Ed25519 curve, so that no
    /// Ed25519 signature can ever verify for it, was given no description of
    /// its scheme, bump and public key.
    #[error("signer {0} is not an Ed25519 key and no scheme was given for it")]
    MissingSignerDescription(Address),
    /// The signature's scheme, bump or public key are not those of the signer
    /// it was offered for.
    #[error("the signature is not of signer {0}'s scheme, bump and public key")]
    SignerMismatch(Address),
    /// The private key bytes are not an ML-DSA-44 private key, or the public
    /// key given with them is not theirs.
    #[error("invalid ML-DSA-44 key: {0}")]
    InvalidKey(&'static str),
    /// Not 64 hexadecimal digits.
    #[error("a transaction id is 64 hexadecimal digits")]
    InvalidTransactionId,
}

impl From<MessageError> for Error {
    fn from(error: MessageError) -> Self {
        Self::Message(error)
    }
}

impl From<Error> for SanitizeError {
    fn from(error: Error) -> Self {
        match error {
            Error::Message(error) => error.into(),
            Error::SignaturesTruncated(_) | Error::MessageTruncated => {
                SanitizeError::IndexOutOfBounds
            }
            _ => SanitizeError::InvalidValue,
        }
    }
}
