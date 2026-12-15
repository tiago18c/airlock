//! Moving a hash-based Vector account to its next key.
//!
//! An XMSS key runs out of leaves, so the account's `Verify` names the key
//! that signs after it. The device that holds the key makes the next one and
//! keeps its seed beside the current one. Another device that builds the
//! transactions is given the move itself, a key rotation (QR kind 6): the
//! next public key, and the current key's signature of the move at each
//! nonce the account may be at. It sends the one the account is at.
//!
//! The seed replaces the current one only once the chain shows the account
//! holding the next key. Before that the current seed is the only key that
//! controls the account.

use crate::ids::WalletId;
use crate::keys::derive::Bip39Seed;
use crate::wallets::record::{
    Authority, KeyPhrase, Protocol, PublicBytes, WalletKind, WalletRecord,
};
use crate::wallets::seeds::{SeedRecord, SeedSource};
use crate::wallets::vault::VaultData;
use crate::wallets::vector::{
    find_tree_key, new_rotating_key, normalize_key_phrase, phrase_key, tree_key, SchemeId,
    VectorError, PHRASE_SEARCH_AHEAD,
};
use solana_pubkey::Pubkey;
use thiserror::Error;
use wallet_vault::SecretBytes;

/// Where [`VaultData::search_vector_key`] found a key among a phrase's.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum KeySearch {
    /// The key the wallet holds now.
    Current,
    /// Key number `n` of the phrase.
    At(u32),
    /// None of the keys tried, up to number `searched`.
    NotFound { searched: u32 },
}

#[derive(Debug, Error, Clone, PartialEq, Eq)]
pub enum RotationError {
    #[error("Unlock the vault first.")]
    Locked,
    #[error("That wallet is not on this device.")]
    NoSuchWallet,
    #[error("The vault could not be saved, so nothing changed. {0}")]
    Save(String),
    #[error("This public key is of a scheme this app does not know.")]
    UnknownScheme,
    #[error("A {0} account keeps its key, so it takes no next key.")]
    KeepsItsKey(&'static str),
    #[error("A {scheme} key is {expected} bytes, and this one is {found}.")]
    KeyLength {
        scheme: &'static str,
        expected: usize,
        found: usize,
    },
    #[error("No {0} Vector wallet here has its key on another device. A wallet whose key is kept on this device makes its own next key.")]
    NoWallet(&'static str),
    #[error("More than one {0} Vector wallet here has its key on another device. Act as the one this key belongs to, then scan it again.")]
    Choose(&'static str),
    #[error("{0} does not keep a hash-based key on this device.")]
    NotHeldHere(String),
    #[error("A next key for {0} is already waiting. It is used once the account rotates into it.")]
    AlreadyPrepared(String),
    #[error("No next key made on this device is waiting for {0}.")]
    NothingPending(String),
    #[error("The account of {0} does not hold the next key yet. It is installed once the transaction that replaces the key has landed.")]
    NotLanded(String),
    #[error("{0}")]
    Phrase(String),
    #[error("The account of {0} holds a key this device did not make, and its key here is not made from a recovery phrase.")]
    OtherKey(String),
    #[error(
        "The recovery phrase {0} is made from is on another device, so its next key is made there."
    )]
    SeedElsewhere(String),
    #[error("The recovery phrase {0} was made from is no longer in this vault.")]
    NoAccount(String),
}

/// The key tree a wallet's hash-based keys come from: the seed, and the
/// sub-account under it. A wallet that keeps its own words makes the seed
/// of those words with no passphrase, at sub-account 0, as its keys always
/// were. A wallet of an account keeps no words: its keys come from the
/// account's seed, at the sub-account its `source` names.
fn key_tree(
    label: &str,
    phrase: &KeyPhrase,
    source: Option<&SeedSource>,
    seeds: &[SeedRecord],
) -> Result<(Bip39Seed, u32), RotationError> {
    if !phrase.words.0.is_empty() {
        let seed = Bip39Seed::from_phrase(&phrase.words.0, "")
            .map_err(|_| RotationError::Phrase(VectorError::BadPhrase.to_string()))?;
        return Ok((seed, 0));
    }
    let source = source.ok_or_else(|| RotationError::OtherKey(label.to_string()))?;
    let account = seeds
        .iter()
        .find(|seed| seed.id == source.seed)
        .ok_or_else(|| RotationError::NoAccount(label.to_string()))?;
    let seed = account
        .seed()
        .ok_or_else(|| RotationError::SeedElsewhere(label.to_string()))?
        .map_err(|err| RotationError::Phrase(err.to_string()))?;
    Ok((seed, source.sub))
}

impl From<VectorError> for RotationError {
    fn from(err: VectorError) -> Self {
        Self::Phrase(err.to_string())
    }
}

impl WalletRecord {
    /// A Vector wallet whose keys are made from `words`, holding key number
    /// 0, which makes the account. `restored` when the phrase was written
    /// down before and is typed in again here: see [`KeyPhrase::restored`].
    /// It is kept only for a scheme whose key runs out of signatures: a
    /// key that never moves signs the same from every copy.
    pub fn vector_from_phrase(
        label: impl Into<String>,
        scheme: SchemeId,
        program: solana_pubkey::Pubkey,
        words: &str,
        restored: bool,
    ) -> Result<Self, VectorError> {
        let words = normalize_key_phrase(words)?;
        let (public, seed) = phrase_key(&words, scheme, 0)?;
        let mut wallet = Self::vector(
            label,
            scheme,
            program,
            public,
            Authority::Held {
                secret: SecretBytes(seed.to_vec()),
                next_leaf: 0,
            },
        );
        if let WalletKind::Programmatic {
            protocol: Protocol::Vector { phrase, .. },
            ..
        } = &mut wallet.kind
        {
            *phrase = Some(KeyPhrase {
                words: wallet_vault::SecretString(words),
                index: 0,
                restored: restored && scheme.is_stateful(),
                recovery_spent: Default::default(),
            });
        }
        Ok(wallet)
    }

    /// The recovery phrase this wallet's keys are made from, when they are.
    pub fn vector_phrase(&self) -> Option<&KeyPhrase> {
        match &self.kind {
            WalletKind::Programmatic {
                protocol:
                    Protocol::Vector {
                        phrase: Some(phrase),
                        ..
                    },
                ..
            } => Some(phrase),
            _ => None,
        }
    }

    /// [`Self::vector_phrase`], to change.
    pub fn vector_phrase_mut(&mut self) -> Option<&mut KeyPhrase> {
        match &mut self.kind {
            WalletKind::Programmatic {
                protocol:
                    Protocol::Vector {
                        phrase: Some(phrase),
                        ..
                    },
                ..
            } => Some(phrase),
            _ => None,
        }
    }

    /// Take `key` as the key the account holds now, with `floor` the lowest
    /// leaf it still accepts. A key made from this wallet's phrase is found
    /// by its number, and signs from then on. Answers the number when the
    /// key changed.
    ///
    /// `seeds` are the vault's accounts: a wallet made from one finds its
    /// keys from that account's seed.
    ///
    /// Only the next key this device made for the account, reached by a
    /// move it signed itself (`own_move`, see
    /// [`moved_by_own_signature`](super::moves::moved_by_own_signature)), is
    /// a move it expects. Any other key of the phrase, before or after the
    /// one held here, and the next key reached by a signature not shown to
    /// be this device's, means another copy of the phrase moved the account,
    /// or this device was told of a move that never happened, so leaves of
    /// that key may sign elsewhere: the wallet is marked restored, and signs
    /// only a move to the key after it, at a leaf kept for recovery.
    ///
    /// A restored wallet that already holds `key`, which its own move
    /// reached (`own_move`), is the only copy that holds it: it is no longer
    /// restored.
    pub fn adopt_vector_key(
        &mut self,
        seeds: &[SeedRecord],
        key: &[u8],
        floor: u32,
    ) -> Result<Option<u32>, RotationError> {
        self.adopt_vector_key_found(seeds, key, floor, None, false)
    }

    /// [`Self::adopt_vector_key`], with the number of `key` found before,
    /// away from the window ([`VaultData::search_vector_key`]): checked by
    /// making that one key rather than searched for again. A search that
    /// found none refuses at once.
    pub fn adopt_vector_key_found(
        &mut self,
        seeds: &[SeedRecord],
        key: &[u8],
        floor: u32,
        found: Option<&KeySearch>,
        own_move: bool,
    ) -> Result<Option<u32>, RotationError> {
        let WalletRecord {
            label,
            kind,
            source,
            ..
        } = self;
        let label = label.clone();
        let WalletKind::Programmatic {
            protocol:
                Protocol::Vector {
                    scheme,
                    next_pubkey,
                    next_secret,
                    phrase,
                    ..
                },
            authority: Authority::Held { secret, next_leaf },
            ..
        } = kind
        else {
            return Err(RotationError::NotHeldHere(label));
        };
        let Some(phrase) = phrase.as_mut() else {
            return Err(RotationError::OtherKey(label));
        };
        let (tree, sub) = key_tree(&label, phrase, source.as_ref(), seeds)?;
        let (current, _) = tree_key(&tree, *scheme, sub, phrase.index)?;
        if current == key {
            *next_leaf = (*next_leaf).max(floor);
            if own_move {
                phrase.restored = false;
            }
            return Ok(None);
        }
        let upto = phrase.index.saturating_add(PHRASE_SEARCH_AHEAD);
        let index = match found {
            Some(KeySearch::NotFound { searched }) => {
                return Err(VectorError::NotFromPhrase {
                    searched: *searched,
                }
                .into())
            }
            Some(KeySearch::At(index)) if tree_key(&tree, *scheme, sub, *index)?.0 == key => *index,
            Some(KeySearch::At(_) | KeySearch::Current) | None => {
                find_tree_key(&tree, *scheme, sub, key, upto)?
            }
        };
        let (_, seed) = tree_key(&tree, *scheme, sub, index)?;
        let expected = own_move
            && index == phrase.index.saturating_add(1)
            && next_secret.is_some()
            && next_pubkey.as_ref().is_some_and(|next| next.0 == key);
        *secret = SecretBytes(seed.to_vec());
        *next_leaf = floor;
        *next_pubkey = None;
        *next_secret = None;
        phrase.index = index;
        phrase.restored = !expected;
        Ok(Some(index))
    }

    /// The next public key a rotating `Verify` of this wallet names,
    /// when one was made here or given by the device that holds the key.
    pub fn vector_next_pubkey(&self) -> Option<&[u8]> {
        match &self.kind {
            WalletKind::Programmatic {
                protocol:
                    Protocol::Vector {
                        next_pubkey: Some(key),
                        ..
                    },
                ..
            } => Some(&key.0),
            _ => None,
        }
    }

    /// The next public key, when this device made it and holds its seed.
    /// Only a rotation into this key is signed here.
    pub fn vector_prepared_next_key(&self) -> Option<&[u8]> {
        match &self.kind {
            WalletKind::Programmatic {
                protocol:
                    Protocol::Vector {
                        next_pubkey: Some(key),
                        next_secret: Some(_),
                        ..
                    },
                authority: Authority::Held { .. },
                ..
            } => Some(&key.0),
            _ => None,
        }
    }

    /// Make the next key of a hash-based key kept here, and keep its seed
    /// until the rotation lands. `seeds` are the vault's accounts: a wallet
    /// made from one makes its next key from that account's seed.
    pub fn prepare_vector_next_key(&mut self, seeds: &[SeedRecord]) -> Result<(), RotationError> {
        let WalletRecord {
            label,
            kind,
            source,
            ..
        } = self;
        let label = label.clone();
        let WalletKind::Programmatic {
            protocol:
                Protocol::Vector {
                    scheme,
                    next_pubkey,
                    next_secret,
                    phrase,
                    ..
                },
            authority: Authority::Held { .. },
            ..
        } = kind
        else {
            return Err(RotationError::NotHeldHere(label));
        };
        if !scheme.is_stateful() {
            return Err(RotationError::KeepsItsKey(scheme.label()));
        }
        if next_secret.is_some() {
            return Err(RotationError::AlreadyPrepared(label));
        }
        // A key made from a phrase, its own or its account's, moves to the
        // tree's next key, so that it can be made again.
        let (public, secret) = match phrase {
            Some(phrase) => {
                let (tree, sub) = key_tree(&label, phrase, source.as_ref(), seeds)?;
                let (public, seed) = tree_key(&tree, *scheme, sub, phrase.index.saturating_add(1))?;
                (public, seed.to_vec())
            }
            None => new_rotating_key(*scheme).ok_or(RotationError::NotHeldHere(label))?,
        };
        *next_pubkey = Some(PublicBytes(public));
        *next_secret = Some(SecretBytes(secret));
        Ok(())
    }

    /// Take the next public key that the device holding this wallet's key
    /// made. A wallet whose key is kept here makes its own, and is refused.
    pub fn accept_vector_next_pubkey(&mut self, key: Vec<u8>) -> Result<(), RotationError> {
        let label = self.label.clone();
        match &mut self.kind {
            WalletKind::Programmatic {
                protocol: Protocol::Vector { next_pubkey, .. },
                authority: Authority::Outside,
                ..
            } => {
                *next_pubkey = Some(PublicBytes(key));
                Ok(())
            }
            _ => Err(RotationError::NotHeldHere(label)),
        }
    }

    /// Forget the next key, and its seed when this device made it.
    pub fn clear_vector_next_key(&mut self) {
        if let WalletKind::Programmatic {
            protocol:
                Protocol::Vector {
                    next_pubkey,
                    next_secret,
                    ..
                },
            ..
        } = &mut self.kind
        {
            *next_pubkey = None;
            *next_secret = None;
        }
    }

    /// Replace the key kept here by the next one, now that the account holds
    /// `current` on chain. A key made from a recovery phrase comes in
    /// restored unless `fresh`: this device's own signature moved the
    /// account there ([`fresh_after_move`](super::moves::fresh_after_move)).
    pub fn install_vector_next_secret(
        &mut self,
        current: &[u8],
        fresh: bool,
    ) -> Result<(), RotationError> {
        let label = self.label.clone();
        let WalletKind::Programmatic {
            protocol:
                Protocol::Vector {
                    next_pubkey,
                    next_secret,
                    retired_secret,
                    phrase,
                    ..
                },
            authority: Authority::Held { secret, next_leaf },
            ..
        } = &mut self.kind
        else {
            return Err(RotationError::NotHeldHere(label));
        };
        let (Some(public), Some(_)) = (next_pubkey.as_ref(), next_secret.as_ref()) else {
            return Err(RotationError::NothingPending(label));
        };
        if public.0 != current {
            return Err(RotationError::NotLanded(label));
        }
        let next = next_secret.take().expect("checked above");
        let before = std::mem::replace(secret, next);
        match phrase {
            // The phrase makes the key before again, so nothing is kept.
            Some(phrase) => {
                phrase.index = phrase.index.saturating_add(1);
                phrase.restored = !fresh;
            }
            None => *retired_secret = Some(before),
        }
        *next_pubkey = None;
        *next_leaf = 0;
        Ok(())
    }
}

/// The wallet a next public key of the scheme `verifier` checks, scanned
/// from the device that holds the key, belongs to: the only Vector wallet of
/// that scheme whose key is on another device, or the one the app acts as.
pub fn next_key_target(
    wallets: &[WalletRecord],
    selected: Option<WalletId>,
    verifier: &[u8; 32],
    key: &[u8],
) -> Result<WalletId, RotationError> {
    let scheme = SchemeId::from_verifier(&solana_pubkey::Pubkey::new_from_array(*verifier))
        .ok_or(RotationError::UnknownScheme)?;
    if !scheme.is_stateful() {
        return Err(RotationError::KeepsItsKey(scheme.label()));
    }
    if key.len() != scheme.key_len() {
        return Err(RotationError::KeyLength {
            scheme: scheme.label(),
            expected: scheme.key_len(),
            found: key.len(),
        });
    }
    let candidates: Vec<WalletId> = wallets
        .iter()
        .filter(|wallet| {
            wallet.kind.vector_settings().is_some_and(|settings| {
                settings.scheme == scheme && matches!(settings.authority, Authority::Outside)
            })
        })
        .map(|wallet| wallet.id)
        .collect();
    match candidates.as_slice() {
        [] => Err(RotationError::NoWallet(scheme.label())),
        [one] => Ok(*one),
        _ => selected
            .filter(|id| candidates.contains(id))
            .ok_or(RotationError::Choose(scheme.label())),
    }
}

impl VaultData {
    /// Store a next public key scanned from the device that holds a wallet's
    /// key, on the wallet it belongs to. Answers that wallet's label.
    pub fn accept_next_public_key(
        &mut self,
        verifier: &[u8; 32],
        key: Vec<u8>,
    ) -> Result<String, RotationError> {
        let id = next_key_target(&self.wallets, self.acting_wallet(), verifier, &key)?;
        let wallet = self.vector_wallet_mut(id)?;
        wallet.accept_vector_next_pubkey(key)?;
        Ok(wallet.label.clone())
    }

    /// Make the next key of the wallet `id`'s hash-based key, from its
    /// account's seed when it was made from one.
    pub fn prepare_vector_next_key(&mut self, id: WalletId) -> Result<(), RotationError> {
        let VaultData { wallets, seeds, .. } = self;
        wallets
            .iter_mut()
            .find(|wallet| wallet.id == id)
            .ok_or(RotationError::NoSuchWallet)?
            .prepare_vector_next_key(seeds)
    }

    /// Take `key` as the key the account of the wallet `id` holds now: see
    /// [`WalletRecord::adopt_vector_key`].
    pub fn adopt_vector_key(
        &mut self,
        id: WalletId,
        key: &[u8],
        floor: u32,
    ) -> Result<Option<u32>, RotationError> {
        self.adopt_vector_key_found(id, key, floor, None, false)
    }

    /// [`Self::adopt_vector_key`] with what [`Self::search_vector_key`]
    /// found: see [`WalletRecord::adopt_vector_key_found`].
    pub fn adopt_vector_key_found(
        &mut self,
        id: WalletId,
        key: &[u8],
        floor: u32,
        found: Option<&KeySearch>,
        own_move: bool,
    ) -> Result<Option<u32>, RotationError> {
        let VaultData { wallets, seeds, .. } = self;
        wallets
            .iter_mut()
            .find(|wallet| wallet.id == id)
            .ok_or(RotationError::NoSuchWallet)?
            .adopt_vector_key_found(seeds, key, floor, found, own_move)
    }

    /// Which key made from the phrase of the wallet whose account is
    /// `account` is `key`, as [`WalletRecord::adopt_vector_key`] would look
    /// for it, changing nothing. Every key tried is made, an XMSS key in
    /// about 40 ms in a release build on a desktop, so call this on a copy
    /// of the vault away from the window and hand what it found to the
    /// adoption. `None` when no wallet here is of that account, or it has no
    /// phrase: the adoption says why.
    pub fn search_vector_key(&self, account: &Pubkey, key: &[u8]) -> Option<KeySearch> {
        let wallet = self
            .wallets
            .iter()
            .find(|wallet| wallet.vector_account() == Some(*account))?;
        let label = wallet.label.clone();
        let phrase = wallet.vector_phrase()?;
        let scheme = wallet.kind.vector_settings()?.scheme;
        let (tree, sub) = key_tree(&label, phrase, wallet.source.as_ref(), &self.seeds).ok()?;
        if tree_key(&tree, scheme, sub, phrase.index).ok()?.0 == key {
            return Some(KeySearch::Current);
        }
        let upto = phrase.index.saturating_add(PHRASE_SEARCH_AHEAD);
        Some(match find_tree_key(&tree, scheme, sub, key, upto) {
            Ok(index) => KeySearch::At(index),
            Err(_) => KeySearch::NotFound { searched: upto },
        })
    }

    /// The wallet `id`, to change.
    pub fn vector_wallet_mut(&mut self, id: WalletId) -> Result<&mut WalletRecord, RotationError> {
        self.wallets
            .iter_mut()
            .find(|wallet| wallet.id == id)
            .ok_or(RotationError::NoSuchWallet)
    }
}
