//! Reading a transaction wire in any Solana format: legacy, v0, v1 or v2.

use crate::chain::LandedTx;
use crate::error::DecodeError;
use crate::ids::{TxId, COMPUTE_BUDGET_PROGRAM_ID, SYSTEM_PROGRAM_ID};
use crate::keys::typed::TypedSigners;
use crate::tx::builder::{
    runtime_default_cu_limit, DEFAULT_CU_PER_INSTRUCTION, DEFAULT_LOADED_ACCOUNTS_DATA_SIZE,
    MAX_CU_LIMIT,
};
use solana_hash::Hash;
use solana_instruction::{AccountMeta, Instruction};
use solana_message::v1::{TransactionConfig, V1_PREFIX};

/// The most bytes of a legacy or v0 transaction: one network packet.
pub const PACKET_DATA_SIZE: usize = 1232;
use solana_message::v2::V2_PREFIX;
use solana_message::{MessageHeader, VersionedMessage};
use solana_pubkey::Pubkey;
use solana_signature::{Signature, SIGNATURE_BYTES};
use solana_transaction::versioned::VersionedTransaction;
use solana_typed_signature::{SignatureScheme, TypedSignature};
use std::collections::HashMap;
use std::ops::Range;

#[cfg(test)]
mod tests;

/// How a transaction was laid out on the wire.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TxFormat {
    Legacy,
    V0,
    V1,
    /// A v1 transaction with typed signatures (SIMD-0759): its version byte
    /// is `0x82`, and a signer may be a key of a scheme other than Ed25519.
    V2,
}

impl TxFormat {
    /// A v1 or v2 transaction: one whose limits and priority fee are in its
    /// header and whose accounts are all listed inline. It is what this app
    /// builds, and what it can rebuild: wrap for a wallet that has no key,
    /// carry an authorization in, fit to a simulation, move to a new
    /// blockhash. A v2 message is a v1 message behind another version byte,
    /// so all of that reads and writes both alike.
    pub fn is_v1_like(self) -> bool {
        matches!(self, Self::V1 | Self::V2)
    }

    /// The most bytes a transaction of this format may take on the wire,
    /// signatures included: a v2 transaction holds 8,192, a v1 one 4,096,
    /// and a legacy or v0 one what fits one network packet, 1,232.
    pub fn size_limit(self) -> usize {
        match self {
            Self::V2 => solana_message::v2::MAX_TRANSACTION_SIZE,
            Self::V1 => crate::limits::MAX_TRANSACTION_SIZE,
            Self::Legacy | Self::V0 => PACKET_DATA_SIZE,
        }
    }

    /// Whether a transaction of this format can be handed to another
    /// device, over QR or as text, and signed there: a v1 or a v2 one.
    /// Nothing carries a legacy or v0 transaction. A v2 one's typed
    /// signatures come back whole, as their entries
    /// (`Signed::TypedTransaction`).
    pub fn crosses_devices(self) -> bool {
        self.is_v1_like()
    }

    /// The format's name, as a site or a log names it.
    pub fn name(self) -> &'static str {
        match self {
            Self::Legacy => "legacy",
            Self::V0 => "v0",
            Self::V1 => "v1",
            Self::V2 => "v2",
        }
    }
}

/// Where one required signature is in a wire, and of which scheme.
///
/// In a legacy, v0 or v1 wire every slot is 64 bytes of Ed25519 signature.
/// In a v2 wire a slot is the signature of a typed entry, whose scheme fixes
/// its length, and the entry's bump and public key sit before it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SignatureSlot {
    pub scheme: SignatureScheme,
    /// Byte offset of the signature in the wire.
    pub offset: usize,
    /// The signature's length: 64 for Ed25519, 2,420 for ML-DSA-44.
    pub len: usize,
    /// Where the entry's bump is. Empty unless the wire is v2 and the scheme
    /// has one.
    pub bump: Range<usize>,
    /// Where the entry's public key is. Empty unless the wire is v2 and the
    /// scheme carries one.
    pub public_key: Range<usize>,
}

impl SignatureSlot {
    /// A 64-byte Ed25519 signature at `offset`, as every slot of a legacy,
    /// v0 or v1 wire is.
    fn ed25519(offset: usize) -> Self {
        Self {
            scheme: SignatureScheme::Ed25519,
            offset,
            len: SIGNATURE_BYTES,
            bump: offset..offset,
            public_key: offset..offset,
        }
    }

    /// Where the signature is.
    pub fn range(&self) -> Range<usize> {
        self.offset..self.offset.saturating_add(self.len)
    }

    /// Something is in the signature's place.
    fn filled(&self, wire: &[u8]) -> bool {
        wire.get(self.range())
            .is_some_and(|bytes| bytes.iter().any(|b| *b != 0))
    }

    /// Whether the slot holds a signature that authorizes `signer` for
    /// `message`: an Ed25519 signature that verifies under the signer's
    /// address, or an entry of another scheme whose bump and public key
    /// derive that address and whose signature verifies under that key.
    ///
    /// The check is the SDK's (`TypedSignature::verify`), the one a
    /// validator makes.
    fn valid(&self, wire: &[u8], signer: &Pubkey, message: &[u8]) -> bool {
        // The bump, public key and signature follow each other.
        let Some(data) = wire.get(self.bump.start..self.range().end) else {
            return false;
        };
        self.filled(wire)
            && TypedSignature::new(self.scheme, data)
                .is_ok_and(|entry| entry.verify(signer, message))
    }
}

/// What [`parse_wire`](parse_wire) reads without a network: enough to find
/// signature slots and the message bytes, and to list lookup tables.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct WireView {
    pub format: TxFormat,
    pub wire: Vec<u8>,
    /// Bytes the signatures cover.
    pub message: Vec<u8>,
    /// Byte offset of each required signature slot in [`wire`](Self::wire).
    pub signature_offsets: Vec<usize>,
    /// Each required signature slot in [`wire`](Self::wire), in the order of
    /// the signers: the offsets above, with each slot's scheme and length.
    /// In a v2 wire they are not all 64 bytes.
    pub slots: Vec<SignatureSlot>,
    pub static_keys: Vec<Pubkey>,
    pub num_required_signatures: usize,
    /// Address lookup tables named by a v0 message, in order.
    pub lookup_table_keys: Vec<Pubkey>,
}

impl WireView {
    /// The fee payer's signature, once it is valid: the id on chain of a
    /// legacy, v0 or v1 transaction. `None` for a v2 transaction, which is
    /// not named by a signature: see [`Self::id`].
    pub fn signature(&self) -> Option<Signature> {
        if self.format == TxFormat::V2 || !self.slot_valid(0) {
            return None;
        }
        self.ed25519_signature(0).map(Signature::from)
    }

    /// The transaction's id on chain, once its fee payer's signature is
    /// valid: that signature, or for a v2 transaction the hash of its
    /// message.
    pub fn id(&self) -> Option<TxId> {
        if !self.slot_valid(0) {
            return None;
        }
        match self.format {
            TxFormat::V2 => Some(TxId::of_v2_message(&self.message)),
            _ => self.signature().map(TxId::Signature),
        }
    }

    /// The hash of a v2 transaction's message, which names it on chain.
    /// It does not depend on any signature, so it is known before anyone
    /// has signed. `None` for a transaction named by a signature.
    pub fn message_hash(&self) -> Option<TxId> {
        (self.format == TxFormat::V2).then(|| TxId::of_v2_message(&self.message))
    }

    /// The scheme of slot `index`.
    pub fn slot_scheme(&self, index: usize) -> Option<SignatureScheme> {
        self.slots.get(index).map(|slot| slot.scheme)
    }

    /// The bytes in the signature's place of slot `index`, valid or not.
    pub fn slot_signature(&self, index: usize) -> Option<&[u8]> {
        self.wire.get(self.slots.get(index)?.range())
    }

    /// The 64 bytes in slot `index`, when it is an Ed25519 slot.
    pub fn ed25519_signature(&self, index: usize) -> Option<[u8; SIGNATURE_BYTES]> {
        let slot = self.slots.get(index)?;
        if slot.scheme != SignatureScheme::Ed25519 {
            return None;
        }
        self.wire.get(slot.range())?.try_into().ok()
    }

    /// The whole entry of slot `index` of a v2 wire, for a scheme other
    /// than Ed25519: the scheme byte, the bump, the public key and the
    /// signature, as another device takes it back
    /// (`Signed::TypedTransaction`). `None` for an Ed25519 slot, whose
    /// signature goes alone, and for any other wire.
    pub fn typed_entry(&self, index: usize) -> Option<Vec<u8>> {
        let slot = self.slots.get(index)?;
        if self.format != TxFormat::V2 || slot.scheme == SignatureScheme::Ed25519 {
            return None;
        }
        let start = slot.bump.start.checked_sub(1)?;
        let entry = self.wire.get(start..slot.range().end)?;
        (entry.first() == Some(&(slot.scheme as u8))).then(|| entry.to_vec())
    }

    /// Whether something is in the signature's place of slot `index`.
    pub fn slot_filled(&self, index: usize) -> bool {
        self.slots
            .get(index)
            .is_some_and(|slot| slot.filled(&self.wire))
    }

    /// Whether slot `index` holds a valid signature over the message.
    pub fn slot_valid(&self, index: usize) -> bool {
        let (Some(slot), Some(pubkey)) = (self.slots.get(index), self.static_keys.get(index))
        else {
            return false;
        };
        slot.valid(&self.wire, pubkey, &self.message)
    }

    pub fn valid_signatures(&self) -> usize {
        (0..self.num_required_signatures)
            .filter(|&index| self.slot_valid(index))
            .count()
    }

    /// The typed signers this wire holds, and whether a rebuild of it stays
    /// v2: see [`TypedSigners::of_wire`].
    pub fn typed_signers(&self) -> TypedSigners {
        TypedSigners::of_wire(&self.wire)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct DecodedAccount {
    pub pubkey: Pubkey,
    pub signer: bool,
    pub writable: bool,
    /// The lookup table this account was loaded from, when it was.
    pub lookup: Option<Pubkey>,
}

/// One instruction with its account indexes resolved. What it means is read
/// from the program's IDL, in `explain`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RawInstruction {
    pub program_id: Pubkey,
    pub accounts: Vec<Pubkey>,
    pub data: Vec<u8>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct DecodedSigner {
    pub pubkey: Pubkey,
    pub filled: bool,
    pub valid: bool,
}

/// Limits and priority fee. On v1 and v2 they come from the header. On legacy
/// and v0 they are read from ComputeBudget instructions.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct TxBudget {
    pub compute_unit_limit: Option<u32>,
    /// A total in lamports, on top of the base fee.
    pub priority_fee: Option<u64>,
    pub loaded_accounts_data_size_limit: Option<u32>,
    pub heap_size: Option<u32>,
}

impl TxBudget {
    /// The header that states this budget again, as it was.
    pub(crate) fn config(&self) -> TransactionConfig {
        let mut config = TransactionConfig::empty();
        if let Some(limit) = self.compute_unit_limit {
            config = config.with_compute_unit_limit(limit);
        }
        if let Some(limit) = self.loaded_accounts_data_size_limit {
            config = config.with_loaded_accounts_data_size_limit(limit);
        }
        self.carry_fee_and_heap(config)
    }

    /// The header of a transaction rebuilt around these instructions:
    /// `limit` compute units, at most [`MAX_CU_LIMIT`], and this priority fee
    /// and heap size. The loaded accounts limit is the default. The one
    /// stated was measured for the instructions alone, and what wraps them
    /// loads more programs and accounts. See `relay::fit_loaded_accounts`.
    pub(crate) fn rebuilt_config(&self, limit: u32) -> TransactionConfig {
        let config = TransactionConfig::empty()
            .with_compute_unit_limit(limit.min(MAX_CU_LIMIT))
            .with_loaded_accounts_data_size_limit(DEFAULT_LOADED_ACCOUNTS_DATA_SIZE);
        self.carry_fee_and_heap(config)
    }

    fn carry_fee_and_heap(&self, mut config: TransactionConfig) -> TransactionConfig {
        if let Some(fee) = self.priority_fee {
            config = config.with_priority_fee(fee);
        }
        if let Some(heap) = self.heap_size {
            config = config.with_heap_size(heap);
        }
        config
    }
}

/// What a cluster charges for each signature of a transaction.
pub const LAMPORTS_PER_SIGNATURE: u64 = 5_000;

/// Address lookup table account: 56-byte meta, then 32-byte addresses.
pub const LOOKUP_TABLE_META_SIZE: usize = 56;

/// Tables a v0 decode needs: table address to the addresses it holds.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct LookupTables {
    tables: HashMap<Pubkey, Vec<Pubkey>>,
}

impl LookupTables {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn insert(&mut self, table: Pubkey, addresses: Vec<Pubkey>) {
        self.tables.insert(table, addresses);
    }

    pub fn get(&self, table: &Pubkey) -> Option<&[Pubkey]> {
        self.tables.get(table).map(|v| v.as_slice())
    }

    pub fn is_empty(&self) -> bool {
        self.tables.is_empty()
    }

    pub fn len(&self) -> usize {
        self.tables.len()
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DecodedTx {
    pub wire: Vec<u8>,
    pub message: Vec<u8>,
    pub format: TxFormat,
    pub lifetime: Hash,
    pub uses_durable_nonce: bool,
    pub budget: TxBudget,
    pub accounts: Vec<DecodedAccount>,
    pub instructions: Vec<RawInstruction>,
    pub signers: Vec<DecodedSigner>,
}

impl DecodedTx {
    /// The account that pays the fee: the first signer.
    pub fn fee_payer(&self) -> Option<Pubkey> {
        self.signers.first().map(|slot| slot.pubkey)
    }

    /// The most this transaction costs its fee payer in fees: the base fee
    /// for each signature plus the priority fee.
    ///
    /// The signatures are the transaction's own and those its Ed25519,
    /// secp256k1 and secp256r1 precompile instructions check, which the
    /// chain charges for alike. Each such instruction says how many it
    /// checks in its first byte.
    pub fn fee_lamports(&self) -> u64 {
        let precompiled: u64 = self
            .instructions
            .iter()
            .filter(|ix| {
                ix.program_id == solana_sdk_ids::ed25519_program::ID
                    || ix.program_id == solana_sdk_ids::secp256k1_program::ID
                    || ix.program_id == solana_sdk_ids::secp256r1_program::ID
            })
            .map(|ix| u64::from(ix.data.first().copied().unwrap_or(0)))
            .sum();
        (self.signers.len() as u64)
            .saturating_add(precompiled)
            .saturating_mul(LAMPORTS_PER_SIGNATURE)
            .saturating_add(self.budget.priority_fee.unwrap_or(0))
    }

    /// The compute limit this transaction stated, or the default its
    /// instructions get.
    pub fn stated_cu_limit(&self) -> u32 {
        self.budget.compute_unit_limit.unwrap_or_else(|| {
            let count = u32::try_from(self.instructions.len().max(1)).unwrap_or(u32::MAX);
            DEFAULT_CU_PER_INSTRUCTION.saturating_mul(count)
        })
    }

    /// The transaction's id on chain, once its fee payer's signature is
    /// valid: that signature, or for a v2 transaction the hash of its
    /// message.
    pub fn id(&self) -> Option<TxId> {
        parse_wire(&self.wire).ok()?.id()
    }

    /// The hash of a v2 transaction's message, which names it on chain,
    /// known before anyone has signed. `None` for any other transaction.
    pub fn message_hash(&self) -> Option<TxId> {
        parse_wire(&self.wire).ok()?.message_hash()
    }

    /// The typed signers this transaction holds, and whether a rebuild of it
    /// stays v2: see [`TypedSigners::of_wire`]. Empty unless it is v2.
    pub fn typed_signers(&self) -> TypedSigners {
        TypedSigners::of_wire(&self.wire)
    }

    /// The scheme each signer signs with, in the signers' order: Ed25519
    /// for all of them unless the transaction is v2.
    pub fn signer_schemes(&self) -> Vec<SignatureScheme> {
        let typed = self.typed_signers();
        self.signers
            .iter()
            .map(|slot| {
                typed
                    .get(&slot.pubkey)
                    .map_or(SignatureScheme::Ed25519, |known| known.scheme())
            })
            .collect()
    }

    /// The most bytes a transaction of this format may take on the wire,
    /// signatures included: a v2 transaction holds 8,192, a v1 one 4,096, a
    /// legacy or v0 one what fits one network packet, 1,232.
    pub fn size_limit(&self) -> usize {
        self.format.size_limit()
    }

    /// It is larger than its format allows, so no node will take it.
    pub fn too_large(&self) -> bool {
        self.wire.len() > self.size_limit()
    }

    /// What to say of a transaction too large to be sent, and what can be
    /// done about it. `None` when it fits.
    pub fn too_large_note(&self, from_site: bool) -> Option<String> {
        if !self.too_large() {
            return None;
        }
        let size = crate::group_thousands(&self.wire.len().to_string());
        let limit = crate::group_thousands(&self.size_limit().to_string());
        let format = match self.format {
            TxFormat::Legacy => "a legacy transaction",
            TxFormat::V0 => "a v0 transaction",
            TxFormat::V1 => "a transaction",
            TxFormat::V2 => "a v2 transaction",
        };
        let fits_v1 =
            !self.format.is_v1_like() && self.wire.len() <= crate::limits::MAX_TRANSACTION_SIZE;
        let way = match (from_site, fits_v1) {
            (true, _) => "Ask the site for smaller transactions: no node will take this one.",
            (false, true) => "Edit on Build makes it a v1 transaction, which holds up to 4,096 bytes, or split its instructions over several transactions.",
            (false, false) => "Split its instructions over several transactions: Edit on Build, remove some, and send those in another.",
        };
        Some(format!(
            "Too large to be sent: {size} bytes, and {format} holds at most {limit}. {way}"
        ))
    }

    /// Every required signature is present and valid.
    pub fn fully_signed(&self) -> bool {
        self.signers.iter().all(|slot| slot.valid)
    }

    /// Each instruction with its accounts flagged the way the message flags them.
    pub fn native_instructions(&self) -> Vec<Instruction> {
        self.instructions
            .iter()
            .map(|raw| Instruction {
                program_id: raw.program_id,
                accounts: raw
                    .accounts
                    .iter()
                    .map(|pubkey| {
                        let known = self.accounts.iter().find(|a| a.pubkey == *pubkey);
                        AccountMeta {
                            pubkey: *pubkey,
                            is_signer: known.is_some_and(|a| a.signer),
                            is_writable: known.is_some_and(|a| a.writable),
                        }
                    })
                    .collect(),
                data: raw.data.clone(),
            })
            .collect()
    }
}

/// What [`read_wire`] finds: a [`WireView`], with the message it read and
/// without a copy of the wire.
struct ReadWire {
    /// The message. A v2 message is the SDK's `VersionedMessage::V2`, the v1
    /// message it is behind its version byte.
    versioned: VersionedMessage,
    format: TxFormat,
    message: Vec<u8>,
    slots: Vec<SignatureSlot>,
    static_keys: Vec<Pubkey>,
    num_required_signatures: usize,
    lookup_table_keys: Vec<Pubkey>,
}

/// Read signature slots and the message from any format, without lookup tables.
pub fn parse_wire(wire: &[u8]) -> Result<WireView, DecodeError> {
    let read = read_wire(wire)?;
    Ok(WireView {
        format: read.format,
        wire: wire.to_vec(),
        message: read.message,
        signature_offsets: read.slots.iter().map(|slot| slot.offset).collect(),
        slots: read.slots,
        static_keys: read.static_keys,
        num_required_signatures: read.num_required_signatures,
        lookup_table_keys: read.lookup_table_keys,
    })
}

fn read_wire(wire: &[u8]) -> Result<ReadWire, DecodeError> {
    if wire.is_empty() {
        return Err(DecodeError::Truncated);
    }
    if wire.first() == Some(&V2_PREFIX) {
        return read_v2_wire(wire);
    }
    let tx: VersionedTransaction =
        wincode::deserialize(wire).map_err(|_| DecodeError::Truncated)?;
    let format = match &tx.message {
        VersionedMessage::Legacy(_) => TxFormat::Legacy,
        VersionedMessage::V0(_) => TxFormat::V0,
        VersionedMessage::V1(_) => TxFormat::V1,
        // `read_v2_wire` reads those: their first byte is `0x82`.
        VersionedMessage::V2(_) => return Err(DecodeError::Truncated),
    };
    let message = tx.message.serialize();
    let nsig = usize::from(tx.message.header().num_required_signatures);
    if tx.signatures.len() != nsig {
        return Err(DecodeError::Truncated);
    }
    let static_keys: Vec<Pubkey> = tx
        .message
        .static_account_keys()
        .iter()
        .map(|key| Pubkey::new_from_array(key.to_bytes()))
        .collect();
    if nsig > static_keys.len() {
        return Err(DecodeError::Truncated);
    }
    let lookup_table_keys = tx
        .message
        .address_table_lookups()
        .unwrap_or(&[])
        .iter()
        .map(|lookup| Pubkey::new_from_array(lookup.account_key.to_bytes()))
        .collect();

    let signature_offsets: Vec<usize> = match format {
        TxFormat::V2 => return Err(DecodeError::Truncated),
        TxFormat::V1 => {
            if !wire.starts_with(&message) {
                return Err(DecodeError::Truncated);
            }
            let sig_start = message.len();
            if wire.len() != sig_start + nsig * SIGNATURE_BYTES {
                return Err(DecodeError::Truncated);
            }
            (0..nsig).map(|i| sig_start + i * SIGNATURE_BYTES).collect()
        }
        TxFormat::Legacy | TxFormat::V0 => {
            let prefix = short_u16_len(nsig);
            let sig_start = prefix;
            let message_start = prefix + nsig * SIGNATURE_BYTES;
            if wire.len() != message_start + message.len()
                || &wire[message_start..] != message.as_slice()
            {
                return Err(DecodeError::Truncated);
            }
            (0..nsig).map(|i| sig_start + i * SIGNATURE_BYTES).collect()
        }
    };

    Ok(ReadWire {
        versioned: tx.message,
        format,
        message,
        slots: signature_offsets
            .into_iter()
            .map(SignatureSlot::ed25519)
            .collect(),
        static_keys,
        num_required_signatures: nsig,
        lookup_table_keys,
    })
}

/// Reads a v2 wire (SIMD-0759): a v1 message behind the version byte `0x82`,
/// then one typed entry per required signer, by the SDK's reader. One longer
/// than a v2 transaction may be is read too, as a v1 wire is, so that it can
/// be shown and said to be too large.
fn read_v2_wire(wire: &[u8]) -> Result<ReadWire, DecodeError> {
    let read = crate::typed_tx::read_v2(wire).map_err(|err| match err {
        crate::typed_tx::V2WireError::NotCanonical => DecodeError::Truncated,
        err => DecodeError::Message(format!("v2 transaction: {err}")),
    })?;
    let message = read.transaction.message;
    let nsig = usize::from(message.header().num_required_signatures);
    let static_keys = message.static_account_keys().to_vec();
    if nsig > static_keys.len() || read.entries.len() != nsig {
        return Err(DecodeError::Truncated);
    }
    let slots = read
        .entries
        .iter()
        .map(|entry| SignatureSlot {
            scheme: entry.scheme,
            offset: entry.signature.start,
            len: entry.signature.len(),
            bump: entry.bump.clone(),
            public_key: entry.public_key.clone(),
        })
        .collect();
    Ok(ReadWire {
        message: read.message,
        versioned: message,
        format: TxFormat::V2,
        slots,
        static_keys,
        num_required_signatures: nsig,
        lookup_table_keys: Vec::new(),
    })
}

/// Lookup table addresses a v0 wire names. Empty for legacy, v1 and v2.
pub fn lookup_tables_needed(wire: &[u8]) -> Result<Vec<Pubkey>, DecodeError> {
    Ok(parse_wire(wire)?.lookup_table_keys)
}

/// Addresses stored in an address lookup table account. A deactivated table
/// still resolves until it is closed, so this does not refuse one.
pub fn parse_lookup_table_addresses(data: &[u8]) -> Result<Vec<Pubkey>, DecodeError> {
    if data.len() < LOOKUP_TABLE_META_SIZE {
        return Err(DecodeError::Message(
            "Address lookup table account is too short.".into(),
        ));
    }
    let raw = &data[LOOKUP_TABLE_META_SIZE..];
    let (addresses, rest) = raw.as_chunks::<32>();
    if !rest.is_empty() {
        return Err(DecodeError::Message(
            "Address lookup table account data is truncated.".into(),
        ));
    }
    Ok(addresses
        .iter()
        .map(|bytes| Pubkey::new_from_array(*bytes))
        .collect())
}

/// Decode any format. Legacy, v1 and v2 need no tables. V0 needs every table
/// it names in `tables`.
pub fn decode_transaction(wire: &[u8], tables: &LookupTables) -> Result<DecodedTx, DecodeError> {
    let view = read_wire(wire)?;

    let signers = view
        .slots
        .iter()
        .zip(&view.static_keys)
        .map(|(slot, pubkey)| DecodedSigner {
            pubkey: *pubkey,
            filled: slot.filled(wire),
            valid: slot.valid(wire, pubkey, &view.message),
        })
        .collect::<Vec<_>>();
    if signers.len() != view.num_required_signatures {
        return Err(DecodeError::Truncated);
    }

    let (accounts, instructions, lifetime, budget) = match &view.versioned {
        VersionedMessage::V1(message) | VersionedMessage::V2(message) => {
            let accounts = view
                .static_keys
                .iter()
                .enumerate()
                .map(|(i, pk)| DecodedAccount {
                    pubkey: *pk,
                    signer: i < view.num_required_signatures,
                    writable: is_writable(message.header, i, view.static_keys.len()),
                    lookup: None,
                })
                .collect();
            let mut instructions = Vec::with_capacity(message.instructions.len());
            for ix in &message.instructions {
                instructions.push(decode_instruction(
                    &view.static_keys,
                    ix.program_id_index,
                    &ix.accounts,
                    &ix.data,
                )?);
            }
            (
                accounts,
                instructions,
                message.lifetime_specifier,
                TxBudget {
                    compute_unit_limit: message.config.compute_unit_limit,
                    priority_fee: message.config.priority_fee,
                    loaded_accounts_data_size_limit: message.config.loaded_accounts_data_size_limit,
                    heap_size: message.config.heap_size,
                },
            )
        }
        VersionedMessage::Legacy(message) => {
            let accounts = view
                .static_keys
                .iter()
                .enumerate()
                .map(|(i, pk)| DecodedAccount {
                    pubkey: *pk,
                    signer: i < view.num_required_signatures,
                    writable: is_writable(message.header, i, view.static_keys.len()),
                    lookup: None,
                })
                .collect::<Vec<_>>();
            let mut instructions = Vec::with_capacity(message.instructions.len());
            for ix in &message.instructions {
                instructions.push(decode_instruction(
                    &view.static_keys,
                    ix.program_id_index,
                    &ix.accounts,
                    &ix.data,
                )?);
            }
            let budget = budget_from_compute_budget(&instructions);
            (accounts, instructions, message.recent_blockhash, budget)
        }
        VersionedMessage::V0(message) => {
            let loaded = load_v0_accounts(message, tables)?;
            let all_keys: Vec<Pubkey> = loaded.iter().map(|a| a.pubkey).collect();
            let mut instructions = Vec::with_capacity(message.instructions.len());
            for ix in &message.instructions {
                instructions.push(decode_instruction(
                    &all_keys,
                    ix.program_id_index,
                    &ix.accounts,
                    &ix.data,
                )?);
            }
            let budget = budget_from_compute_budget(&instructions);
            (loaded, instructions, message.recent_blockhash, budget)
        }
    };

    let uses_durable_nonce = instructions.first().is_some_and(is_advance_nonce);

    Ok(DecodedTx {
        wire: wire.to_vec(),
        message: view.message,
        format: view.format,
        lifetime,
        uses_durable_nonce,
        budget,
        accounts,
        instructions,
        signers,
    })
}

/// A transaction that landed, read with the addresses its lookup tables
/// loaded then, so no table has to be fetched, and one closed since reads too.
pub fn decode_landed(landed: &LandedTx) -> Result<DecodedTx, DecodeError> {
    let tables = tables_from_loaded(
        &landed.wire,
        &landed.loaded_writable,
        &landed.loaded_readonly,
    )?;
    decode_transaction(&landed.wire, &tables)
}

/// The lookup tables of a v0 `wire`, as far as `writable` and `readonly`, the
/// addresses a node says they loaded, tell them. Each table holds the addresses
/// at the indexes the message names, and the default address in between.
pub fn tables_from_loaded(
    wire: &[u8],
    writable: &[Pubkey],
    readonly: &[Pubkey],
) -> Result<LookupTables, DecodeError> {
    let read = read_wire(wire)?;
    let mut tables = LookupTables::new();
    let VersionedMessage::V0(message) = &read.versioned else {
        return Ok(tables);
    };
    let mut filled: HashMap<Pubkey, Vec<Pubkey>> = HashMap::new();
    for (is_writable, loaded) in [(true, writable), (false, readonly)] {
        let mut loaded = loaded.iter();
        for lookup in &message.address_table_lookups {
            let table = Pubkey::new_from_array(lookup.account_key.to_bytes());
            let indexes = if is_writable {
                &lookup.writable_indexes
            } else {
                &lookup.readonly_indexes
            };
            let addresses = filled.entry(table).or_default();
            for &index in indexes {
                let address = loaded
                    .next()
                    .ok_or(DecodeError::MissingLookupTable(table))?;
                let at = usize::from(index);
                if addresses.len() <= at {
                    addresses.resize(at + 1, Pubkey::default());
                }
                addresses[at] = *address;
            }
        }
    }
    for (table, addresses) in filled {
        tables.insert(table, addresses);
    }
    Ok(tables)
}

/// Strict v1 decode, for what reads a transaction to rebuild or wrap it as
/// a v1 one: a v2 wire is refused with [`DecodeError::V2NotCarried`]. What
/// crosses devices, a v2 transaction among them, is read with
/// [`decode_v1_like_transaction`].
pub fn decode_v1_transaction(wire: &[u8]) -> Result<DecodedTx, DecodeError> {
    match wire.first().copied() {
        Some(V1_PREFIX) => {}
        Some(V2_PREFIX) => return Err(DecodeError::V2NotCarried),
        _ => return Err(DecodeError::NotV1),
    }
    let tx = decode_transaction(wire, &LookupTables::new())?;
    if tx.format != TxFormat::V1 {
        return Err(DecodeError::NotV1);
    }
    Ok(tx)
}

/// Decode a transaction this app builds or can rebuild: a v1 one, or a v2
/// one, which is a v1 transaction with typed signatures
/// ([`TxFormat::is_v1_like`]). Legacy and v0 wires are refused, as
/// [`decode_v1_transaction`] refuses them.
pub fn decode_v1_like_transaction(wire: &[u8]) -> Result<DecodedTx, DecodeError> {
    if !matches!(wire.first().copied(), Some(V1_PREFIX | V2_PREFIX)) {
        return Err(DecodeError::NotV1);
    }
    let tx = decode_transaction(wire, &LookupTables::new())?;
    if !tx.format.is_v1_like() {
        return Err(DecodeError::NotV1);
    }
    Ok(tx)
}

fn load_v0_accounts(
    message: &solana_message::v0::Message,
    tables: &LookupTables,
) -> Result<Vec<DecodedAccount>, DecodeError> {
    let nsig = usize::from(message.header.num_required_signatures);
    let static_keys: Vec<Pubkey> = message
        .account_keys
        .iter()
        .map(|key| Pubkey::new_from_array(key.to_bytes()))
        .collect();
    let mut accounts: Vec<DecodedAccount> = static_keys
        .iter()
        .enumerate()
        .map(|(i, pk)| DecodedAccount {
            pubkey: *pk,
            signer: i < nsig,
            writable: is_writable(message.header, i, static_keys.len()),
            lookup: None,
        })
        .collect();

    // The runtime lists every table's writable accounts before any table's
    // readonly ones, and instruction indexes count in that order.
    for writable in [true, false] {
        for lookup in &message.address_table_lookups {
            let table = Pubkey::new_from_array(lookup.account_key.to_bytes());
            let addresses = tables
                .get(&table)
                .ok_or(DecodeError::MissingLookupTable(table))?;
            let indexes = if writable {
                &lookup.writable_indexes
            } else {
                &lookup.readonly_indexes
            };
            push_loaded(&mut accounts, table, addresses, indexes, writable)?;
        }
    }
    Ok(accounts)
}

fn push_loaded(
    accounts: &mut Vec<DecodedAccount>,
    table: Pubkey,
    addresses: &[Pubkey],
    indexes: &[u8],
    writable: bool,
) -> Result<(), DecodeError> {
    for &index in indexes {
        let pubkey = *addresses
            .get(usize::from(index))
            .ok_or(DecodeError::LookupIndexOutOfRange)?;
        accounts.push(DecodedAccount {
            pubkey,
            signer: false,
            writable,
            lookup: Some(table),
        });
    }
    Ok(())
}

fn decode_instruction(
    keys: &[Pubkey],
    program_id_index: u8,
    accounts: &[u8],
    data: &[u8],
) -> Result<RawInstruction, DecodeError> {
    let key = |index: u8| {
        keys.get(usize::from(index))
            .copied()
            .ok_or(DecodeError::BadAccountIndex)
    };
    Ok(RawInstruction {
        program_id: key(program_id_index)?,
        accounts: accounts
            .iter()
            .map(|index| key(*index))
            .collect::<Result<_, _>>()?,
        data: data.to_vec(),
    })
}

/// What the ComputeBudget instructions of a legacy or v0 message set.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct ComputeBudgetValues {
    pub heap_size: Option<u32>,
    pub unit_limit: Option<u32>,
    pub unit_price_micro_lamports: Option<u64>,
    pub loaded_accounts_data_size: Option<u32>,
}

pub(crate) fn compute_budget_values(instructions: &[RawInstruction]) -> ComputeBudgetValues {
    let mut values = ComputeBudgetValues::default();
    let le_u32 = |data: &[u8]| {
        data.get(1..5)
            .map(|b| u32::from_le_bytes(b.try_into().unwrap()))
    };
    let le_u64 = |data: &[u8]| {
        data.get(1..9)
            .map(|b| u64::from_le_bytes(b.try_into().unwrap()))
    };
    for ix in instructions {
        if ix.program_id != COMPUTE_BUDGET_PROGRAM_ID {
            continue;
        }
        match ix.data.first() {
            Some(1) => values.heap_size = le_u32(&ix.data).or(values.heap_size),
            Some(2) => values.unit_limit = le_u32(&ix.data).or(values.unit_limit),
            Some(3) => {
                values.unit_price_micro_lamports =
                    le_u64(&ix.data).or(values.unit_price_micro_lamports)
            }
            Some(4) => {
                values.loaded_accounts_data_size =
                    le_u32(&ix.data).or(values.loaded_accounts_data_size)
            }
            _ => {}
        }
    }
    values
}

/// Read budget fields from ComputeBudget instructions in older formats.
fn budget_from_compute_budget(instructions: &[RawInstruction]) -> TxBudget {
    let ComputeBudgetValues {
        heap_size: heap,
        unit_limit: limit,
        unit_price_micro_lamports: price_micro,
        loaded_accounts_data_size: loaded,
    } = compute_budget_values(instructions);
    let priority_fee = price_micro.filter(|p| *p > 0).map(|price| {
        let units = limit.map_or_else(
            || runtime_default_cu_limit(instructions.iter().map(|ix| &ix.program_id)),
            |limit| limit.min(MAX_CU_LIMIT),
        );
        let fee = (u128::from(price) * u128::from(units)).div_ceil(1_000_000);
        u64::try_from(fee).unwrap_or(u64::MAX)
    });
    TxBudget {
        compute_unit_limit: limit,
        priority_fee,
        loaded_accounts_data_size_limit: loaded,
        heap_size: heap,
    }
}

/// The System program's `AdvanceNonceAccount`: enum tag 4 as a little-endian u32.
const ADVANCE_NONCE_TAG: [u8; 4] = [4, 0, 0, 0];

fn is_advance_nonce(instruction: &RawInstruction) -> bool {
    instruction.program_id == SYSTEM_PROGRAM_ID
        && instruction.data.starts_with(&ADVANCE_NONCE_TAG)
        && !instruction.accounts.is_empty()
}

fn is_writable(header: MessageHeader, index: usize, nkeys: usize) -> bool {
    let nsig = usize::from(header.num_required_signatures);
    let n_ro_signed = usize::from(header.num_readonly_signed_accounts);
    let n_ro_unsigned = usize::from(header.num_readonly_unsigned_accounts);
    if index >= nkeys {
        return false;
    }
    if index < nsig {
        index < nsig.saturating_sub(n_ro_signed)
    } else {
        index < nkeys.saturating_sub(n_ro_unsigned)
    }
}

fn short_u16_len(n: usize) -> usize {
    match n {
        0..=0x7f => 1,
        0x80..=0x3fff => 2,
        _ => 3,
    }
}
