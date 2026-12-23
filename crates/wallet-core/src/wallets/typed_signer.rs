//! A typed signer wallet (SIMD-0759): the wallet of a post-quantum key
//! itself, at the address the proposal derives from its public key.
//!
//! The key signs a v2 transaction as its own signer, and can pay its fee,
//! so the wallet is a key of this vault as a hot Ed25519 wallet is, and no
//! program stands behind it. Only ML-DSA-44 has such an address.
//!
//! The key is the one an account makes for the scheme (and that its Vector
//! wallet signs with): nothing new is derived. To a person the key and this
//! wallet are one thing, named by this address: the wallet is added with
//! the key, a vault from before gets it as it is unlocked
//! (`VaultData::give_typed_signers`), and removing the key removes it. One key under two
//! wallets is safe because what each signs cannot pass for the other: a
//! Vector wallet's key signs the 39 bytes `"vector:" || digest`, and a typed
//! signer signs a v2 message, which starts with `0x82` and is longer.
//!
//! No public network takes v2 transactions yet, so the wallet acts only on a
//! custom one ([`Cluster::takes_typed_signers`]). The proposal may still
//! change, the address derivation included.

use crate::cluster::Cluster;
use crate::error::SignError;
use crate::ids::WalletId;
use crate::keys::signer::MlDsa44Signer;
use crate::keys::typed::TypedSigners;
use crate::typed_tx::SignerDescription;
use crate::wallets::record::{PublicBytes, WalletKind, WalletRecord};
use crate::wallets::vault::VaultData;
use crate::wallets::vector::SchemeId;
use solana_pubkey::Pubkey;
use solana_typed_signature::{derive_address, find_address, SignatureScheme};
use std::collections::BTreeSet;
use wallet_vault::SecretBytes;

/// The schemes whose key has a typed signer address, and so a wallet of its
/// own.
pub const TYPED_SIGNER_SCHEMES: [SchemeId; 1] = [SchemeId::MlDsa44];

/// What tells a person which proposal this is.
pub const TYPED_SIGNER_PROPOSAL: &str = "SIMD-0759";

/// The scheme of a v2 transaction's signature entry that a key of `scheme`
/// signs as a typed signer. `None` for Ed25519, whose address is its key,
/// and for a scheme the proposal has no entry for.
pub const fn typed_scheme(scheme: SchemeId) -> Option<SignatureScheme> {
    match scheme {
        SchemeId::MlDsa44 => Some(SignatureScheme::MlDsa44),
        SchemeId::Ed25519 | SchemeId::Falcon512 | SchemeId::Xmss | SchemeId::Mayo2 => None,
    }
}

/// The typed signer address of `key` under `scheme`, at its canonical bump,
/// and that bump. `None` for a scheme with no such address, or bytes that
/// are no key of it.
pub fn typed_signer_address(scheme: SchemeId, key: &[u8]) -> Option<(Pubkey, u8)> {
    find_address(typed_scheme(scheme)?, key)
}

/// Why a typed signer wallet cannot be made of a key.
#[derive(Clone, Debug, PartialEq, Eq, thiserror::Error)]
pub enum TypedSignerError {
    #[error("No {} key has an address of its own: only an ML-DSA-44 key signs a transaction itself ({TYPED_SIGNER_PROPOSAL}).", .0.label())]
    NoAddress(SchemeId),
    #[error("That is not {} {} key.", .0.article(), .0.label())]
    BadKey(SchemeId),
    #[error("The private key is not the one of this public key.")]
    KeyMismatch,
}

/// What a typed signer wallet is made of, borrowed from its record.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct TypedSignerFacts<'a> {
    pub scheme: SchemeId,
    /// The public key, whole.
    pub key: &'a [u8],
    /// The bump of the address.
    pub bump: u8,
}

/// [`TypedSignerFacts`], owned: what a wallet's summary carries.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TypedKey {
    pub scheme: SchemeId,
    pub key: PublicBytes,
    pub bump: u8,
}

impl TypedKey {
    pub fn facts(&self) -> TypedSignerFacts<'_> {
        TypedSignerFacts {
            scheme: self.scheme,
            key: &self.key.0,
            bump: self.bump,
        }
    }
}

impl TypedSignerFacts<'_> {
    pub fn to_owned(&self) -> TypedKey {
        TypedKey {
            scheme: self.scheme,
            key: PublicBytes(self.key.to_vec()),
            bump: self.bump,
        }
    }

    /// The wallet's address, from its scheme, key and bump.
    pub fn address(&self) -> Option<Pubkey> {
        derive_address(typed_scheme(self.scheme)?, self.bump, self.key)
    }

    /// What an unsigned v2 transaction holds of this signer.
    pub fn description(&self) -> Option<SignerDescription> {
        match typed_scheme(self.scheme)? {
            SignatureScheme::MlDsa44 => {
                SignerDescription::ml_dsa_44_with_bump(self.key.try_into().ok()?, self.bump)
            }
            SignatureScheme::Ed25519 => None,
        }
    }

    /// The bytes this signer's entry takes in a v2 transaction: its scheme,
    /// bump, public key and signature.
    pub fn entry_len(&self) -> usize {
        typed_scheme(self.scheme).map_or(0, SignatureScheme::prefixed_len)
    }

    /// The bytes of one signature of this key.
    pub fn signature_len(&self) -> usize {
        typed_scheme(self.scheme).map_or(0, SignatureScheme::signature_len)
    }
}

impl WalletKind {
    /// A typed signer wallet whose key is on another device.
    pub fn typed_signer_elsewhere(&self) -> bool {
        matches!(
            self,
            Self::TypedSigner {
                elsewhere: true,
                ..
            }
        )
    }

    /// Give a typed signer wallet whose key is on another device the
    /// private key `secret` of its public key, now that this device holds
    /// it too. Refused for a private key that is not its key's, and for any
    /// other wallet. Nothing changes on a refusal.
    pub(crate) fn hold_typed_secret(&mut self, secret: &[u8]) -> Result<(), TypedSignerError> {
        let Self::TypedSigner {
            scheme,
            key,
            secret: held,
            elsewhere,
            ..
        } = self
        else {
            return Err(TypedSignerError::KeyMismatch);
        };
        match scheme {
            SchemeId::MlDsa44 => {
                MlDsa44Signer::from_expanded_bytes(secret, &key.0)
                    .map_err(|_| TypedSignerError::KeyMismatch)?;
            }
            SchemeId::Ed25519 | SchemeId::Falcon512 | SchemeId::Xmss | SchemeId::Mayo2 => {
                return Err(TypedSignerError::NoAddress(*scheme))
            }
        }
        *held = SecretBytes(secret.to_vec());
        *elsewhere = false;
        Ok(())
    }

    /// The scheme, key and bump of a typed signer wallet.
    pub fn typed_signer(&self) -> Option<TypedSignerFacts<'_>> {
        match self {
            Self::TypedSigner {
                scheme, key, bump, ..
            } => Some(TypedSignerFacts {
                scheme: *scheme,
                key: &key.0,
                bump: *bump,
            }),
            _ => None,
        }
    }
}

impl WalletRecord {
    /// The typed signer wallet of the key `public` of `scheme`, whose
    /// private key is `secret` as the scheme's Vector wallet keeps it. The
    /// address is at the canonical bump. Refused for a scheme with no typed
    /// signer address, for bytes that are no key, and for a private key
    /// that is not this public key's.
    pub fn typed_signer(
        label: impl Into<String>,
        scheme: SchemeId,
        public: Vec<u8>,
        secret: &[u8],
    ) -> Result<Self, TypedSignerError> {
        if typed_scheme(scheme).is_none() {
            return Err(TypedSignerError::NoAddress(scheme));
        }
        let (_, bump) =
            typed_signer_address(scheme, &public).ok_or(TypedSignerError::BadKey(scheme))?;
        match scheme {
            SchemeId::MlDsa44 => {
                MlDsa44Signer::from_expanded_bytes(secret, &public)
                    .map_err(|_| TypedSignerError::KeyMismatch)?;
            }
            SchemeId::Ed25519 | SchemeId::Falcon512 | SchemeId::Xmss | SchemeId::Mayo2 => {
                return Err(TypedSignerError::NoAddress(scheme))
            }
        }
        Ok(Self {
            id: WalletId::new(),
            label: label.into(),
            tags: BTreeSet::new(),
            source: None,
            offered: true,
            refill_fees: false,
            kind: WalletKind::TypedSigner {
                scheme,
                key: PublicBytes(public),
                bump,
                secret: SecretBytes(secret.to_vec()),
                elsewhere: false,
            },
        })
    }

    /// The typed signer wallet of the key `public` of `scheme`, whose
    /// private key is on another device, which exported it. The address is
    /// derived here, at the canonical bump, as the device that holds the key
    /// signs at: nothing another device states of it is taken. Refused for
    /// a scheme with no typed signer address, and for bytes that are no key
    /// of it.
    pub fn typed_signer_elsewhere(
        label: impl Into<String>,
        scheme: SchemeId,
        public: Vec<u8>,
    ) -> Result<Self, TypedSignerError> {
        if typed_scheme(scheme).is_none() {
            return Err(TypedSignerError::NoAddress(scheme));
        }
        if public.len() != scheme.key_len() {
            return Err(TypedSignerError::BadKey(scheme));
        }
        let (_, bump) =
            typed_signer_address(scheme, &public).ok_or(TypedSignerError::BadKey(scheme))?;
        Ok(Self {
            id: WalletId::new(),
            label: label.into(),
            tags: BTreeSet::new(),
            source: None,
            offered: true,
            refill_fees: false,
            kind: WalletKind::TypedSigner {
                scheme,
                key: PublicBytes(public),
                bump,
                secret: SecretBytes(Vec::new()),
                elsewhere: true,
            },
        })
    }

    /// The key of a typed signer wallet, to sign a v2 transaction with.
    /// [`SignError::CannotSign`] for any other wallet, and for a copy
    /// without its secret.
    pub fn typed_signer_key(&self) -> Result<MlDsa44Signer, SignError> {
        match &self.kind {
            WalletKind::TypedSigner {
                scheme: SchemeId::MlDsa44,
                key,
                bump,
                secret,
                elsewhere: false,
            } if !secret.0.is_empty() => {
                let signer = MlDsa44Signer::from_expanded_bytes(&secret.0, &key.0)?;
                // The record's bump is the canonical one, which the signer
                // finds again: one that is not would sign for another
                // address than the wallet's.
                if signer.bump() != *bump {
                    return Err(SignError::WrongPubkey);
                }
                Ok(signer)
            }
            _ => Err(SignError::CannotSign),
        }
    }
}

/// The typed signers among `wallets`, by address: what a transaction one of
/// them signs or pays for is built with. A transaction is v2 exactly when
/// one of its required signers is among them.
pub fn typed_signers_of(wallets: &[WalletRecord]) -> TypedSigners {
    let mut signers = TypedSigners::new();
    for description in wallets
        .iter()
        .filter_map(|wallet| wallet.kind.typed_signer()?.description())
    {
        // A description made above has an address.
        let _ = signers.insert(description);
    }
    signers
}

impl VaultData {
    /// The typed signers of this vault: see [`typed_signers_of`].
    pub fn typed_signers(&self) -> TypedSigners {
        typed_signers_of(&self.wallets)
    }
}

impl Cluster {
    /// Whether a typed signer can act here: the network takes v2
    /// transactions. No public cluster does yet, so only a custom one whose
    /// node did not answer as one of them is taken to.
    pub fn takes_typed_signers(&self) -> bool {
        matches!(self, Self::Custom { known: None, .. })
    }
}

/// What a typed signer wallet's row and Receive say on a network where it
/// cannot act.
pub fn cannot_act_note(scheme: SchemeId) -> String {
    format!(
        "This network does not take {} signatures yet ({TYPED_SIGNER_PROPOSAL}). Nothing sent to this address can be moved until it does.",
        scheme.label()
    )
}

#[cfg(test)]
#[path = "typed_signer_tests.rs"]
mod tests;
