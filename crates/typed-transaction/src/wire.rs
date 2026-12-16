//! A v2 transaction as bytes: where its message ends and where each
//! signature entry and its fields are, read without copying them.
//!
//! This is for callers that hold a transaction as it is on the wire and fill
//! signatures into it in place. The message is scanned for its length only,
//! by this module's own few lines, not parsed into a [`Message`]: to check
//! the message's rules, deserialize it
//! ([`Transaction::deserialize`](crate::Transaction::deserialize), which
//! requires this scan and v1's parser to agree) and sanitize it.
//!
//! [`Message`]: crate::v2::Message

use core::ops::Range;

use solana_address::Address;
use solana_message::v1::{MessageError, TransactionConfigMask, FIXED_HEADER_SIZE};

use crate::signature::verify_typed_signature;
use crate::v2::{MAX_TRANSACTION_SIZE, V2_PREFIX};
use crate::{Error, SignatureScheme, TransactionId, TypedSignature};

/// Where one signature entry is in a transaction's bytes. Every range is in
/// bytes from the start of the transaction.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SignatureEntry {
    /// Where the entry begins: its scheme byte.
    pub offset: usize,
    /// The entry's scheme.
    pub scheme: SignatureScheme,
    /// The bytes the entry takes, scheme byte included.
    pub len: usize,
    /// The bump. Empty for Ed25519.
    pub bump: Range<usize>,
    /// The public key. Empty for Ed25519.
    pub public_key: Range<usize>,
    /// The signature.
    pub signature: Range<usize>,
}

impl SignatureEntry {
    /// The whole entry.
    pub fn range(&self) -> Range<usize> {
        self.offset..self.offset.saturating_add(self.len)
    }
}

/// The layout of a v2 transaction's bytes.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TransactionView<'a> {
    wire: &'a [u8],
    message_len: usize,
    num_addresses: usize,
    entries: Vec<SignatureEntry>,
}

/// The offset of `Addresses` in a transaction: after the version byte and
/// the fixed header.
const ADDRESSES_OFFSET: usize = 1 + FIXED_HEADER_SIZE;

/// The bytes of one instruction header: program index, account count, and
/// the data length as a little-endian `u16`.
const INSTRUCTION_HEADER_SIZE: usize = 4;

impl<'a> TransactionView<'a> {
    /// Reads the layout of `wire`, which must be a whole v2 transaction.
    ///
    /// Fails when `wire` is longer than 8,192 bytes, does not begin with
    /// `0x82`, has a configuration mask v1 refuses, names more signers than
    /// addresses, ends before its message does, has an entry of an unknown
    /// scheme, ends before its `num_required_signatures` entries do, or goes
    /// on after them.
    pub fn try_new(wire: &'a [u8]) -> Result<Self, Error> {
        if wire.len() > MAX_TRANSACTION_SIZE {
            return Err(Error::TransactionTooLarge(wire.len()));
        }
        Self::try_new_unbounded(wire)
    }

    /// As [`Self::try_new`], for a transaction of any length: one longer
    /// than 8,192 bytes is laid out too. No validator takes such a
    /// transaction. This is for a caller that shows one and says it is too
    /// large, and must not be what decides that a transaction can be sent.
    pub fn try_new_unbounded(wire: &'a [u8]) -> Result<Self, Error> {
        match wire.first() {
            Some(&V2_PREFIX) => {}
            other => return Err(Error::InvalidVersion(other.copied())),
        }
        let (message_len, num_required_signatures, num_addresses) = scan_message(wire)?;

        let mut entries = Vec::with_capacity(num_required_signatures);
        let mut offset = message_len;
        for index in 0..num_required_signatures {
            let scheme = match wire.get(offset) {
                Some(id) => SignatureScheme::try_from(*id)?,
                None => return Err(Error::SignaturesTruncated(index)),
            };
            let len = scheme.entry_len();
            let end = offset + len;
            if end > wire.len() {
                return Err(Error::SignaturesTruncated(index));
            }
            let bump = offset + 1..offset + 1 + scheme.bump_len();
            let public_key = bump.end..bump.end + scheme.public_key_len();
            let signature = public_key.end..end;
            entries.push(SignatureEntry {
                offset,
                scheme,
                len,
                bump,
                public_key,
                signature,
            });
            offset = end;
        }
        if offset != wire.len() {
            return Err(Error::TrailingBytes(wire.len() - offset));
        }
        Ok(Self {
            wire,
            message_len,
            num_addresses,
            entries,
        })
    }

    /// The transaction's bytes.
    pub fn wire(&self) -> &'a [u8] {
        self.wire
    }

    /// The length of the message: where the signatures begin.
    pub fn message_len(&self) -> usize {
        self.message_len
    }

    /// The message: the bytes every signature signs. They begin with `0x82`.
    pub fn message_data(&self) -> &'a [u8] {
        &self.wire[..self.message_len]
    }

    /// The entries, one per required signer, in the order of their signers'
    /// addresses.
    pub fn entries(&self) -> &[SignatureEntry] {
        &self.entries
    }

    /// The number of addresses in the message.
    pub fn num_addresses(&self) -> usize {
        self.num_addresses
    }

    /// The message's address at `index`: for an index below the number of
    /// entries, the signer of that entry.
    pub fn address(&self, index: usize) -> Option<Address> {
        if index >= self.num_addresses {
            return None;
        }
        let start = ADDRESSES_OFFSET + index * 32;
        let bytes: [u8; 32] = self.wire.get(start..start + 32)?.try_into().ok()?;
        Some(Address::from(bytes))
    }

    /// The index of the entry `address` signs, if it is a required signer.
    pub fn signer_index(&self, address: &Address) -> Option<usize> {
        (0..self.entries.len()).find(|index| self.address(*index).as_ref() == Some(address))
    }

    /// The bump of the entry at `index`. Empty for Ed25519.
    pub fn bump(&self, index: usize) -> Option<&'a [u8]> {
        Some(&self.wire[self.entries.get(index)?.bump.clone()])
    }

    /// The public key of the entry at `index`. Empty for Ed25519.
    pub fn public_key(&self, index: usize) -> Option<&'a [u8]> {
        Some(&self.wire[self.entries.get(index)?.public_key.clone()])
    }

    /// The signature of the entry at `index`.
    pub fn signature(&self, index: usize) -> Option<&'a [u8]> {
        Some(&self.wire[self.entries.get(index)?.signature.clone()])
    }

    /// Whether the entry at `index` has a signature: false while its
    /// signature bytes are all zero, and for an index with no entry.
    pub fn is_signed(&self, index: usize) -> bool {
        self.signature(index)
            .is_some_and(|signature| signature.iter().any(|byte| *byte != 0))
    }

    /// Whether the entry at `index` verifies for its signer, by
    /// [`verify_typed_signature`].
    pub fn verify_entry(&self, index: usize) -> bool {
        let (Some(entry), Some(address)) = (self.entries.get(index), self.address(index)) else {
            return false;
        };
        verify_typed_signature(
            entry.scheme,
            &self.wire[entry.bump.clone()],
            &self.wire[entry.public_key.clone()],
            &self.wire[entry.signature.clone()],
            &address,
            self.message_data(),
        )
    }

    /// The verification result of every entry, in order.
    pub fn verify_with_results(&self) -> Vec<bool> {
        (0..self.entries.len())
            .map(|index| self.verify_entry(index))
            .collect()
    }

    /// The transaction's provisional identifier: see [`TransactionId`].
    pub fn id(&self) -> TransactionId {
        TransactionId::of_message(self.message_data())
    }
}

/// The length of the message `wire` begins with, version byte included, its
/// `num_required_signatures` and its number of addresses.
///
/// The layout is SIMD-0385's: the fixed header, the addresses, the
/// configuration values the mask names, one header per instruction, then
/// each instruction's account indexes and data.
fn scan_message(wire: &[u8]) -> Result<(usize, usize, usize), Error> {
    let fixed = wire
        .get(1..ADDRESSES_OFFSET)
        .ok_or(Error::MessageTruncated)?;
    let num_required_signatures = usize::from(fixed[0]);
    let mask = TransactionConfigMask(u32::from_le_bytes([fixed[3], fixed[4], fixed[5], fixed[6]]));
    if mask.has_unknown_bits() || mask.has_invalid_priority_fee_bits() {
        return Err(Error::InvalidConfigMask);
    }
    let num_instructions = usize::from(fixed[FIXED_HEADER_SIZE - 2]);
    let num_addresses = usize::from(fixed[FIXED_HEADER_SIZE - 1]);
    if num_required_signatures > num_addresses {
        return Err(Error::Message(
            MessageError::NotEnoughAddressesForSignatures,
        ));
    }

    // Every term is bounded by a u8 or u16 count, so the sums cannot wrap.
    let headers_offset = ADDRESSES_OFFSET + num_addresses * 32 + mask.size_of_config();
    let headers_end = headers_offset + num_instructions * INSTRUCTION_HEADER_SIZE;
    let headers = wire
        .get(headers_offset..headers_end)
        .ok_or(Error::MessageTruncated)?;
    let (headers, _) = headers.as_chunks::<INSTRUCTION_HEADER_SIZE>();
    let payloads: usize = headers
        .iter()
        .map(|[_program, num_accounts, data_len_low, data_len_high]| {
            usize::from(*num_accounts)
                + usize::from(u16::from_le_bytes([*data_len_low, *data_len_high]))
        })
        .sum();
    let message_len = headers_end + payloads;
    if message_len > wire.len() {
        return Err(Error::MessageTruncated);
    }
    Ok((message_len, num_required_signatures, num_addresses))
}

/// Writes `signature` into `wire`, a whole v2 transaction, as the entry of
/// the signer `address`, in place. The transaction's length does not change.
///
/// The entry in `wire` must already be of the signature's scheme, and for a
/// scheme with a public key, hold the same bump and public key: they were
/// fixed when the unsigned transaction was written, and they must derive
/// `address`. Otherwise nothing is written and the error is
/// [`Error::SignerMismatch`]. Whether the signature
/// verifies is not checked: [`TransactionView::verify_entry`] does that.
pub fn write_signature(
    wire: &mut [u8],
    address: &Address,
    signature: &TypedSignature,
) -> Result<(), Error> {
    let entry = {
        let view = TransactionView::try_new(wire)?;
        let index = view
            .signer_index(address)
            .ok_or(Error::SignerNotFound(*address))?;
        view.entries()[index].clone()
    };
    let bump = signature.bump();
    if entry.scheme != signature.scheme()
        || wire[entry.bump.clone()] != *bump.as_slice()
        || wire[entry.public_key.clone()] != *signature.public_key()
        || signature
            .typed_signer_address()
            .is_some_and(|derived| derived.as_ref() != Ok(address))
    {
        return Err(Error::SignerMismatch(*address));
    }
    wire[entry.signature].copy_from_slice(signature.signature());
    Ok(())
}
