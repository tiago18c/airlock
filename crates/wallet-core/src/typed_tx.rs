//! What Airlock needs of v2 transactions (SIMD-0759) that the SDK does not
//! give yet. Everything else of them is the SDK's: the message
//! (`VersionedMessage::V2`), the transaction and its reader and writer
//! (`VersionedTransaction`, whose signatures are `TypedSignatures`), typed
//! signatures, typed signer addresses and their verifier
//! (`solana-typed-signature`), and the transaction id
//! (`solana_transaction::txid`).
//!
//! Three things are here, each small:
//!
//! - **Scheme names.** `SignatureScheme` has no name to show.
//! - **Unsigned entries that hold their signer.** The SDK writes an
//!   unsigned transaction with a 65-byte Ed25519 placeholder for every
//!   signer, which a typed signer's entry replaces, growing the
//!   transaction, when it signs. Airlock lays out an unsigned v2
//!   transaction with each typed signer's whole entry already: its scheme,
//!   bump and public key, and a signature of zeros. So the size it shows
//!   and checks before anyone signs is the size it will be, and a signer
//!   can see whose entry it fills. The SDK reads such a transaction as it
//!   reads any other ([`SignerDescription`]).
//! - **Where each entry is in a wire.** The review shows a transaction as
//!   it was handed over, byte for byte, so it needs the offset of each
//!   entry's bump, public key and signature, which the SDK reads past
//!   ([`read_v2`]).

use std::ops::Range;

use solana_message::v2::V2_PREFIX;
use solana_message::VersionedMessage;
use solana_pubkey::Pubkey;
use solana_transaction::versioned::VersionedTransaction;
use solana_typed_signature::{
    derive_address, find_address, SignatureScheme, TypedSignature, TypedSignatures,
    ML_DSA_44_PUBLIC_KEY_BYTES, ML_DSA_44_SIGNATURE_BYTES,
};

/// Every scheme the SDK knows, in identifier order.
pub const SCHEMES: [SignatureScheme; 2] = [SignatureScheme::Ed25519, SignatureScheme::MlDsa44];

/// The scheme's name, as the app shows it.
pub fn scheme_name(scheme: SignatureScheme) -> &'static str {
    match scheme {
        SignatureScheme::Ed25519 => "Ed25519",
        SignatureScheme::MlDsa44 => "ML-DSA-44",
    }
}

/// Whether signers of `scheme` have a typed signer address, derived from
/// their public key and a bump. False for Ed25519 alone, whose address is
/// its public key.
pub fn has_typed_signer_address(scheme: SignatureScheme) -> bool {
    scheme != SignatureScheme::Ed25519
}

/// What must be known of a signer to lay out its entry before it signs: its
/// scheme and, for a scheme other than Ed25519, its bump and public key.
#[derive(Clone, PartialEq, Eq)]
pub enum SignerDescription {
    /// An Ed25519 key: its address.
    Ed25519(Pubkey),
    /// An ML-DSA-44 key and the bump of its address.
    MlDsa44 {
        bump: u8,
        public_key: Box<[u8; ML_DSA_44_PUBLIC_KEY_BYTES]>,
    },
}

impl std::fmt::Debug for SignerDescription {
    // 1,312 numbers say nothing: the address names the key.
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Ed25519(address) => f.debug_tuple("Ed25519").field(address).finish(),
            Self::MlDsa44 { bump, .. } => f
                .debug_struct("MlDsa44")
                .field("bump", bump)
                .field("address", &self.address())
                .finish_non_exhaustive(),
        }
    }
}

impl SignerDescription {
    /// An ML-DSA-44 key at its canonical bump. `None` in the 2^-256 chance
    /// that no bump gives an address off the curve.
    pub fn ml_dsa_44(public_key: &[u8; ML_DSA_44_PUBLIC_KEY_BYTES]) -> Option<Self> {
        let (_, bump) = find_address(SignatureScheme::MlDsa44, public_key)?;
        Some(Self::MlDsa44 {
            bump,
            public_key: Box::new(*public_key),
        })
    }

    /// An ML-DSA-44 key at a bump of the caller's. `None` when that bump
    /// gives an address on the curve, which no validator takes.
    pub fn ml_dsa_44_with_bump(
        public_key: &[u8; ML_DSA_44_PUBLIC_KEY_BYTES],
        bump: u8,
    ) -> Option<Self> {
        derive_address(SignatureScheme::MlDsa44, bump, public_key)?;
        Some(Self::MlDsa44 {
            bump,
            public_key: Box::new(*public_key),
        })
    }

    /// What `entry`'s signer is, read from the entry, whatever its bump
    /// gives. `None` for an Ed25519 entry, which carries no key.
    pub fn of_entry(entry: &TypedSignature<'_>) -> Option<Self> {
        match entry.scheme() {
            SignatureScheme::Ed25519 => None,
            SignatureScheme::MlDsa44 => Some(Self::MlDsa44 {
                bump: entry.bump(),
                public_key: Box::new(entry.public_key().try_into().ok()?),
            }),
        }
    }

    /// The signer's scheme.
    pub fn scheme(&self) -> SignatureScheme {
        match self {
            Self::Ed25519(_) => SignatureScheme::Ed25519,
            Self::MlDsa44 { .. } => SignatureScheme::MlDsa44,
        }
    }

    /// The address a message names the signer by. `None` for a bump that
    /// gives an address on the curve.
    pub fn address(&self) -> Option<Pubkey> {
        match self {
            Self::Ed25519(address) => Some(*address),
            Self::MlDsa44 { bump, public_key } => {
                derive_address(SignatureScheme::MlDsa44, *bump, &public_key[..])
            }
        }
    }

    /// Appends the signer's entry before it signs: its scheme, bump and
    /// public key, and a signature of zeros.
    pub fn push_unsigned(&self, signatures: &mut TypedSignatures) {
        match self {
            Self::Ed25519(_) => signatures.push_ed25519(&Default::default()),
            Self::MlDsa44 { bump, public_key } => signatures
                .push_parts(
                    SignatureScheme::MlDsa44,
                    *bump,
                    &public_key[..],
                    &[0; ML_DSA_44_SIGNATURE_BYTES],
                )
                .expect("the lengths are ML-DSA-44's"),
        }
    }
}

/// Where one entry of a v2 transaction is in its wire. Every range is in
/// bytes from the start of the wire.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct EntryLayout {
    pub scheme: SignatureScheme,
    /// The whole entry, scheme byte included.
    pub entry: Range<usize>,
    /// The bump. Empty for Ed25519.
    pub bump: Range<usize>,
    /// The public key. Empty for Ed25519.
    pub public_key: Range<usize>,
    /// The signature.
    pub signature: Range<usize>,
}

/// A v2 wire as the SDK reads it, and where its parts are.
#[derive(Clone, Debug)]
pub struct V2Wire {
    pub transaction: VersionedTransaction,
    /// The bytes every signer signs: the wire up to its first entry.
    pub message: Vec<u8>,
    /// One per required signer, in order.
    pub entries: Vec<EntryLayout>,
}

/// Why a wire is not read as a v2 transaction.
#[derive(Clone, Debug, PartialEq, Eq, thiserror::Error)]
pub enum V2WireError {
    #[error("not a v2 transaction: it does not begin with 0x82")]
    NotV2,
    #[error("{0}")]
    Unreadable(String),
    /// The message reads, but writing it again gives other bytes: what
    /// would be shown is not what is signed.
    #[error("the message is not written the one way it can be")]
    NotCanonical,
}

/// Reads `wire`, which must be a whole v2 transaction, by the SDK's reader,
/// and lays out its entries. Any length is read: one longer than 8,192
/// bytes, which no validator takes, too, so that it can be shown and said
/// to be too large. Nothing may follow the last entry.
pub fn read_v2(wire: &[u8]) -> Result<V2Wire, V2WireError> {
    if wire.first() != Some(&V2_PREFIX) {
        return Err(V2WireError::NotV2);
    }
    let transaction: VersionedTransaction =
        wincode::deserialize_exact(wire).map_err(|err| V2WireError::Unreadable(err.to_string()))?;
    if !matches!(transaction.message, VersionedMessage::V2(_)) {
        return Err(V2WireError::NotV2);
    }
    let message = transaction.message.serialize();
    if !wire.starts_with(&message) {
        return Err(V2WireError::NotCanonical);
    }
    let mut offset = message.len();
    let entries = transaction
        .signatures
        .iter()
        .map(|signature| {
            let scheme = signature.scheme();
            let entry = offset..offset + signature.prefixed_len();
            let bump = entry.start + 1..entry.start + 1 + scheme.bump_len();
            let public_key = bump.end..bump.end + scheme.public_key_len();
            let layout = EntryLayout {
                scheme,
                bump,
                public_key: public_key.clone(),
                signature: public_key.end..entry.end,
                entry: entry.clone(),
            };
            offset = entry.end;
            layout
        })
        .collect();
    Ok(V2Wire {
        transaction,
        message,
        entries,
    })
}

/// `wire`, a v2 transaction, with `entry` in place of entry `index`. The
/// entry may be of another scheme than the one it replaces, and the wire
/// grows or shrinks with it: an SDK's unsigned transaction holds an Ed25519
/// placeholder for every signer.
pub fn with_entry(
    wire: &[u8],
    index: usize,
    entry: TypedSignature<'_>,
) -> Result<Vec<u8>, V2WireError> {
    let mut read = read_v2(wire)?;
    if index >= read.transaction.signatures.len() {
        return Err(V2WireError::Unreadable(format!("no entry {index}")));
    }
    read.transaction.signatures.set(index, entry);
    wincode::serialize(&read.transaction).map_err(|err| V2WireError::Unreadable(err.to_string()))
}

#[cfg(test)]
mod tests {
    use super::*;
    use solana_hash::Hash;
    use solana_instruction::{AccountMeta, Instruction};
    use solana_message::v1;
    use solana_ml_dsa_keypair::MlDsa44Keypair;
    use solana_typed_signature::TypedSigner;

    fn message(payer: Pubkey, other: Pubkey) -> VersionedMessage {
        let instruction = Instruction::new_with_bytes(
            Pubkey::new_from_array([9; 32]),
            &[1, 2, 3],
            vec![AccountMeta::new(payer, true), AccountMeta::new(other, true)],
        );
        VersionedMessage::V2(
            v1::Message::try_compile_with_config(
                &payer,
                &[instruction],
                Hash::new_from_array([4; 32]),
                v1::TransactionConfig::empty(),
            )
            .unwrap(),
        )
    }

    #[test]
    fn an_unsigned_entry_holds_its_signer_and_the_sdk_reads_it() {
        let key = MlDsa44Keypair::from_seed(&[1; 32]);
        let description = SignerDescription::ml_dsa_44(key.public_key()).unwrap();
        assert_eq!(description.address(), Some(key.address()));
        assert_eq!(
            SignerDescription::ml_dsa_44_with_bump(key.public_key(), key.bump()),
            Some(description.clone())
        );
        let ed25519 = Pubkey::new_from_array([3; 32]);

        let message = message(key.address(), ed25519);
        let mut signatures = TypedSignatures::new();
        description.push_unsigned(&mut signatures);
        SignerDescription::Ed25519(ed25519).push_unsigned(&mut signatures);
        let unsigned = VersionedTransaction {
            signatures,
            message,
        };
        let wire = wincode::serialize(&unsigned).unwrap();
        let read = read_v2(&wire).unwrap();
        assert_eq!(read.transaction, unsigned);
        assert_eq!(read.message, unsigned.message.serialize());
        let [first, second] = &read.entries[..] else {
            panic!("two entries")
        };
        assert_eq!(first.scheme, SignatureScheme::MlDsa44);
        assert_eq!(first.entry.len(), 3_734);
        assert_eq!(wire[first.bump.start], key.bump());
        assert_eq!(&wire[first.public_key.clone()], key.public_key());
        assert!(wire[first.signature.clone()].iter().all(|byte| *byte == 0));
        assert_eq!(second.entry, first.entry.end..wire.len());
        assert_eq!(second.signature.len(), 64);
        let entry = read.transaction.signatures.first().unwrap();
        assert_eq!(SignerDescription::of_entry(&entry), Some(description));

        // The key signs, and its entry is filled in place: the length does
        // not change.
        let mut signed = TypedSignatures::new();
        key.try_sign_typed(&read.message, &mut signed).unwrap();
        let filled = with_entry(&wire, 0, signed.first().unwrap()).unwrap();
        assert_eq!(filled.len(), wire.len());
        let read = read_v2(&filled).unwrap();
        assert!(read
            .transaction
            .signatures
            .first()
            .unwrap()
            .verify(&key.address(), &read.message));
    }

    #[test]
    fn an_sdk_placeholder_grows_into_the_typed_entry() {
        let key = MlDsa44Keypair::from_seed(&[2; 32]);
        let other = Pubkey::new_from_array([3; 32]);
        let unsigned = VersionedTransaction::new_unsigned(message(key.address(), other));
        let wire = wincode::serialize(&unsigned).unwrap();
        assert_eq!(
            read_v2(&wire).unwrap().entries[0].scheme,
            SignatureScheme::Ed25519
        );

        let mut signed = TypedSignatures::new();
        key.try_sign_typed(&unsigned.message.serialize(), &mut signed)
            .unwrap();
        let filled = with_entry(&wire, 0, signed.first().unwrap()).unwrap();
        assert_eq!(filled.len(), wire.len() + 3_734 - 65);
        let read = read_v2(&filled).unwrap();
        assert_eq!(read.entries[0].scheme, SignatureScheme::MlDsa44);
        assert_eq!(read.entries[1].entry.end, filled.len());
    }

    #[test]
    fn a_wire_that_is_not_one_v2_transaction_is_refused() {
        let key = MlDsa44Keypair::from_seed(&[1; 32]);
        let unsigned = VersionedTransaction::new_unsigned(message(
            key.address(),
            Pubkey::new_from_array([3; 32]),
        ));
        let wire = wincode::serialize(&unsigned).unwrap();
        let mut longer = wire.clone();
        longer.push(0);
        assert!(matches!(read_v2(&longer), Err(V2WireError::Unreadable(_))));
        assert!(matches!(
            read_v2(&wire[..wire.len() - 1]),
            Err(V2WireError::Unreadable(_))
        ));
        let mut v1 = wire.clone();
        v1[0] = solana_message::v1::V1_PREFIX;
        assert_eq!(read_v2(&v1).unwrap_err(), V2WireError::NotV2);
        assert_eq!(read_v2(&[]).unwrap_err(), V2WireError::NotV2);
    }

    #[test]
    fn schemes_are_named() {
        assert_eq!(SCHEMES.map(scheme_name), ["Ed25519", "ML-DSA-44"]);
        assert!(!has_typed_signer_address(SignatureScheme::Ed25519));
        assert!(has_typed_signer_address(SignatureScheme::MlDsa44));
    }
}
