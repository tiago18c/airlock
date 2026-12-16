//! The v2 transaction: a v2 message and one typed signature per required
//! signer.
//!
//! `try_new`, the signature count rules of `sanitize` and
//! `uses_durable_nonce` are adapted from `VersionedTransaction` of
//! `solana-transaction` 4.3.0 (<https://github.com/anza-xyz/solana-sdk>,
//! Apache-2.0, Copyright Anza Maintainers), changed for typed signatures. The
//! rest is this crate's.

use core::cmp::Ordering;

use sha2::{Digest, Sha256};
use solana_address::Address;
use solana_message::inline_nonce::is_advance_nonce_instruction_data;
use solana_sanitize::{Sanitize, SanitizeError};
use solana_sdk_ids::system_program;
use solana_signer::SignerError;

use crate::v2::{Message, MAX_TRANSACTION_SIZE};
use crate::wire::TransactionView;
use crate::{Error, SignerDescription, TypedSignature, TypedSigner};

/// The index of the instruction that advances a nonce, in a transaction
/// that uses one.
const NONCED_TX_MARKER_IX_INDEX: usize = 0;

/// The identifier of a v2 transaction. **Provisional.**
///
/// A v2 transaction cannot be named by its first signature: ML-DSA signing
/// is randomized, so one transaction has many valid signatures. SIMD-0759
/// leaves the replacement to the transaction identifier discussion
/// (solana-improvement-documents discussion #763), which must be settled
/// before the proposal activates. This type is that discussion's leading
/// option, `sha256(message)` over the bytes the signers sign, written as 64
/// lowercase hexadecimal digits. Expect it to change, and do not store it
/// where a change would lose track of a transaction.
#[derive(Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct TransactionId([u8; 32]);

impl TransactionId {
    /// The identifier of the transaction whose message is `message_data`:
    /// its bytes before the signatures, version byte included.
    pub fn of_message(message_data: &[u8]) -> Self {
        Self(Sha256::digest(message_data).into())
    }

    /// An identifier from its 32 bytes.
    pub const fn new_from_array(bytes: [u8; 32]) -> Self {
        Self(bytes)
    }

    /// The 32 bytes.
    pub const fn to_bytes(self) -> [u8; 32] {
        self.0
    }

    /// The 32 bytes.
    pub const fn as_bytes(&self) -> &[u8; 32] {
        &self.0
    }
}

impl AsRef<[u8]> for TransactionId {
    fn as_ref(&self) -> &[u8] {
        &self.0
    }
}

impl core::fmt::Display for TransactionId {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        for byte in self.0 {
            write!(f, "{byte:02x}")?;
        }
        Ok(())
    }
}

impl core::fmt::Debug for TransactionId {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        write!(f, "TransactionId({self})")
    }
}

impl core::str::FromStr for TransactionId {
    type Err = Error;

    /// Reads 64 hexadecimal digits, of either case.
    fn from_str(text: &str) -> Result<Self, Error> {
        let digits = text.as_bytes();
        if digits.len() != 64 {
            return Err(Error::InvalidTransactionId);
        }
        let digit = |byte: u8| {
            char::from(byte)
                .to_digit(16)
                .and_then(|value| u8::try_from(value).ok())
                .ok_or(Error::InvalidTransactionId)
        };
        let mut bytes = [0u8; 32];
        let (pairs, _) = digits.as_chunks::<2>();
        for (byte, [high, low]) in bytes.iter_mut().zip(pairs) {
            *byte = digit(*high)? << 4 | digit(*low)?;
        }
        Ok(Self(bytes))
    }
}

/// An atomic v2 transaction (SIMD-0759).
///
/// The counterpart of `solana_transaction::versioned::VersionedTransaction`
/// for the one version it does not hold, with [`TypedSignature`] entries
/// where that has 64-byte signatures.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Transaction {
    /// One entry per required signer, in the order of the signers'
    /// addresses in the message.
    pub signatures: Vec<TypedSignature>,
    /// Message to sign.
    pub message: Message,
}

impl Transaction {
    /// Signs a message and if successful, returns a signed transaction.
    ///
    /// As `VersionedTransaction::try_new`: `signers` are the message's
    /// required signers, each once, in any order.
    pub fn try_new(message: Message, signers: &[&dyn TypedSigner]) -> Result<Self, SignerError> {
        let expected_signer_keys = Self::signer_keys_of(&message)
            .ok_or_else(|| SignerError::InvalidInput("invalid message".to_string()))?;

        let signer_keys = signers
            .iter()
            .map(|signer| signer.try_address())
            .collect::<Result<Vec<_>, SignerError>>()?;

        match signer_keys.len().cmp(&expected_signer_keys.len()) {
            Ordering::Greater => Err(SignerError::TooManySigners),
            Ordering::Less => Err(SignerError::NotEnoughSigners),
            Ordering::Equal => Ok(()),
        }?;

        let message_data = message.serialize();
        let signatures = expected_signer_keys
            .iter()
            .map(|signer_key| {
                let index = signer_keys
                    .iter()
                    .position(|key| key == signer_key)
                    .ok_or(SignerError::KeypairPubkeyMismatch)?;
                sign_as(signers[index], signer_key, &message_data)
            })
            .collect::<Result<Vec<_>, SignerError>>()?;

        Ok(Self {
            signatures,
            message,
        })
    }

    /// A transaction no one has signed yet: one entry per required signer,
    /// with zero bytes where its signature goes.
    ///
    /// `signers` describes the signers that are not Ed25519 keys: an entry's
    /// scheme, bump and public key are part of the unsigned transaction,
    /// since they fix its length. A signer no description names is taken for
    /// an Ed25519 key, unless its address is off the Ed25519 curve, where no
    /// Ed25519 signature could ever verify: that is
    /// [`Error::MissingSignerDescription`]. A description of an address that
    /// is not a required signer is [`Error::SignerNotFound`].
    pub fn new_unsigned(message: Message, signers: &[SignerDescription]) -> Result<Self, Error> {
        let expected_signer_keys = Self::signer_keys_of(&message)
            .ok_or(solana_message::v1::MessageError::NotEnoughAddressesForSignatures)?;

        let mut signatures: Vec<Option<TypedSignature>> = vec![None; expected_signer_keys.len()];
        for description in signers {
            let address = description.address()?;
            let index = expected_signer_keys
                .iter()
                .position(|key| *key == address)
                .ok_or(Error::SignerNotFound(address))?;
            signatures[index] = Some(description.unsigned_signature());
        }
        let signatures = signatures
            .into_iter()
            .zip(expected_signer_keys)
            .map(|(signature, key)| match signature {
                Some(signature) => Ok(signature),
                None if key.is_on_curve() => Ok(TypedSignature::default()),
                None => Err(Error::MissingSignerDescription(*key)),
            })
            .collect::<Result<Vec<_>, Error>>()?;

        Ok(Self {
            signatures,
            message,
        })
    }

    /// The addresses of the message's required signers, when it has that
    /// many addresses.
    fn signer_keys_of(message: &Message) -> Option<&[Address]> {
        message
            .account_keys
            .get(..usize::from(message.header.num_required_signatures))
    }

    /// The addresses that must sign, in the order of their entries. Empty
    /// for a message that names more signers than it has addresses.
    pub fn signer_keys(&self) -> &[Address] {
        Self::signer_keys_of(&self.message).unwrap_or(&[])
    }

    /// The index of `address` among the required signers, which is the index
    /// of its entry.
    pub fn signer_index(&self, address: &Address) -> Option<usize> {
        self.signer_keys().iter().position(|key| key == address)
    }

    /// The entry of the signer `address`.
    pub fn signature_of(&self, address: &Address) -> Option<&TypedSignature> {
        self.signatures.get(self.signer_index(address)?)
    }

    /// Signs with some of the required signers, leaving the other entries as
    /// they are. Each signer's entry is replaced whole by the one it makes.
    ///
    /// Fails with `KeypairPubkeyMismatch` if a signer is not a required
    /// signer of the message, and with `InvalidInput` if the transaction
    /// does not have an entry for each required signer (make it with
    /// [`Self::new_unsigned`]). On failure nothing is changed.
    pub fn try_partial_sign(&mut self, signers: &[&dyn TypedSigner]) -> Result<(), SignerError> {
        if self.signatures.len() != self.signer_keys().len() {
            return Err(SignerError::InvalidInput(
                "the transaction does not have one entry per required signer".to_string(),
            ));
        }
        let message_data = self.message_data();
        let signed = signers
            .iter()
            .map(|signer| {
                let address = signer.try_address()?;
                let index = self
                    .signer_index(&address)
                    .ok_or(SignerError::KeypairPubkeyMismatch)?;
                Ok((index, sign_as(*signer, &address, &message_data)?))
            })
            .collect::<Result<Vec<_>, SignerError>>()?;
        for (index, signature) in signed {
            self.signatures[index] = signature;
        }
        Ok(())
    }

    /// Puts `signature` in as the entry of the signer `address`, as a
    /// signature that came back from another device is. It is not verified:
    /// [`Self::verify`] does that.
    ///
    /// Fails if `address` is not a required signer, if the transaction has
    /// no entry at its index, or if the entry cannot be that signer's: an
    /// entry with a public key that does not derive `address`, or an Ed25519
    /// entry for an address off the Ed25519 curve.
    pub fn replace_signature(
        &mut self,
        address: &Address,
        signature: TypedSignature,
    ) -> Result<(), Error> {
        let index = self
            .signer_index(address)
            .ok_or(Error::SignerNotFound(*address))?;
        let fits = match signature.typed_signer_address() {
            Some(derived) => derived.as_ref() == Ok(address),
            None => address.is_on_curve(),
        };
        if !fits {
            return Err(Error::SignerMismatch(*address));
        }
        let slot = self
            .signatures
            .get_mut(index)
            .ok_or(Error::SignaturesTruncated(index))?;
        *slot = signature;
        Ok(())
    }

    /// Whether every required signer has an entry with a signature in it.
    /// Signed is not verified: an entry is unsigned only while its signature
    /// bytes are all zero.
    pub fn is_signed(&self) -> bool {
        self.signatures.len() == self.signer_keys().len()
            && !self.signatures.is_empty()
            && self.signatures.iter().all(TypedSignature::is_signed)
    }

    /// The bytes every signature signs: the transaction before its
    /// `Signatures` field. They begin with the version byte `0x82`.
    pub fn message_data(&self) -> Vec<u8> {
        self.message.serialize()
    }

    /// The transaction's size on the wire.
    pub fn size(&self) -> usize {
        self.signatures
            .iter()
            .fold(self.message.serialized_size(), |size, signature| {
                size.saturating_add(signature.encoded_len())
            })
    }

    /// The transaction as it is on the wire: the message, then each entry.
    /// Nothing counts the entries: a reader takes `num_required_signatures`
    /// of them, so a transaction with another number of entries does not
    /// read back ([`Self::sanitize`] says so before it is sent).
    pub fn serialize(&self) -> Vec<u8> {
        let mut wire = Vec::with_capacity(self.size());
        wire.extend_from_slice(&self.message.serialize());
        for signature in &self.signatures {
            signature.write_to(&mut wire);
        }
        wire
    }

    /// Reads a transaction from its bytes on the wire.
    ///
    /// Fails when `wire` is longer than 8,192 bytes; does not begin with
    /// `0x82` (a legacy, v0 or v1 transaction); holds a message that does
    /// not parse; has an entry of an unknown scheme; ends before its
    /// `num_required_signatures` entries do; or goes on after them.
    ///
    /// As in the SDK, reading does not check the message's own rules:
    /// [`Self::sanitize`] does, and [`Self::verify`] the signatures.
    pub fn deserialize(wire: &[u8]) -> Result<Self, Error> {
        let view = TransactionView::try_new(wire)?;
        let (message, message_len) = Message::deserialize_prefix(wire)?;
        // Two readers of the message, v1's parser and the view's scan, must
        // put its end at the same byte.
        if message_len != view.message_len() {
            return Err(Error::InvalidMessage);
        }
        let signatures = view
            .entries()
            .iter()
            .map(|entry| {
                TypedSignature::from_parts(
                    entry.scheme,
                    &wire[entry.bump.clone()],
                    &wire[entry.public_key.clone()],
                    &wire[entry.signature.clone()],
                )
            })
            .collect::<Result<Vec<_>, Error>>()?;
        Ok(Self {
            signatures,
            message,
        })
    }

    /// The checks a transaction must pass before its signatures are worth
    /// verifying: the message's rules (v1's, unchanged), one entry per
    /// required signer, and no more than 8,192 bytes on the wire.
    pub fn sanitize(&self) -> Result<(), SanitizeError> {
        self.message.sanitize()?;
        self.sanitize_signatures()?;
        if self.size() > MAX_TRANSACTION_SIZE {
            return Err(SanitizeError::InvalidValue);
        }
        Ok(())
    }

    fn sanitize_signatures(&self) -> Result<(), SanitizeError> {
        let num_required_signatures = usize::from(self.message.header.num_required_signatures);
        let num_signatures = self.signatures.len();
        match num_required_signatures.cmp(&num_signatures) {
            Ordering::Greater => Err(SanitizeError::IndexOutOfBounds),
            Ordering::Less => Err(SanitizeError::InvalidValue),
            Ordering::Equal => Ok(()),
        }?;

        // Signatures are verified against the message's addresses, so every
        // signer must be one of them.
        if num_signatures > self.message.account_keys.len() {
            return Err(SanitizeError::IndexOutOfBounds);
        }

        Ok(())
    }

    /// Verify the transaction and return a list of verification results:
    /// for each entry, whether it authorizes the address at its index for
    /// this message, by [`verify_typed_signature`].
    ///
    /// There is one result per required signer, false where the signer has
    /// no entry, and a false result more for each entry beyond them, so that
    /// a transaction with the wrong number of entries never comes back all
    /// true.
    ///
    /// [`verify_typed_signature`]: crate::verify_typed_signature
    pub fn verify_with_results(&self) -> Vec<bool> {
        let message_data = self.message_data();
        let signer_keys = self.signer_keys();
        let count = self
            .signatures
            .len()
            .max(usize::from(self.message.header.num_required_signatures));
        (0..count)
            .map(
                |index| match (self.signatures.get(index), signer_keys.get(index)) {
                    (Some(signature), Some(address)) => signature.verify(address, &message_data),
                    _ => false,
                },
            )
            .collect()
    }

    /// Whether every required signer's entry verifies, and there is at
    /// least one. It does not sanitize: call [`Self::sanitize`] too.
    pub fn verify(&self) -> bool {
        let results = self.verify_with_results();
        !results.is_empty() && results.iter().all(|verified| *verified)
    }

    /// The transaction's provisional identifier: see [`TransactionId`]. It
    /// is of the message alone, so it is the same before and after signing.
    pub fn id(&self) -> TransactionId {
        TransactionId::of_message(&self.message_data())
    }

    /// Returns true if transaction begins with an advance nonce instruction.
    pub fn uses_durable_nonce(&self) -> bool {
        let message = &self.message;
        message
            .instructions
            .get(NONCED_TX_MARKER_IX_INDEX)
            .filter(|instruction| {
                // Is system program
                matches!(
                    message.account_keys.get(usize::from(instruction.program_id_index)),
                    Some(program_id) if system_program::check_id(program_id)
                ) && is_advance_nonce_instruction_data(&instruction.data)
            })
            .is_some()
    }
}

/// `signer`'s entry for `message_data`, refused unless it is an entry
/// `address` could verify: of the signer's scheme, and for a scheme with a
/// public key, one that derives `address`.
fn sign_as(
    signer: &dyn TypedSigner,
    address: &Address,
    message_data: &[u8],
) -> Result<TypedSignature, SignerError> {
    let signature = signer.try_sign_typed_message(message_data)?;
    let fits = signature.scheme() == signer.scheme()
        && signature
            .typed_signer_address()
            .is_none_or(|derived| derived.as_ref() == Ok(address));
    if fits {
        Ok(signature)
    } else {
        Err(SignerError::KeypairPubkeyMismatch)
    }
}
