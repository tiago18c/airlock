//! The typed objects a transfer carries: a transaction, a signature, a
//! context note, a public key, the keys of wallets, a key rotation, the
//! state of an account, the keys of an account at one sub-account, or which
//! signature moved an account to the key it holds.

use super::*;
use wincode::config::{Config, Configuration};
use wincode::len::UseIntLen;
use wincode::{SchemaRead, SchemaWrite};

/// The wincode settings of a payload: one byte per enum tag, two bytes per
/// length, little-endian integers. Nothing in a payload is longer than
/// [`MAX_PAYLOAD`], which two bytes can state.
fn config() -> impl Config {
    Configuration::default()
        .with_length_encoding::<UseIntLen<u16>>()
        .with_tag_encoding::<u8>()
        .with_preallocation_size_limit::<MAX_PAYLOAD>()
}

/// The most objects one payload carries: enough for a transaction, its note
/// and a signature for each of its signers and authorizations.
pub const MAX_OBJECTS: usize = 64;
/// The most Vector rotation nonces one key rotation is signed at.
pub const MAX_ROTATION_NONCES: usize = 8;
/// The most wallet keys in one object.
pub const MAX_WALLET_KEYS: usize = 32;
/// The longest wallet key label, in bytes.
pub const MAX_KEY_LABEL: usize = 64;
/// The most IDL pins in one context note.
pub const MAX_PINS: usize = 64;
/// The most Vector authorizations in one context note.
pub const MAX_AUTHORIZATIONS: usize = 16;
/// The most accounts in one context note.
pub const MAX_ACCOUNTS: usize = 32;

/// Kind 2. A signature, and what it signs.
#[derive(Debug, Clone, PartialEq, Eq, SchemaWrite, SchemaRead)]
pub enum Signed {
    /// `pubkey` signed the transaction.
    #[wincode(tag = 0)]
    Transaction {
        pubkey: [u8; PUBKEY_BYTES],
        signature: [u8; SIGNATURE_BYTES],
    },
    /// `authority` signed an authorization message the transaction carries.
    #[wincode(tag = 1)]
    Authorization {
        authority: [u8; PUBKEY_BYTES],
        signature: [u8; SIGNATURE_BYTES],
    },
    /// The key that controls `account` signed for it, against `nonce`. The
    /// signature is as long as the account's scheme makes it.
    #[wincode(tag = 2)]
    AccountAuthorization {
        account: [u8; PUBKEY_BYTES],
        nonce: [u8; 32],
        signature: Vec<u8>,
    },
    /// A key of a scheme other than Ed25519 signed a v2 transaction
    /// (SIMD-0759): `entry` is its signature entry, whole, as the
    /// transaction holds it: the scheme byte, then the bump, the public key
    /// and the signature. The signer's address is not stated: the receiver
    /// derives it from the bump and public key. An Ed25519 signer of a v2
    /// transaction sends [`Signed::Transaction`], as it does for v1.
    ///
    /// A build from before this kind refuses the whole payload that holds
    /// one, as it does any tag it does not know.
    #[wincode(tag = 3)]
    TypedTransaction { entry: Vec<u8> },
}

#[derive(Debug, Clone, PartialEq, Eq, SchemaWrite, SchemaRead)]
pub struct ContextPin {
    pub program_id: [u8; PUBKEY_BYTES],
    pub idl_sha256: [u8; 32],
}

/// What a device needs, beyond the transaction, to sign for an account that
/// authorizes with a key of its own. Every signer of the transaction signs
/// one message that takes in every signer's nonce, so a note carries one of
/// these for each of them. The account's scheme is in the transaction: the
/// program that checks its signature.
#[derive(Debug, Clone, PartialEq, Eq, SchemaWrite, SchemaRead)]
pub struct ContextAuthorization {
    pub account: [u8; PUBKEY_BYTES],
    /// What the account's next signature has to be made over: its nonce.
    pub nonce: [u8; 32],
    /// The lowest leaf the chain still accepts, for a key that signs once
    /// per leaf. Zero otherwise.
    pub leaf_floor: u32,
}

#[derive(Debug, Clone, PartialEq, Eq, SchemaWrite, SchemaRead)]
pub struct ContextAccount {
    pub pubkey: [u8; PUBKEY_BYTES],
    pub data: Vec<u8>,
}

/// Kind 3. Matched to `sha256` of the versioned message already on screen.
///
/// A note carries a checksum per program id, what a device needs to sign
/// each account's authorization, and account bytes. It never carries IDL
/// bytes.
#[derive(Debug, Clone, PartialEq, Eq, SchemaWrite, SchemaRead)]
pub struct TxContext {
    pub message_sha256: [u8; 32],
    pub pins: Vec<ContextPin>,
    pub authorizations: Vec<ContextAuthorization>,
    pub accounts: Vec<ContextAccount>,
}

impl TxContext {
    /// A note with one pin per program id and no accounts. Pins and
    /// authorizations are never dropped: a device cannot sign without its
    /// authorization, and a note that left one out would not say so. More
    /// than a note holds is refused.
    pub fn new(
        message_sha256: [u8; 32],
        pins: &[ContextPin],
        authorizations: &[ContextAuthorization],
    ) -> Result<Self, ProtocolError> {
        let mut unique: Vec<ContextPin> = Vec::new();
        for pin in pins {
            if !unique.iter().any(|kept| kept.program_id == pin.program_id) {
                unique.push(pin.clone());
            }
        }
        let context = Self {
            message_sha256,
            pins: unique,
            authorizations: authorizations.to_vec(),
            accounts: Vec::new(),
        };
        context.check()?;
        Ok(context)
    }

    fn check(&self) -> Result<(), ProtocolError> {
        at_most(self.pins.len(), MAX_PINS)?;
        at_most(self.authorizations.len(), MAX_AUTHORIZATIONS)?;
        at_most(self.accounts.len(), MAX_ACCOUNTS)?;
        self.accounts
            .iter()
            .try_for_each(|account| bytes(&account.data, true))
    }
}

/// A typed object of a payload.
///
/// On the wire, a tag byte names the kind and the fields follow in order.
/// Arrays are written as they are, and every other run of bytes or entries
/// behind a length (u16 LE).
#[derive(Debug, Clone, PartialEq, Eq, SchemaWrite, SchemaRead)]
pub enum QrObject {
    /// Kind 1. A Solana v1 wire (`0x81` …) of at most
    /// [`MAX_TRANSACTION_SIZE`] bytes, or a v2 wire (`0x82` …) of at most
    /// [`MAX_V2_TRANSACTION_SIZE`], with every signature it has so far.
    ///
    /// A build from before v2 refuses the whole payload that holds a v2
    /// wire: the version byte or the length breaks its check.
    #[wincode(tag = 1)]
    Transaction(Vec<u8>),
    #[wincode(tag = 2)]
    Signature(Signed),
    #[wincode(tag = 3)]
    Context(TxContext),
    /// Kind 4. A key another device holds, under the program that checks
    /// its signatures (its scheme's verifier).
    #[wincode(tag = 4)]
    PublicKey {
        verifier: [u8; PUBKEY_BYTES],
        key: Vec<u8>,
    },
    /// Kind 5. Wallets whose keys another device holds, for this one to
    /// add without them.
    #[wincode(tag = 5)]
    WalletKeys(Vec<WalletKey>),
    /// Kind 6. An account moved to its next key, by the device that holds
    /// the key, for another device to send.
    #[wincode(tag = 6)]
    KeyRotation(KeyRotation),
    /// Kind 7. What the chain says of an account, read by another device.
    #[wincode(tag = 7)]
    AccountState(AccountState),
    /// Kind 8. The public keys of one account at one sub-account number,
    /// with what names the account, for another device to group them as
    /// this one does.
    #[wincode(tag = 8)]
    SeedKeys(SeedKeys),
    /// Kind 9. Which signature moved an account to the key it holds, read
    /// by another device, beside the account's state (kind 7).
    #[wincode(tag = 9)]
    MoveProof(MoveProof),
}

/// Kind 9. The account moved to the key it holds by a transaction whose
/// signature for it hashes to `signature_sha256`, and was at `nonce` when
/// read: the device that holds the key tells from it whether that move was
/// its own signature or another copy's.
///
/// A device that never sends it, such as one from before it existed, still
/// sends kind 7 alone, and a reader that knows only kind 7 still reads that.
#[derive(Debug, Clone, PartialEq, Eq, SchemaWrite, SchemaRead)]
pub struct MoveProof {
    pub account: [u8; PUBKEY_BYTES],
    /// The account's nonce when it was read, as its state says.
    pub nonce: [u8; 32],
    /// The SHA-256 of the signature the account's `Verify` held in the
    /// transaction that moved it to the key it holds.
    pub signature_sha256: [u8; 32],
}

/// Kind 8. The public keys of the account named by `mark` at sub-account
/// `sub`. The keys are as a wallet keys object carries them.
#[derive(Debug, Clone, PartialEq, Eq, SchemaWrite, SchemaRead)]
pub struct SeedKeys {
    /// What the other device calls the account, at most [`MAX_KEY_LABEL`]
    /// bytes.
    pub label: String,
    /// What names the account. It is public: it is made from the account's
    /// seed and gives nothing of it away.
    pub mark: [u8; 16],
    /// The sub-account number; 0 is the account itself.
    pub sub: u32,
    pub keys: Vec<WalletKey>,
}

/// Kind 7. Where an account is: what its next signature is made over, the
/// lowest leaf it accepts, and the key it holds.
#[derive(Debug, Clone, PartialEq, Eq, SchemaWrite, SchemaRead)]
pub struct AccountState {
    pub account: [u8; PUBKEY_BYTES],
    /// The program that checks the account's signatures.
    pub verifier: [u8; PUBKEY_BYTES],
    pub nonce: [u8; 32],
    pub leaf_floor: u32,
    pub key: Vec<u8>,
}

/// Kind 6. The key of `account` signs its move to `next_key`. The device
/// that signs it cannot read the chain, so it signs once for each nonce the
/// account may be at, and the device that sends it picks the one the
/// account holds.
#[derive(Debug, Clone, PartialEq, Eq, SchemaWrite, SchemaRead)]
pub struct KeyRotation {
    pub account: [u8; PUBKEY_BYTES],
    /// The program that checks the account's signatures.
    pub verifier: [u8; PUBKEY_BYTES],
    pub next_key: Vec<u8>,
    pub signed: Vec<RotationSignature>,
}

/// One signature of a [`KeyRotation`], made at `nonce`.
#[derive(Debug, Clone, PartialEq, Eq, SchemaWrite, SchemaRead)]
pub struct RotationSignature {
    pub nonce: [u8; 32],
    pub signature: Vec<u8>,
}

/// What a shared wallet key stands for.
#[derive(Debug, Clone, Copy, PartialEq, Eq, SchemaWrite, SchemaRead)]
pub enum KeyRole {
    /// The address of a key: the key is the address.
    #[wincode(tag = 0)]
    Address,
    /// A Vector account, made from this key under the scheme whose
    /// signatures `verifier` checks.
    #[wincode(tag = 1)]
    Vector { verifier: [u8; PUBKEY_BYTES] },
    /// An Ed25519 programmatic signer: the key is its authority's address.
    #[wincode(tag = 2)]
    Programmatic,
    /// A Squads multisig: the key is its multisig account, or its settings
    /// account for a smart account. `program` is 0 for Squads v4 and 1 for
    /// a smart account, and `vault` the number of the vault it spends from.
    #[wincode(tag = 3)]
    Squads { program: u8, vault: u8 },
    /// A public key of the scheme whose signatures `verifier` checks, with
    /// no wallet of it: a key of one number of an account, which only
    /// travels in a [`SeedKeys`]. The key is not an address.
    #[wincode(tag = 4)]
    Key { verifier: [u8; PUBKEY_BYTES] },
}

impl KeyRole {
    /// The key is an address, 32 bytes long.
    pub fn is_address(&self) -> bool {
        match self {
            KeyRole::Address | KeyRole::Programmatic | KeyRole::Squads { .. } => true,
            KeyRole::Vector { .. } | KeyRole::Key { .. } => false,
        }
    }
}

/// One wallet of a wallet keys object.
#[derive(Debug, Clone, PartialEq, Eq, SchemaWrite, SchemaRead)]
pub struct WalletKey {
    pub role: KeyRole,
    /// What the other device calls it, at most [`MAX_KEY_LABEL`] bytes.
    pub label: String,
    pub key: Vec<u8>,
}

impl QrObject {
    /// Every limit the layout itself does not enforce.
    fn check(&self) -> Result<(), ProtocolError> {
        match self {
            QrObject::Transaction(wire) => {
                let limit = match wire.first().copied() {
                    Some(V1_PREFIX) => MAX_TRANSACTION_SIZE,
                    Some(V2_PREFIX) => MAX_V2_TRANSACTION_SIZE,
                    _ => return Err(ProtocolError::BadObject),
                };
                at_most(wire.len(), limit)
            }
            QrObject::Signature(Signed::AccountAuthorization { signature, .. }) => {
                bytes(signature, false)
            }
            // A scheme byte and more, and no longer than the transaction it
            // is an entry of. What the bytes are is the receiver's to read.
            QrObject::Signature(Signed::TypedTransaction { entry }) => {
                if entry.len() < 2 {
                    return Err(ProtocolError::BadObject);
                }
                at_most(entry.len(), MAX_V2_TRANSACTION_SIZE)
            }
            QrObject::Signature(_) => Ok(()),
            QrObject::Context(context) => context.check(),
            QrObject::PublicKey { key, .. } => bytes(key, false),
            QrObject::WalletKeys(keys) => {
                // A key with no wallet is of an account, and travels only
                // with the account's other keys.
                if keys
                    .iter()
                    .any(|key| matches!(key.role, KeyRole::Key { .. }))
                {
                    return Err(ProtocolError::BadObject);
                }
                check_wallet_keys(keys)
            }
            QrObject::KeyRotation(rotation) => {
                bytes(&rotation.next_key, false)?;
                if rotation.signed.is_empty() {
                    return Err(ProtocolError::BadObject);
                }
                at_most(rotation.signed.len(), MAX_ROTATION_NONCES)?;
                rotation
                    .signed
                    .iter()
                    .try_for_each(|signed| bytes(&signed.signature, false))
            }
            QrObject::AccountState(state) => bytes(&state.key, false),
            QrObject::MoveProof(_) => Ok(()),
            QrObject::SeedKeys(seed) => {
                at_most(seed.label.len(), MAX_KEY_LABEL)?;
                check_wallet_keys(&seed.keys)
            }
        }
    }
}

/// One to [`MAX_WALLET_KEYS`] keys, each with a label within its limit, a
/// key that is not empty, and 32 bytes for an address.
fn check_wallet_keys(keys: &[WalletKey]) -> Result<(), ProtocolError> {
    if keys.is_empty() {
        return Err(ProtocolError::BadObject);
    }
    at_most(keys.len(), MAX_WALLET_KEYS)?;
    keys.iter().try_for_each(|key| {
        at_most(key.label.len(), MAX_KEY_LABEL)?;
        bytes(&key.key, false)?;
        if key.role.is_address() && key.key.len() != PUBKEY_BYTES {
            return Err(ProtocolError::BadObject);
        }
        Ok(())
    })
}

fn at_most(len: usize, max: usize) -> Result<(), ProtocolError> {
    if len > max {
        return Err(ProtocolError::BadObject);
    }
    Ok(())
}

/// A run of bytes no longer than a payload, and not empty unless it may be.
fn bytes(bytes: &[u8], may_be_empty: bool) -> Result<(), ProtocolError> {
    if bytes.is_empty() && !may_be_empty {
        return Err(ProtocolError::BadObject);
    }
    if bytes.len() > MAX_PAYLOAD {
        return Err(ProtocolError::TooLarge { len: bytes.len() });
    }
    Ok(())
}

/// The payload of one transfer: `objects` in order, behind their count.
/// Refused when it is empty, holds more than [`MAX_OBJECTS`], breaks a limit
/// of an object, or is longer than [`MAX_PAYLOAD`].
pub fn encode_payload(objects: &[QrObject]) -> Result<Vec<u8>, ProtocolError> {
    check_payload(objects)?;
    let payload = wincode::config::serialize(&objects.to_vec(), config())
        .map_err(|_| ProtocolError::BadObject)?;
    if payload.len() > MAX_PAYLOAD {
        return Err(ProtocolError::TooLarge { len: payload.len() });
    }
    Ok(payload)
}

/// The payload of a transfer that carries `object` alone.
pub fn encode_object(object: &QrObject) -> Result<Vec<u8>, ProtocolError> {
    encode_payload(std::slice::from_ref(object))
}

/// Every object of a payload, in order. A payload has an exact layout:
/// anything after its last object refuses it.
pub fn decode_payload(payload: &[u8]) -> Result<Vec<QrObject>, ProtocolError> {
    if payload.len() > MAX_PAYLOAD {
        return Err(ProtocolError::TooLarge { len: payload.len() });
    }
    let objects: Vec<QrObject> = wincode::config::deserialize_exact(payload, config())
        .map_err(|_| ProtocolError::BadObject)?;
    check_payload(&objects)?;
    Ok(objects)
}

/// What every payload is, in whatever form: one to [`MAX_OBJECTS`] objects,
/// each within its limits.
pub(crate) fn check_payload(objects: &[QrObject]) -> Result<(), ProtocolError> {
    if objects.is_empty() {
        return Err(ProtocolError::Empty);
    }
    at_most(objects.len(), MAX_OBJECTS)?;
    objects.iter().try_for_each(QrObject::check)
}

/// The one object of a payload. A payload of several is refused.
pub fn decode_object(payload: &[u8]) -> Result<QrObject, ProtocolError> {
    let mut objects = decode_payload(payload)?;
    if objects.len() != 1 {
        return Err(ProtocolError::NotOneObject(objects.len()));
    }
    Ok(objects.remove(0))
}

/// `keys` as wallet keys objects, as few as fit a payload each, in the
/// order given. Labels are cut to [`MAX_KEY_LABEL`] bytes on a character
/// boundary. Empty when `keys` is.
pub fn encode_wallet_keys(keys: &[WalletKey]) -> Result<Vec<QrObject>, ProtocolError> {
    let keys: Vec<WalletKey> = keys.iter().map(short_key).collect();
    let fits = |part: &[WalletKey]| {
        part.len() <= MAX_WALLET_KEYS && encode_object(&QrObject::WalletKeys(part.to_vec())).is_ok()
    };
    let mut objects = Vec::new();
    let mut part: Vec<WalletKey> = Vec::new();
    for key in keys {
        part.push(key);
        if fits(&part) {
            continue;
        }
        let key = part.pop().expect("just pushed");
        // One key that does not fit on its own is refused.
        if part.is_empty() {
            return Err(ProtocolError::BadObject);
        }
        objects.push(QrObject::WalletKeys(std::mem::take(&mut part)));
        part.push(key);
        if !fits(&part) {
            return Err(ProtocolError::BadObject);
        }
    }
    if !part.is_empty() {
        objects.push(QrObject::WalletKeys(part));
    }
    Ok(objects)
}

/// The payload of a transfer that carries the keys of one sub-account, as
/// one object: a sub-account is a handful of keys, so it is not split, and
/// one that does not fit a payload is refused. Labels, the account's and
/// each key's, are cut to [`MAX_KEY_LABEL`] bytes on a character boundary.
pub fn encode_seed_keys(seed: &SeedKeys) -> Result<Vec<u8>, ProtocolError> {
    encode_object(&QrObject::SeedKeys(SeedKeys {
        label: short_label(&seed.label).to_string(),
        mark: seed.mark,
        sub: seed.sub,
        keys: seed.keys.iter().map(short_key).collect(),
    }))
}

/// `key` with its label cut as [`short_label`] cuts it.
fn short_key(key: &WalletKey) -> WalletKey {
    WalletKey {
        label: short_label(&key.label).to_string(),
        ..key.clone()
    }
}

/// `label` cut to at most [`MAX_KEY_LABEL`] bytes, on a character boundary.
fn short_label(label: &str) -> &str {
    let mut end = label.len().min(MAX_KEY_LABEL);
    while !label.is_char_boundary(end) {
        end -= 1;
    }
    &label[..end]
}
