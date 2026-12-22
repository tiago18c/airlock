//! Moving a Vector wallet's account to another key with the program's
//! `Migrate`, and the record that follows it there.
//!
//! The account keeps its address, its seed and everything at its address;
//! only the verifier and the key change. So the wallet stays the same
//! wallet, under the same name and at the same address, and from then on
//! signs with the key it was moved to. Its record keeps the scheme and key
//! the account was created with as its *origin*, which name the account
//! ([`VectorSettings::named_by`](crate::wallets::record::VectorSettings::named_by)).
//!
//! A key it can move to is one this vault holds that no Vector wallet signs
//! with yet ([`VaultData::migration_targets`]): an Ed25519 key of a wallet
//! here (a hot wallet, or an offline one whose key another device holds),
//! or a post-quantum key of a number of an account whose seed is here, but
//! never an XMSS key. An XMSS key signs once per leaf, and each it moves on
//! to is made from the same words. Two accounts on one number's XMSS keys
//! reach the same key, each signing from its first leaf, and two signatures
//! with one leaf give the key away. This device's leaf marks would tell of
//! its own, but not of another device that holds the same words.
//!
//! The record moves only once the chain shows the move: the Wallets list
//! reads an account moved to a key of [`VaultData::migration_landings`], and
//! [`VaultData::install_migration`] gives the record that key. A move sent
//! from another device that holds the same key is taken the same way, and so
//! is one to an XMSS key, which earlier versions sent: refused, what the
//! account holds would be out of reach.

use crate::chain::RawAccount;
use crate::ids::{SeedId, WalletId};
use crate::wallets::record::{
    Authority, Protocol, PublicBytes, VectorOrigin, WalletClass, WalletKind,
};
use crate::wallets::roster::RosterError;
use crate::wallets::seed_ops::set_phrase;
use crate::wallets::seeds::{SeedKind, SeedSource};
use crate::wallets::vault::VaultData;
use crate::wallets::vector::{self, initial_key, verifier_and_identity, SchemeId};
use solana_pubkey::Pubkey;
use wallet_vault::SecretBytes;

/// A key a Vector wallet's account can be moved to.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum MigrationTarget {
    /// The Ed25519 key of this wallet of the vault: a hot wallet, or an
    /// offline wallet whose key another device holds. It signs for the
    /// account as it signs for a Vector · Ed25519 wallet.
    Wallet(WalletId),
    /// The key of `scheme` of number `sub` of the account `seed`, whose
    /// seed is here. The record keeps its own copy of it, as a Vector
    /// wallet of that key does.
    SeedKey {
        seed: SeedId,
        sub: u32,
        scheme: SchemeId,
    },
}

/// A key of [`VaultData::migration_landings`]: where it is, and the key.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MigrationCandidate {
    pub target: MigrationTarget,
    pub scheme: SchemeId,
    /// As its holder has it; for XMSS, its first key.
    pub key: Vec<u8>,
}

impl VaultData {
    /// The keys the account of the Vector wallet `wallet` can be moved to:
    /// those of [`Self::migration_landings`] whose scheme keeps no state,
    /// which leaves out XMSS (see the module's documentation).
    pub fn migration_targets(&self, wallet: WalletId) -> Vec<MigrationCandidate> {
        let mut out = self.migration_landings(wallet);
        out.retain(|candidate| !candidate.scheme.is_stateful());
        out
    }

    /// The keys the account of the Vector wallet `wallet` may be found
    /// moved to: every key this vault holds of a scheme the app offers that
    /// no Vector wallet signs with yet. Ed25519 keys first, in the order the
    /// wallets are listed, then each account's post-quantum keys, by number.
    /// Empty when `wallet` is not a Vector wallet.
    pub fn migration_landings(&self, wallet: WalletId) -> Vec<MigrationCandidate> {
        let Some(record) = self.wallets.iter().find(|record| record.id == wallet) else {
            return Vec::new();
        };
        if record.kind.vector_settings().is_none() {
            return Vec::new();
        }
        let mut out = Vec::new();
        if vector::scheme_offered(SchemeId::Ed25519) {
            for other in &self.wallets {
                if !matches!(other.kind.class(), WalletClass::Hot | WalletClass::Offline) {
                    continue;
                }
                let Some(address) = other.address() else {
                    continue;
                };
                out.push(MigrationCandidate {
                    target: MigrationTarget::Wallet(other.id),
                    scheme: SchemeId::Ed25519,
                    key: address.to_bytes().to_vec(),
                });
            }
        }
        for seed in self.seeds.iter().filter(|seed| seed.secret.is_some()) {
            for sub in &seed.subs {
                for kept in &sub.keys {
                    if kept.scheme == SchemeId::Ed25519 || !vector::scheme_offered(kept.scheme) {
                        continue;
                    }
                    out.push(MigrationCandidate {
                        target: MigrationTarget::SeedKey {
                            seed: seed.id,
                            sub: sub.index,
                            scheme: kept.scheme,
                        },
                        scheme: kept.scheme,
                        key: kept.key.0.clone(),
                    });
                }
            }
        }
        out.retain(|candidate| !self.signs_for_vector(candidate.scheme, &candidate.key));
        out
    }

    /// A Vector wallet of this vault signs with `key` of `scheme`.
    fn signs_for_vector(&self, scheme: SchemeId, key: &[u8]) -> bool {
        self.wallets.iter().any(|wallet| {
            wallet
                .kind
                .vector_settings()
                .is_some_and(|settings| settings.scheme == scheme && settings.key == key)
        })
    }

    /// The scheme and key of `target`, while it is one of
    /// [`Self::migration_targets`] of `wallet`.
    pub fn migration_key(
        &self,
        wallet: WalletId,
        target: MigrationTarget,
    ) -> Result<(SchemeId, Vec<u8>), RosterError> {
        key_of(self.migration_targets(wallet), target)
    }

    /// Give the Vector wallet `wallet` the key of `target`, which the chain
    /// shows its account was moved to. It keeps its id, name, tags and
    /// address; it signs with that key from now on, keeps the scheme and key
    /// its account was created with as its origin (none, when the move
    /// went back to them), and forgets a next key prepared for the key it
    /// had. Of a key of an account, it becomes that number's Vector wallet
    /// of the key's scheme, and leaves the number it was of; of a wallet's
    /// Ed25519 key, it is signed for by that wallet, and becomes the Vector
    /// · Ed25519 wallet of that wallet's number when it is the Key of one.
    ///
    /// A move to an XMSS key comes in restored, as a key added with no
    /// answer does: nothing says no other copy of the words signed with it,
    /// so it signs nothing but a move to its next key, at its last leaf,
    /// until rotated. Nothing changes when the call is refused.
    pub fn install_migration(
        &mut self,
        wallet: WalletId,
        target: MigrationTarget,
    ) -> Result<(), RosterError> {
        let (scheme, key) = key_of(self.migration_landings(wallet), target)?;
        let record = self
            .wallets
            .iter()
            .find(|record| record.id == wallet)
            .ok_or(RosterError::NotMigrationTarget)?;
        let settings = record
            .kind
            .vector_settings()
            .ok_or(RosterError::NotMigrationTarget)?;
        let (named_scheme, named_key) = settings.named_by();
        let origin =
            (named_scheme != scheme || named_key != key.as_slice()).then(|| VectorOrigin {
                scheme: named_scheme,
                key: PublicBytes(named_key.to_vec()),
            });
        let program = match &record.kind {
            WalletKind::Programmatic {
                protocol: Protocol::Vector { program, .. },
                ..
            } => *program,
            _ => return Err(RosterError::NotMigrationTarget),
        };

        // What a wallet of that key is made with: its authority, its
        // source and the wallet that pays its fees.
        let (authority, source, fee_payer, xmss_phrase) = match target {
            MigrationTarget::Wallet(signer) => {
                let source = self
                    .wallets
                    .iter()
                    .find(|other| other.id == signer)
                    .and_then(|other| other.source.clone())
                    .filter(|source| source.path.is_none());
                (Authority::Wallet { wallet: signer }, source, None, false)
            }
            MigrationTarget::SeedKey { seed, sub, scheme } => {
                let tree = self.seed_of(seed)?;
                let (public, secret) = vector::tree_key(&tree, scheme, sub, 0)
                    .map_err(|err| RosterError::Derive(err.to_string()))?;
                if public != key {
                    return Err(RosterError::NotMigrationTarget);
                }
                let source = SeedSource {
                    seed,
                    sub,
                    path: None,
                };
                (
                    Authority::Held {
                        secret: SecretBytes(secret.to_vec()),
                        next_leaf: 0,
                    },
                    Some(source),
                    self.seed_fee_payer(seed, sub),
                    scheme == SchemeId::Xmss,
                )
            }
        };
        // The number it goes to has no Vector wallet of that scheme but
        // this one.
        let kind = SeedKind::Vector { scheme };
        if let Some(source) = &source {
            if let Some(other) = self.seed_wallet(source.seed, source.sub, kind) {
                if other != wallet {
                    return Err(RosterError::NotMigrationTarget);
                }
            }
        }

        let mut next = self.clone();
        let moved = next
            .wallets
            .iter_mut()
            .find(|record| record.id == wallet)
            .ok_or(RosterError::NotMigrationTarget)?;
        let fee_payer = match &authority {
            Authority::Held { .. } => fee_payer.or_else(|| moved.kind.fee_payer()),
            Authority::Wallet { .. } | Authority::Outside => None,
        };
        moved.kind = WalletKind::Programmatic {
            protocol: Protocol::Vector {
                scheme,
                program,
                key: PublicBytes(key),
                origin,
                next_pubkey: None,
                next_secret: None,
                retired_secret: None,
                phrase: None,
            },
            authority,
            fee_payer,
        };
        if xmss_phrase {
            set_phrase(moved, true);
        }
        moved.source = source.clone();
        if let Some(source) = source {
            if let Some(open) = next.seed_record_mut(source.seed)?.sub_mut(source.sub) {
                open.note_opened(kind);
            }
        }
        *self = next;
        Ok(())
    }
}

/// The scheme and key of `target`, while it is one of `candidates`.
fn key_of(
    candidates: Vec<MigrationCandidate>,
    target: MigrationTarget,
) -> Result<(SchemeId, Vec<u8>), RosterError> {
    candidates
        .into_iter()
        .find(|candidate| candidate.target == target)
        .map(|candidate| (candidate.scheme, candidate.key))
        .ok_or(RosterError::NotMigrationTarget)
}

/// Which of `candidates` the Vector account `account` holds now, or is
/// being moved to by a `Migrate` not finished yet: the one whose key it
/// keeps, under that key's verifier. Read from the account's head alone
/// ([`HEAD_LEN`](crate::wallets::vector::HEAD_LEN) bytes are enough). A
/// Falcon-512 key is found by its prepared key, which the account keeps, and
/// an XMSS key by the key, whichever leaf the account is at.
pub fn moved_to(
    program: &Pubkey,
    account: &RawAccount,
    candidates: &[(SchemeId, &[u8])],
) -> Option<usize> {
    let (scheme, identity) = verifier_and_identity(program, account)?;
    candidates.iter().position(|(candidate, key)| {
        *candidate == scheme
            && initial_key(scheme, key).is_ok_and(|initial| {
                let kept = match scheme {
                    SchemeId::Xmss => &initial[..scheme.key_len()],
                    SchemeId::Ed25519
                    | SchemeId::Falcon512
                    | SchemeId::MlDsa44
                    | SchemeId::Mayo2 => &initial[..],
                };
                identity.starts_with(kept)
            })
    })
}
