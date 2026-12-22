//! What a hash-based key has signed, kept so that no part of it signs
//! twice.
//!
//! An XMSS key signs once per leaf. Signing two messages with one leaf
//! gives the key away. The chain refuses an XMSS leaf below the account's `next_leaf`,
//! which protects what has landed, but not two signatures made off chain
//! before either lands. So what is about to sign is recorded before it signs:
//!
//! The leaf is reserved in a mark in a small file of its own, outside the
//! vault, that only rises, and then in the record's `next_leaf`, in the
//! vault. The mark is written and synced first, the vault second, and only
//! then may the key sign. When a write fails nothing is signed, and the
//! counters in memory stay where they were moved: a leaf can be skipped,
//! never reused.
//!
//! A leaf is spent for the key, whichever account it signed for: one key can
//! come to sign for two accounts, when an account was moved to it or the
//! same words made a wallet under another Vector program. So a mark is kept
//! under the account and the key, and a key signs from the highest of its
//! marks under any account ([`LeafMarks::lowest_unused`]). A key that
//! replaces another starts at its own first leaf only when it never signed.
//!
//! The same file keeps, for each XMSS account, where its nonce may be. Only
//! this device signs for the account, so the nonce is the one it last signed
//! at, or one of the digests it signed there, whichever landed. That is what
//! a rotation is signed at when this device cannot read the chain, and a
//! rotation's own digests say when it has landed.
//!
//! What this cannot defend against is a copy of the whole data directory,
//! marks included, restored and used to sign again before the first
//! signature lands.

use super::held::local_vector_keys;
use super::moves::fresh_after_move;
use crate::error::VaultError;
use crate::ids::WalletId;
use crate::keys::signer::WalletSigner;
use crate::transport::protocol::{
    AccountState, KeyRotation, MoveProof, RotationSignature, MAX_ROTATION_NONCES,
};
use crate::wallets::record::{Authority, Protocol, WalletKind, WalletRecord};
use crate::wallets::relay::{
    refuse_handover, refuse_moved, sign_authorizations_in, to_sign_now, xmss_leaf_named,
    AuthContext, VectorContext,
};
use crate::wallets::vault::Vault;
use crate::wallets::vector::{
    commitment, SchemeId, VectorKey, VectorSigner, XmssRetryCache, XMSS_FORCE_ROTATE_USED,
    XMSS_LEAVES, XMSS_RECOVERY_FROM, XMSS_RECOVERY_LEAVES, XMSS_SALT_LEN,
};
use serde::{Deserialize, Serialize};
use sha2::{Digest as _, Sha256};
use solana_pubkey::Pubkey;
use std::collections::BTreeMap;
use thiserror::Error;
use wallet_vault::store::{check_saveable, load_json_or_block, LoadProblem, VaultStore};

/// Leaves passed over when a key's mark is missing but its record says it
/// has signed. The record may be an older copy of the vault, so the leaves
/// just after it may have signed already.
pub const LEAVES_SKIPPED_WITHOUT_MARK: u32 = 16;

/// Where the leaf floors of a press of Sign came from.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FloorsFrom {
    /// Read from the chain for this press.
    Chain,
    /// Told by a context note, or read earlier. A floor above this device's
    /// own count is not taken: see [`LeafError::FloorPastOwnCount`].
    Note,
}

/// What a leaf is reserved to sign.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LeafFor {
    /// A move of the account to the next key this device made.
    Rotation,
    /// Anything that keeps the key. Signed only below
    /// [`XMSS_FORCE_ROTATE_USED`]: the leaves above it are kept for the
    /// rotation, so a key can always move on, whatever the floor it is told.
    Other,
}

// A rotation may sign at every nonce it may be at, one leaf each, and the
// leaves kept for it, below those kept for recovery, have to cover that.
const _: () =
    assert!((XMSS_RECOVERY_FROM - XMSS_FORCE_ROTATE_USED) as usize >= MAX_ROTATION_NONCES);

/// The marks as stored, each under its account and the hash of its key.
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct Marks {
    /// XMSS: the lowest leaf not yet reserved.
    #[serde(default)]
    leaves: BTreeMap<String, u32>,
    /// XMSS: where each account's nonce may be, by address.
    #[serde(default)]
    trails: BTreeMap<String, Trail>,
    /// XMSS: a move to the next key that was signed and may not have
    /// landed, by address.
    #[serde(default)]
    rotations: BTreeMap<String, Rotation>,
    /// XMSS: how many of the leaves kept for recovery a key has signed
    /// with here, by account and key as `leaves` is. It only rises, and
    /// stays when the rotation it signed is settled or replaced: the key
    /// may come back, and its leaves are as used as they were.
    #[serde(default)]
    recovery: BTreeMap<String, u32>,
    /// XMSS: the last leaf a key signed with that the transaction named,
    /// with the message and the salt, by account and key as `leaves` is. The
    /// same message signs again with them, after a restart too.
    #[serde(default)]
    named: BTreeMap<String, NamedUse>,
    /// XMSS: each signature made here that moves an account to its next
    /// key, by address: what tells, once a move landed, whether it was
    /// this device's signature or another copy's ([`super::moves`]). Only
    /// the last [`MOVES_KEPT`] of an account are kept.
    #[serde(default)]
    moves: BTreeMap<String, Vec<OwnMove>>,
}

/// The most signatures that move one account on that are kept: far more
/// than the nonces one rotation is signed at.
pub(super) const MOVES_KEPT: usize = 64;

/// One signature made here that moves an account to `key`: the SHA-256 of
/// each, in hex.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct OwnMove {
    key: String,
    signature: String,
}

/// One XMSS signature at a leaf the transaction named. In hex.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct NamedUse {
    leaf: u32,
    digest: String,
    salt: String,
}

/// The nonces an account may be at: the one this device last signed at, and
/// every digest it signed there or since. In hex.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct Trail {
    root: String,
    possible: Vec<String>,
}

/// A rotation signed here: the key it moves to, the digest of each
/// signature, which becomes the account's nonce when that one lands, and
/// the signatures themselves, so that showing it again spends no leaf.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct Rotation {
    next_key: String,
    digests: Vec<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    signed: Vec<SignedAt>,
}

/// One signature of a rotation, at the nonce it was made at. In hex.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct SignedAt {
    nonce: String,
    signature: String,
}

/// Where the marks of `key`, the key that signs for `account` now, are kept:
/// under the account and the SHA-256 of the key as its holder has it.
fn mark_id(account: &Pubkey, key: &[u8]) -> String {
    format!("{account}:{}", hex::encode(Sha256::digest(key)))
}

/// The highest of what `marks` keeps for `key`, under any account.
fn highest_of_key(marks: &BTreeMap<String, u32>, key: &[u8]) -> Option<u32> {
    let key = hex::encode(Sha256::digest(key));
    marks
        .iter()
        .filter(|(id, _)| id.rsplit_once(':').is_some_and(|(_, of)| of == key))
        .map(|(_, mark)| *mark)
        .max()
}

/// The marks of this device's hash-based keys, in a store of their own.
pub struct LeafMarks<S: VaultStore> {
    store: S,
    marks: Marks,
    problem: Option<LoadProblem>,
}

impl<S: VaultStore> LeafMarks<S> {
    /// Open the marks. Marks that cannot be read are not replaced: an
    /// empty record would let a used leaf sign again, so every save, and so
    /// every hash-based signature, is refused until the file reads again.
    pub fn open(store: S) -> Self {
        let (marks, problem) = load_json_or_block(&store, "record of used signing leaves");
        Self {
            store,
            marks,
            problem,
        }
    }

    /// Set when the stored marks could not be read at startup.
    pub fn load_problem(&self) -> Option<&LoadProblem> {
        self.problem.as_ref()
    }

    /// The lowest leaf of `key` not yet reserved for `account`, when there
    /// is a mark. It says what of the account's leaves were signed here, not
    /// what the key may sign with: [`Self::lowest_unused`] does.
    pub fn next_leaf(&self, account: &Pubkey, key: &[u8]) -> Option<u32> {
        self.marks.leaves.get(&mark_id(account, key)).copied()
    }

    /// The lowest leaf of `key` not yet reserved for any account, when
    /// there is a mark: what it may sign with next.
    pub fn lowest_unused(&self, key: &[u8]) -> Option<u32> {
        highest_of_key(&self.marks.leaves, key)
    }

    /// Move the mark of `key` up to `next`, and save. A mark never goes
    /// down. When the save fails the mark stays raised in memory.
    pub(super) fn raise(
        &mut self,
        account: &Pubkey,
        key: &[u8],
        next: u32,
    ) -> Result<(), VaultError> {
        let mark = self.marks.leaves.entry(mark_id(account, key)).or_insert(0);
        *mark = (*mark).max(next);
        self.save()
    }

    /// The salt `key` signed `digest` with at `leaf`, when that is the last
    /// named leaf it signed with.
    fn named_use(
        &self,
        account: &Pubkey,
        key: &[u8],
        leaf: u32,
        digest: &[u8; 32],
    ) -> Option<[u8; XMSS_SALT_LEN]> {
        let used = self.marks.named.get(&mark_id(account, key))?;
        if used.leaf != leaf || used.digest != hex::encode(digest) {
            return None;
        }
        hex::decode(&used.salt).ok()?.try_into().ok()
    }

    /// `key` signs `digest` at `leaf` with `salt`: the mark moves past the
    /// leaf, and what it signs is kept, then saved. When the save fails both
    /// stay in memory: the leaf is skipped, never reused.
    fn note_named(
        &mut self,
        account: &Pubkey,
        key: &[u8],
        leaf: u32,
        digest: &[u8; 32],
        salt: &[u8; XMSS_SALT_LEN],
    ) -> Result<(), VaultError> {
        let id = mark_id(account, key);
        let mark = self.marks.leaves.entry(id.clone()).or_insert(0);
        *mark = (*mark).max(leaf.saturating_add(1));
        self.marks.named.insert(
            id,
            NamedUse {
                leaf,
                digest: hex::encode(digest),
                salt: hex::encode(salt),
            },
        );
        self.save()
    }

    /// How many of the leaves kept for recovery `key` has signed with here,
    /// for any account. Each is taken below the last, so the highest count
    /// covers them all.
    pub fn recovery_used(&self, key: &[u8]) -> u32 {
        highest_of_key(&self.marks.recovery, key).unwrap_or(0)
    }

    /// Count `used` of the leaves kept for recovery as used by `key`, now
    /// for `account`, and save. The count never goes down. When the save
    /// fails it stays raised in memory.
    fn raise_recovery(
        &mut self,
        account: &Pubkey,
        key: &[u8],
        used: u32,
    ) -> Result<(), VaultError> {
        let mark = self
            .marks
            .recovery
            .entry(mark_id(account, key))
            .or_insert(0);
        *mark = (*mark).max(used);
        self.save()
    }

    /// The rotation of `account` signed here that may not have landed, with
    /// every signature kept of it, for showing again. Nothing is signed.
    /// `None` when there is none, or it was only recorded and never signed.
    pub fn kept_rotation(&self, account: &Pubkey) -> Option<KeyRotation> {
        let rotation = self.marks.rotations.get(&account.to_string())?;
        let mut signed: Vec<RotationSignature> = rotation
            .signed
            .iter()
            .filter_map(|signed| {
                Some(RotationSignature {
                    nonce: unhex(&signed.nonce)?,
                    signature: hex::decode(&signed.signature).ok()?,
                })
            })
            .collect();
        if signed.is_empty() {
            return None;
        }
        // The newest are the ones the account may still be at.
        let over = signed.len().saturating_sub(MAX_ROTATION_NONCES);
        signed.drain(..over);
        Some(KeyRotation {
            account: account.to_bytes(),
            verifier: SchemeId::Xmss.verifier().to_bytes(),
            next_key: hex::decode(&rotation.next_key).ok()?,
            signed,
        })
    }

    /// Every rotation [`Self::kept_rotation`] would show.
    pub fn kept_rotations(&self) -> Vec<KeyRotation> {
        self.marks
            .rotations
            .keys()
            .filter_map(|account| self.kept_rotation(&account.parse().ok()?))
            .collect()
    }

    /// The nonces `account` may be at, the last one it was seen at first.
    /// Empty when this device has not signed for it.
    pub fn possible_nonces(&self, account: &Pubkey) -> Vec<[u8; 32]> {
        self.marks
            .trails
            .get(&account.to_string())
            .map(|trail| trail.possible.iter().filter_map(|hex| unhex(hex)).collect())
            .unwrap_or_default()
    }

    /// The digests of the rotation signed here for `account`, while it may
    /// not have landed.
    pub fn rotation_digests(&self, account: &Pubkey) -> Vec<[u8; 32]> {
        self.marks
            .rotations
            .get(&account.to_string())
            .map(|rotation| {
                rotation
                    .digests
                    .iter()
                    .filter_map(|hex| unhex(hex))
                    .collect()
            })
            .unwrap_or_default()
    }

    /// `account` is at `nonce`, as the chain says, so nothing signed at
    /// another nonce can land before it.
    pub(super) fn reset_trail(
        &mut self,
        account: &Pubkey,
        nonce: &[u8; 32],
    ) -> Result<(), VaultError> {
        let nonce = hex::encode(nonce);
        self.marks.trails.insert(
            account.to_string(),
            Trail {
                root: nonce.clone(),
                possible: vec![nonce],
            },
        );
        self.save()
    }

    /// The key a rotation signed here moves `account` to, while it may not
    /// have landed.
    pub fn pending_rotation(&self, account: &Pubkey) -> Option<Vec<u8>> {
        let rotation = self.marks.rotations.get(&account.to_string())?;
        hex::decode(&rotation.next_key).ok()
    }

    /// Each rotation signed here that may not have landed: the account, and the key
    /// it moves to.
    pub fn pending_rotations(&self) -> Vec<(Pubkey, Vec<u8>)> {
        self.marks
            .rotations
            .iter()
            .filter_map(|(account, rotation)| {
                let account = account.parse().ok()?;
                Some((account, hex::decode(&rotation.next_key).ok()?))
            })
            .collect()
    }

    /// `account`'s key signed `digest` at `nonce`. Saved before it signs.
    pub(super) fn note_signed(
        &mut self,
        account: &Pubkey,
        nonce: &[u8; 32],
        digest: &[u8; 32],
    ) -> Result<(), VaultError> {
        let (nonce, digest) = (hex::encode(nonce), hex::encode(digest));
        let trail = self
            .marks
            .trails
            .entry(account.to_string())
            .or_insert_with(|| Trail {
                root: nonce.clone(),
                possible: vec![nonce.clone()],
            });
        // At a nonce after the last one, what was signed before it is void,
        // or has landed and led here.
        if trail.root != nonce {
            *trail = Trail {
                root: nonce.clone(),
                possible: vec![nonce],
            };
        }
        if !trail.possible.contains(&digest) {
            trail.possible.push(digest);
        }
        self.save()
    }

    /// A rotation of `account` into `next_key` is about to be signed, with
    /// these digests. Saved before it signs.
    pub(super) fn note_rotation(
        &mut self,
        account: &Pubkey,
        next_key: &[u8],
        digests: &[[u8; 32]],
    ) -> Result<(), VaultError> {
        let id = account.to_string();
        let next_key = hex::encode(next_key);
        let rotation = self
            .marks
            .rotations
            .entry(id.clone())
            .or_insert_with(|| Rotation {
                next_key: next_key.clone(),
                digests: Vec::new(),
                signed: Vec::new(),
            });
        if rotation.next_key != next_key {
            *rotation = Rotation {
                next_key,
                digests: Vec::new(),
                signed: Vec::new(),
            };
        }
        for digest in digests.iter().map(hex::encode) {
            if !rotation.digests.contains(&digest) {
                rotation.digests.push(digest);
            }
        }
        // A rotation may land too, so the account may be at its digests.
        if let Some(trail) = self.marks.trails.get_mut(&id) {
            for digest in digests.iter().map(hex::encode) {
                if !trail.possible.contains(&digest) {
                    trail.possible.push(digest);
                }
            }
        }
        self.save()
    }

    /// The signature of the rotation of `account` into `next_key` made here
    /// at `nonce`, when there is one.
    pub fn rotation_signature(
        &self,
        account: &Pubkey,
        next_key: &[u8],
        nonce: &[u8; 32],
    ) -> Option<Vec<u8>> {
        let rotation = self.marks.rotations.get(&account.to_string())?;
        if rotation.next_key != hex::encode(next_key) {
            return None;
        }
        let nonce = hex::encode(nonce);
        rotation
            .signed
            .iter()
            .find(|signed| signed.nonce == nonce)
            .and_then(|signed| hex::decode(&signed.signature).ok())
    }

    /// Keep the signature of the rotation of `account` into `next_key` made
    /// at `nonce`, recorded first with [`Self::note_rotation`].
    pub(super) fn keep_rotation_signature(
        &mut self,
        account: &Pubkey,
        next_key: &[u8],
        nonce: &[u8; 32],
        signature: &[u8],
    ) -> Result<(), VaultError> {
        let Some(rotation) = self.marks.rotations.get_mut(&account.to_string()) else {
            return Err(VaultError::Serde(
                "the rotation was not recorded before it was signed".into(),
            ));
        };
        if rotation.next_key != hex::encode(next_key) {
            return Err(VaultError::Serde(
                "the rotation recorded is to another key".into(),
            ));
        }
        let nonce = hex::encode(nonce);
        rotation.signed.retain(|signed| signed.nonce != nonce);
        rotation.signed.push(SignedAt {
            nonce,
            signature: hex::encode(signature),
        });
        self.save()
    }

    /// This device signed `signature`, which moves `account` to `key`. Saved
    /// before the signature leaves this device.
    pub(super) fn note_move(
        &mut self,
        account: &Pubkey,
        key: &[u8],
        signature: &[u8],
    ) -> Result<(), VaultError> {
        let made = OwnMove {
            key: hex::encode(Sha256::digest(key)),
            signature: hex::encode(Sha256::digest(signature)),
        };
        let moves = self.marks.moves.entry(account.to_string()).or_default();
        if moves.contains(&made) {
            return Ok(());
        }
        moves.push(made);
        let over = moves.len().saturating_sub(MOVES_KEPT);
        moves.drain(..over);
        self.save()
    }

    /// Whether a signature whose SHA-256 is `signature_sha256`, moving
    /// `account` to `key`, was made here.
    pub fn moved_here(&self, account: &Pubkey, key: &[u8], signature_sha256: &[u8; 32]) -> bool {
        let made = OwnMove {
            key: hex::encode(Sha256::digest(key)),
            signature: hex::encode(signature_sha256),
        };
        self.marks
            .moves
            .get(&account.to_string())
            .is_some_and(|moves| moves.contains(&made))
    }

    /// The key `account` moved to by the rotation signed here, when the
    /// account holds `key` and that is the rotation's next key. The move
    /// takes two transactions, and the second leaves a nonce no one can
    /// tell in advance, so the key the account holds is what shows it
    /// landed. `None` without a key read: [`Self::rotation_landed`] then.
    pub fn rotation_landed_holding(
        &self,
        account: &Pubkey,
        nonce: &[u8; 32],
        key: Option<&[u8]>,
    ) -> Option<Vec<u8>> {
        let rotation = self.marks.rotations.get(&account.to_string())?;
        let next = hex::decode(&rotation.next_key).ok()?;
        if key == Some(next.as_slice()) {
            return Some(next);
        }
        self.rotation_landed(account, nonce)
    }

    /// The key `account` moved to, when `nonce` is the digest of a rotation
    /// signed here, as the protocol before `Migrate` rotated keys left it.
    pub fn rotation_landed(&self, account: &Pubkey, nonce: &[u8; 32]) -> Option<Vec<u8>> {
        let rotation = self.marks.rotations.get(&account.to_string())?;
        rotation
            .digests
            .contains(&hex::encode(nonce))
            .then(|| hex::decode(&rotation.next_key).ok())
            .flatten()
    }

    /// The rotation of `account` landed and left it at `nonce`.
    pub(super) fn settle_rotation(
        &mut self,
        account: &Pubkey,
        nonce: &[u8; 32],
    ) -> Result<(), VaultError> {
        let id = account.to_string();
        self.marks.rotations.remove(&id);
        let nonce = hex::encode(nonce);
        self.marks.trails.insert(
            id,
            Trail {
                root: nonce.clone(),
                possible: vec![nonce],
            },
        );
        self.save()
    }

    fn save(&mut self) -> Result<(), VaultError> {
        check_saveable(&self.problem)?;
        let json =
            serde_json::to_vec_pretty(&self.marks).map_err(|e| VaultError::Serde(e.to_string()))?;
        self.store.save(&json)
    }
}

fn unhex(text: &str) -> Option<[u8; 32]> {
    hex::decode(text).ok()?.try_into().ok()
}

/// What a hash-based key may sign with now.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Reserved {
    pub leaf: u32,
    /// The salt to sign with, when it was chosen before signing.
    pub salt: Option<[u8; XMSS_SALT_LEN]>,
    /// The mark was missing, so leaves were passed over. Worth telling the
    /// user, since it uses up the key faster.
    pub skipped: bool,
}

#[derive(Debug, Error)]
pub enum LeafError {
    #[error("Unlock the vault first.")]
    Locked,
    #[error("That wallet is not on this device.")]
    NoWallet,
    #[error("{0} does not keep a hash-based key here.")]
    NotStateful(String),
    #[error("Every leaf of the key of {0} is used. It cannot sign again.")]
    Exhausted(String),
    #[error("The leaf to sign with could not be recorded, so nothing was signed. {0}")]
    Mark(VaultError),
    #[error("The vault could not be saved after a leaf was recorded, so nothing was signed. {0}")]
    Vault(VaultError),
    /// Said only where the device cannot read the chain: online, Rotate
    /// key reads the account first ([`super::sign_rotation_from_read`]).
    #[error("{0} has not signed a transaction on this device yet, so this device does not know its nonce. Scan its account state from the online device on Review and Sign first, or sign one transaction for it, then rotate.")]
    NoTrail(String),
    /// A restored wallet that has been shown no account state: it rotates
    /// only at a nonce read from the chain. Said only where the device
    /// cannot read the chain, as [`Self::NoTrail`] is.
    #[error("{0} was restored from its recovery phrase, so it moves to its next key only at the nonce the chain has now. Scan its account state from the online device on Review and Sign first, then press Rotate key.")]
    RestoredNoState(String),
    /// `read_here`: this press read the accounts from the chain
    /// ([`FloorsFrom::Chain`]), so this device can read the account for
    /// Rotate key too, and has no state to scan.
    #[error("{label} was restored from its recovery phrase. A lost copy may have signed with leaves of its current key that the chain has not seen, so it signs nothing until it has moved to its next key: {}", if *read_here { "press Rotate key in its Settings on Wallets. This device reads the account's state from the node first." } else { "scan its account state from the online device on Review and Sign, then press Rotate key in its Settings." })]
    RestoredMustRotate { label: String, read_here: bool },
    #[error("{0} has used all but the last few leaves of its key. Those are kept for moving to its next key, so it signs nothing else: Rotate key on its row.")]
    MustRotate(String),
    #[error("{0} has signed with every leaf of its key that this device may use. The last {XMSS_RECOVERY_LEAVES} are kept for a wallet restored from its recovery phrase. If a rotation signed here is still waiting, send it again. Otherwise add the wallet again from its recovery phrase on a device that has never held it, and rotate from there.")]
    KeptForRecovery(String),
    #[error("{0} has used every leaf kept for recovering it, or the chain says they are used. Signing again would use a leaf twice, which gives the key away, so nothing more is signed for it here. Do not type its recovery phrase into another device to get out of this: a rotation signed here may still land, and the other device would sign the same leaves again, at another nonce. Send the rotations kept here again instead, and check that the node this device reads is the one you trust: the attempts may have gone to nonces a wrong node gave.")]
    RecoverySpent(String),
    #[error("The account of {label} is said to be at leaf {floor} of its key, among the last {XMSS_RECOVERY_LEAVES} kept for moving it on after a restore. No device of this app leaves a key there, so either the key is used up on chain and the account can no longer move, or the node or the device that read it is wrong. Nothing was taken from it: read it again, from a node you trust.")]
    FloorInRecovery { label: String, floor: u32 },
    #[error("The other device says the account of {label} has used {floor} leaves of its key, and a key has only {XMSS_LEAVES}. Nothing was taken from it.")]
    FloorPastKey { label: String, floor: u32 },
    #[error("The other device says {label} has used {floor} leaves of its key, and this device has used {own}. Either another copy of the key has signed, or the other device is wrong. Nothing was signed or recorded. To take its word for it, scan the account state from it, then try again.")]
    FloorPastOwnCount { label: String, floor: u32, own: u32 },
    #[error("The transaction has {label} sign with leaf {named} of its key, and this device has used every leaf below {floor}, or the chain says they are used. Signing it would use a leaf twice, which gives the key away. Nothing was signed or recorded. On the device that built it, open Build for another XMSS leaf on Review and Sign, enter leaf {floor} and press Build for leaf, then bring the transaction and its context note here again.")]
    LeafBelowFloor {
        label: String,
        named: u32,
        floor: u32,
    },
    #[error("The account of {label} moved to its next key, by the rotation signed here or by another copy of its recovery phrase: every copy signs the same move, and the account ends up the same. This device signs with the new key only once it has seen that the signature that landed was its own, or another copy would sign with the same leaves. {} Nothing was signed.", if *read_here { "This device could not read from the node which signature moved it. Open Wallets: its line there reads that again, and moves this device to the new key." } else { "On the online device, open its Settings on Wallets and press Show account state, then scan what it shows on Review and Sign here: with the state comes which signature moved the account, when that device runs this version of Airlock or a later one." })]
    MoveUnseen { label: String, read_here: bool },
    /// A transaction names a leaf this device has used, while a rotation
    /// signed here is waiting: it may be built for the next key.
    #[error("The transaction has {label} sign with a leaf of its key this device has already used, and a rotation of it signed here has not been seen landing. It may have landed: the account then holds its next key, and no context note can say so. Nothing was signed or recorded. On the online device, open its Settings on Wallets and press Show account state, then scan what it shows on Review and Sign here. If the rotation has not landed, send it again before anything else.")]
    RotationMayHaveLanded { label: String },
    #[error("{0}")]
    Rotation(String),
}

/// Record the leaf `wallet`'s XMSS key `signer` signs with, before it signs.
/// `chain_floor` is the account's `next_leaf` on chain, when known, and
/// `purpose` whether what it signs moves the account to its next key.
pub fn reserve<V: VaultStore, M: VaultStore>(
    vault: &mut Vault<V>,
    marks: &mut LeafMarks<M>,
    wallet: WalletId,
    signer: &VectorSigner,
    chain_floor: Option<u32>,
    purpose: LeafFor,
) -> Result<Reserved, LeafError> {
    let key = signer.key();
    let data = vault.data().map_err(|_| LeafError::Locked)?;
    let record = data
        .wallets
        .iter()
        .find(|record| record.id == wallet)
        .ok_or(LeafError::NoWallet)?;
    match record
        .kind
        .vector_settings()
        .map(|settings| settings.scheme)
    {
        Some(SchemeId::Xmss) => reserve_leaf(vault, marks, wallet, &key, chain_floor, purpose),
        _ => Err(LeafError::NotStateful(record.label.clone())),
    }
}

/// Reserve the next leaf of `wallet`'s XMSS key `key`, before it signs.
///
/// The leaf is the highest of the record's `next_leaf`, the key's marks, and
/// the account's `next_leaf` on chain when it is known. Both counters are
/// moved past it and saved before this returns it. Past
/// [`XMSS_FORCE_ROTATE_USED`] only a [`LeafFor::Rotation`] gets a leaf, from
/// [`XMSS_RECOVERY_FROM`] nothing does (see [`reserve_recovery_leaf`]), and
/// a refusal records nothing.
pub fn reserve_leaf<V: VaultStore, M: VaultStore>(
    vault: &mut Vault<V>,
    marks: &mut LeafMarks<M>,
    wallet: WalletId,
    key: &[u8],
    chain_floor: Option<u32>,
    purpose: LeafFor,
) -> Result<Reserved, LeafError> {
    let data = vault.data_mut().map_err(|_| LeafError::Locked)?;
    let record = data
        .wallets
        .iter_mut()
        .find(|record| record.id == wallet)
        .ok_or(LeafError::NoWallet)?;
    let label = record.label.clone();
    let account = record.vector_account();
    let (
        Some(account),
        WalletKind::Programmatic {
            protocol: Protocol::Vector { scheme, .. },
            authority: Authority::Held { next_leaf, .. },
            ..
        },
    ) = (account, &mut record.kind)
    else {
        return Err(LeafError::NotStateful(label));
    };
    if *scheme != SchemeId::Xmss {
        return Err(LeafError::NotStateful(label));
    }

    let (floor, skipped) = floor_of(*next_leaf, marks.lowest_unused(key));
    let leaf = floor.max(chain_floor.unwrap_or(0));
    if leaf >= XMSS_LEAVES {
        return Err(LeafError::Exhausted(label));
    }
    if purpose == LeafFor::Other && leaf >= XMSS_FORCE_ROTATE_USED {
        return Err(LeafError::MustRotate(label));
    }
    if leaf >= XMSS_RECOVERY_FROM {
        return Err(LeafError::KeptForRecovery(label));
    }

    marks
        .raise(&account, key, leaf + 1)
        .map_err(LeafError::Mark)?;
    // Not through `Vault::change`, which would put the counter back when the
    // save fails.
    *next_leaf = leaf + 1;
    vault.save().map_err(LeafError::Vault)?;
    Ok(Reserved {
        leaf,
        salt: None,
        skipped,
    })
}

/// The lowest leaf a key may sign with by this device's own count: the
/// higher of the record's counter and the key's mark, and when the mark is
/// missing while the record says leaves were used,
/// [`LEAVES_SKIPPED_WITHOUT_MARK`] past the counter. Answers whether leaves
/// were skipped so.
fn floor_of(counted: u32, mark: Option<u32>) -> (u32, bool) {
    let skipped = mark.is_none() && counted > 0;
    let from_record = if skipped {
        counted.saturating_add(LEAVES_SKIPPED_WITHOUT_MARK)
    } else {
        counted
    };
    (from_record.max(mark.unwrap_or(0)), skipped)
}

/// The lowest leaf the XMSS key this device holds for `account` may sign
/// with, by its own count ([`reserve_leaf`] would start there). `None` when
/// no wallet of `wallets` holds an XMSS key for it here.
///
/// A wrap made on this device names the leaf after the higher of this and
/// the chain's `next_leaf` ([`xmss_keep`](crate::wallets::relay::xmss_keep)),
/// so that the key signs with a leaf it has not used.
pub fn local_leaf_floor<M: VaultStore>(
    wallets: &[WalletRecord],
    marks: &LeafMarks<M>,
    account: &Pubkey,
) -> Option<u32> {
    let record = wallets
        .iter()
        .find(|record| record.vector_account() == Some(*account))?;
    let WalletKind::Programmatic {
        protocol: Protocol::Vector {
            scheme: SchemeId::Xmss,
            ..
        },
        authority: Authority::Held { next_leaf, .. },
        ..
    } = &record.kind
    else {
        return None;
    };
    let key = VectorSigner::from_record(wallets, record.id).ok()?.key();
    Some(floor_of(*next_leaf, marks.lowest_unused(&key)).0)
}

/// Reserve `leaf` of `wallet`'s XMSS key `signer`, the leaf the transaction
/// names, to sign `digest` with, before it signs.
///
/// An XMSS `Verify` that keeps the key names the leaf after the one that
/// signs, so whoever built the transaction chose the leaf. It is signed
/// with only when it is the lowest leaf left: this device's own count
/// ([`floor_of`]), raised to `chain_floor` when `floors` says the chain gave
/// it. A leaf below it may have signed already
/// ([`LeafError::LeafBelowFloor`], which says the leaf to build for); one
/// above it passes leaves over on someone else's word
/// ([`LeafError::FloorPastOwnCount`]). As with [`reserve_leaf`], a floor
/// only a note gave is not taken above this device's own count, and past
/// [`XMSS_FORCE_ROTATE_USED`] nothing that keeps the key is signed: only a
/// transaction that `moves` the account to another key, by a `Migrate`,
/// signs there, and nothing from [`XMSS_RECOVERY_FROM`], which
/// [`reserve_recovery_leaf`] keeps for a restored copy.
///
/// The salt is chosen here, and the leaf, the message and the salt recorded
/// with the mark before this returns: the same message at the same leaf
/// signs again with the same salt, after a restart too, and spends no leaf.
#[allow(clippy::too_many_arguments)]
pub fn reserve_named_leaf<V: VaultStore, M: VaultStore>(
    vault: &mut Vault<V>,
    marks: &mut LeafMarks<M>,
    wallet: WalletId,
    signer: &VectorSigner,
    leaf: u32,
    digest: &[u8; 32],
    chain_floor: Option<u32>,
    floors: FloorsFrom,
    moves: bool,
) -> Result<Reserved, LeafError> {
    let key = signer.key();
    let data = vault.data_mut().map_err(|_| LeafError::Locked)?;
    let record = data
        .wallets
        .iter_mut()
        .find(|record| record.id == wallet)
        .ok_or(LeafError::NoWallet)?;
    let label = record.label.clone();
    let account = record.vector_account();
    let (
        Some(account),
        WalletKind::Programmatic {
            protocol:
                Protocol::Vector {
                    scheme: SchemeId::Xmss,
                    ..
                },
            authority: Authority::Held { next_leaf, .. },
            ..
        },
    ) = (account, &mut record.kind)
    else {
        return Err(LeafError::NotStateful(label));
    };
    // The same message at the same leaf: sign it again as it was.
    if let Some(salt) = marks.named_use(&account, &key, leaf, digest) {
        return Ok(Reserved {
            leaf,
            salt: Some(salt),
            skipped: false,
        });
    }
    let (own, skipped) = floor_of(*next_leaf, marks.lowest_unused(&key));
    let expected = match floors {
        FloorsFrom::Chain => own.max(chain_floor.unwrap_or(0)),
        FloorsFrom::Note => {
            if let Some(floor) = chain_floor.filter(|floor| *floor > own) {
                return Err(LeafError::FloorPastOwnCount { label, floor, own });
            }
            own
        }
    };
    // A rotation signed here may have landed: its move, then the next key's
    // `Initialize`, leave a nonce no note can tie to it, and a transaction
    // built for the account after it names the next key's leaves, which
    // read here as used ones of the current key.
    if leaf < expected
        && matches!(floors, FloorsFrom::Note)
        && marks.marks.rotations.contains_key(&account.to_string())
    {
        return Err(LeafError::RotationMayHaveLanded { label });
    }
    if leaf < expected {
        return Err(LeafError::LeafBelowFloor {
            label,
            named: leaf,
            floor: expected,
        });
    }
    if leaf > expected {
        return Err(LeafError::FloorPastOwnCount {
            label,
            floor: leaf,
            own,
        });
    }
    if leaf >= XMSS_LEAVES {
        return Err(LeafError::Exhausted(label));
    }
    if leaf >= XMSS_RECOVERY_FROM || (leaf >= XMSS_FORCE_ROTATE_USED && !moves) {
        return Err(LeafError::MustRotate(label));
    }
    let salt = signer
        .accepted_salt(leaf, digest)
        .map_err(|err| LeafError::Mark(VaultError::Crypto(err.to_string())))?;
    marks
        .note_named(&account, &key, leaf, digest, &salt)
        .map_err(LeafError::Mark)?;
    // Not through `Vault::change`, which would put the counter back when the
    // save fails.
    *next_leaf = (*next_leaf).max(leaf + 1);
    vault.save().map_err(LeafError::Vault)?;
    Ok(Reserved {
        leaf,
        salt: Some(salt),
        skipped,
    })
}

/// How many more times `wallet`, restored from its recovery phrase, can
/// sign the move to its next key: one leaf kept for recovery each, from the
/// last one down, as far as the lowest leaf the chain still accepts. `None`
/// when the wallet is not a restored XMSS one.
pub fn recovery_attempts_left<V: VaultStore, M: VaultStore>(
    vault: &Vault<V>,
    marks: &LeafMarks<M>,
    wallet: WalletId,
) -> Option<u32> {
    let data = vault.data().ok()?;
    let record = data.wallets.iter().find(|record| record.id == wallet)?;
    if !record.vector_phrase().is_some_and(|phrase| phrase.restored) {
        return None;
    }
    let key = VectorSigner::from_record(&data.wallets, wallet).ok()?.key();
    let used = recovery_spent(record, marks, &key);
    let floor = own_count(record, marks, &key);
    // Leaves from `floor` up are still good, and those from the top down
    // to `XMSS_LEAVES - used` are spent.
    let good = XMSS_LEAVES.saturating_sub(floor.max(XMSS_RECOVERY_FROM));
    Some(good.saturating_sub(used))
}

/// How many of the leaves kept for recovery `record`'s XMSS key `key`, the
/// one it signs with now, has spent here: the higher of what the vault and
/// the leaf marks say. Either file may be lost, or put back from an older
/// copy, on its own; the higher count gives fewer attempts, never a leaf
/// signed again.
pub(super) fn recovery_spent<M: VaultStore>(
    record: &WalletRecord,
    marks: &LeafMarks<M>,
    key: &[u8],
) -> u32 {
    let in_vault = record
        .vector_phrase()
        .map_or(0, |phrase| phrase.recovery_spent_now());
    marks.recovery_used(key).max(in_vault)
}

/// Reserve the next leaf kept for recovery of `wallet`'s XMSS key `key`,
/// before it signs: the last leaf of the key first, then the one below it.
///
/// Only a wallet restored from its recovery phrase gets one. A copy of the
/// key that was lost took its leaves in rising order and never reached
/// these ([`reserve_leaf`]), so they are the ones it cannot have used. Each
/// attempt at moving the account on takes one: when the account's nonce
/// moved before a rotation landed, the next attempt signs with the leaf
/// below. A leaf under the lowest one the chain still accepts is not
/// given, and neither is a fifth.
pub fn reserve_recovery_leaf<V: VaultStore, M: VaultStore>(
    vault: &mut Vault<V>,
    marks: &mut LeafMarks<M>,
    wallet: WalletId,
    key: &[u8],
) -> Result<Reserved, LeafError> {
    let data = vault.data().map_err(|_| LeafError::Locked)?;
    let record = data
        .wallets
        .iter()
        .find(|record| record.id == wallet)
        .ok_or(LeafError::NoWallet)?;
    let label = record.label.clone();
    let restored = record.vector_phrase().is_some_and(|phrase| phrase.restored);
    let xmss = record
        .kind
        .vector_settings()
        .is_some_and(|settings| settings.scheme == SchemeId::Xmss);
    let (Some(account), true, true) = (record.vector_account(), restored, xmss) else {
        return Err(LeafError::NotStateful(label));
    };
    let used = recovery_spent(record, marks, key);
    if used >= XMSS_RECOVERY_LEAVES {
        return Err(LeafError::RecoverySpent(label));
    }
    let leaf = XMSS_LEAVES - 1 - used;
    // What the chain has seen, or a build before this one signed with.
    if leaf < own_count(record, marks, key) {
        return Err(LeafError::RecoverySpent(label));
    }
    // Counted in both files before anything is signed, the vault first. Not
    // through `Vault::change`, which would put the count back when the save
    // fails: a count saved in neither stops here, one saved in one of them
    // costs an attempt.
    let data = vault.data_mut().map_err(|_| LeafError::Locked)?;
    if let Some(phrase) = data
        .wallets
        .iter_mut()
        .find(|record| record.id == wallet)
        .and_then(WalletRecord::vector_phrase_mut)
    {
        phrase.set_recovery_spent_now(used + 1);
    }
    vault.save().map_err(LeafError::Vault)?;
    // The marks may count fewer than the vault: bring them up to it.
    marks
        .raise_recovery(&account, key, used + 1)
        .map_err(LeafError::Mark)?;
    Ok(Reserved {
        leaf,
        salt: None,
        skipped: false,
    })
}

/// The keys of this device that sign for Vector accounts in `wire`, with
/// what each hash-based one signs with recorded first.
///
/// Only an account that signs `wire` now records anything: one whose
/// `Verify` is empty, that is not waiting to sign last, in a transaction
/// whose message `known` holds every signer's nonce for and that its
/// `Verify`s name. An XMSS retry over the same message takes its leaf and
/// salt from `cache` and records nothing new.
///
/// An XMSS `Verify` that keeps the key names the leaf it signs with, and
/// that leaf is signed with only when it is the lowest one left
/// ([`reserve_named_leaf`]). One that moves the account to its next key
/// leaves the leaf to this device ([`reserve`]).
///
/// A leaf floor the chain gave is taken as it is. One that only a note gave
/// is not taken when it is above this device's own count: only this device
/// signs for the account, so its own count is the better word, and a single
/// lying note would otherwise spend every leaf below the floor.
///
/// `signers` are the keys that sign in the same press. The Vector message
/// covers each `Execute`'s signature, so the `Execute`s they are the authority
/// of are signed first, here too: an Ed25519 signature is the same every
/// time, so the digest recorded is the one the press signs.
pub fn keys_to_sign_with<V: VaultStore, M: VaultStore>(
    vault: &mut Vault<V>,
    marks: &mut LeafMarks<M>,
    cache: &XmssRetryCache,
    wire: &[u8],
    signers: &[&dyn WalletSigner],
    known: &[VectorContext],
    floors: FloorsFrom,
) -> Result<Vec<VectorKey>, LeafError> {
    install_landed_rotations(
        vault,
        marks,
        known,
        MoveSeen::Nonce {
            read_here: floors == FloorsFrom::Chain,
        },
    )?;
    let data = vault.data().map_err(|_| LeafError::Locked)?;
    let mut keys = local_vector_keys(&data.wallets);
    let held: Vec<Pubkey> = keys.iter().map(|key| key.account).collect();
    // A wire that cannot be signed records nothing here, and fails to sign.
    let submitted = sign_authorizations_in(wire, signers, &AuthContext { vector: known })
        .map_or_else(|_| wire.to_vec(), |authorized| authorized.wire);
    let now = to_sign_now(&submitted, &held, known);
    for key in &mut keys {
        if !key.signer.scheme().is_stateful() {
            continue;
        }
        let Some(to_sign) = now.get(&key.account) else {
            continue;
        };
        let digest = &to_sign.digest;
        let nonce = known
            .iter()
            .find(|known| known.account == key.account)
            .and_then(|known| known.nonce);
        if let Some(cached) = cache.get(&key.account, digest) {
            key.leaf = Some(cached.leaf);
            key.salt = Some(cached.salt);
            key.reserved_for = Some(*digest);
            continue;
        }
        let record = vault
            .data()
            .map_err(|_| LeafError::Locked)?
            .wallets
            .iter()
            .find(|wallet| wallet.vector_account() == Some(key.account))
            .ok_or(LeafError::NoWallet)?;
        if record.vector_phrase().is_some_and(|phrase| phrase.restored) {
            return Err(LeafError::RestoredMustRotate {
                label: record.label.clone(),
                read_here: floors == FloorsFrom::Chain,
            });
        }
        // What signing would refuse is refused before anything is recorded,
        // so no leaf is spent on it: an account moved to another scheme
        // too.
        refuse_moved(key, &AuthContext { vector: known })
            .map_err(|err| LeafError::Rotation(err.to_string()))?;
        refuse_handover(
            &to_sign.update,
            to_sign.migrates_to.as_ref(),
            key,
            &AuthContext { vector: known },
        )
        .map_err(|err| LeafError::Rotation(err.to_string()))?;
        // A `Migrate` of the account moves it to another key: the leaf that
        // signs it may be one kept for that.
        let moves = to_sign.migrates_to.is_some();
        let purpose = if moves {
            LeafFor::Rotation
        } else {
            LeafFor::Other
        };
        let wallet = record.id;
        let floor = known
            .iter()
            .find(|known| known.account == key.account)
            .map(|known| known.leaf_floor);
        // An XMSS `Verify` carries the leaf after the one it signs with.
        let named = match key.signer.scheme() {
            SchemeId::Xmss => xmss_leaf_named(&to_sign.update),
            SchemeId::Ed25519 | SchemeId::Falcon512 | SchemeId::MlDsa44 | SchemeId::Mayo2 => None,
        };
        if floors == FloorsFrom::Note && key.signer.scheme() == SchemeId::Xmss && named.is_none() {
            let own = own_count(record, marks, &key.signer.key());
            if let Some(floor) = floor.filter(|floor| *floor > own) {
                return Err(LeafError::FloorPastOwnCount {
                    label: record.label.clone(),
                    floor,
                    own,
                });
            }
        }
        let reserved = match named {
            Some(leaf) => reserve_named_leaf(
                vault,
                marks,
                wallet,
                &key.signer,
                leaf,
                digest,
                floor,
                floors,
                moves,
            )?,
            None => reserve(vault, marks, wallet, &key.signer, floor, purpose)?,
        };
        // A move to the next key made here is signed with the salt chosen
        // now, so that its signature is known, and kept, before it leaves:
        // once the move lands, that is what shows it was this device's
        // ([`super::moves`]).
        let next_here = key.next_key.as_deref().filter(|next| {
            let named = commitment(SchemeId::Xmss, next).ok();
            to_sign.migrates_to.as_ref().is_some_and(|(verifier, to)| {
                *verifier == SchemeId::Xmss.verifier()
                    && named.as_ref().map(|n| &n[..]) == Some(&to[..])
            })
        });
        if let (Some(next), Some(salt)) = (next_here, reserved.salt) {
            let signature = key
                .signer
                .sign_leaf_with_salt(reserved.leaf, digest, &salt)
                .map_err(|err| LeafError::Rotation(err.to_string()))?;
            marks
                .note_move(&key.account, next, &signature)
                .map_err(LeafError::Mark)?;
        }
        if let Some(nonce) = nonce {
            marks
                .note_signed(&key.account, &nonce, digest)
                .map_err(LeafError::Mark)?;
        }
        key.leaf = Some(reserved.leaf);
        key.salt = reserved.salt;
        key.reserved_for = Some(*digest);
    }
    Ok(keys)
}

/// The lowest leaf of `key` this device has not used, by its own count.
fn own_count<M: VaultStore>(record: &WalletRecord, marks: &LeafMarks<M>, key: &[u8]) -> u32 {
    let counted = match &record.kind {
        WalletKind::Programmatic {
            authority: Authority::Held { next_leaf, .. },
            ..
        } => *next_leaf,
        _ => 0,
    };
    counted.max(marks.lowest_unused(key).unwrap_or(0))
}

/// How a device learns that its account moved to its next key.
#[derive(Clone, Copy, Debug)]
pub enum MoveSeen<'a> {
    /// From a nonce alone, as a context note, or the read this device made
    /// to sign, gives it: which signature moved the account is not known.
    /// `read_here` when this device read it from the node.
    Nonce { read_here: bool },
    /// From the account's state, read here or scanned, with the proof of
    /// the move read beside it, when there was one.
    State {
        state: &'a AccountState,
        proof: Option<&'a MoveProof>,
    },
}

/// The wallets [`install_landed_rotations`] would refuse to sign for when
/// shown only `known`'s nonces and keys: made from a recovery phrase,
/// holding the next key of a rotation signed here, and not holding the key
/// it moved to yet. A
/// device that reads the chain takes each move first, with what the node
/// shows of it ([`super::adopt_account_state_found`]), as Rotate key does.
pub fn moves_landed_unseen<V: VaultStore, M: VaultStore>(
    vault: &Vault<V>,
    marks: &LeafMarks<M>,
    known: &[VectorContext],
) -> Vec<WalletId> {
    let Ok(data) = vault.data() else {
        return Vec::new();
    };
    known
        .iter()
        .filter_map(|context| {
            let next_key = marks.rotation_landed_holding(
                &context.account,
                &context.nonce?,
                context.key.as_deref(),
            )?;
            let record = data
                .wallets
                .iter()
                .find(|wallet| wallet.vector_account() == Some(context.account))?;
            record.vector_phrase()?;
            let current = VectorSigner::from_record(&data.wallets, record.id)
                .map(|signer| signer.key())
                .ok();
            (current.as_deref() != Some(next_key.as_slice())).then_some(record.id)
        })
        .collect()
}

/// Install the next key of each account of `known` that holds the next key
/// of a rotation signed here ([`LeafMarks::rotation_landed_holding`]): only
/// that rotation's move, and the next key's `Initialize` after it, leave
/// the account so. Answers the wallets that moved on.
///
/// The same message is signed by every copy of a recovery phrase that
/// rotates at that nonce, so a key made from a phrase comes in as its only
/// holder only when the move is shown to be this device's own signature
/// ([`fresh_after_move`]), and restored otherwise. A nonce alone shows
/// nothing: such a key is not installed from it, and the person is told
/// to have the state read with its proof ([`LeafError::MoveUnseen`]).
///
/// The nonce comes from the chain, or from the note of the device that read
/// it. A note that names a rotation's digest before it landed makes this
/// device sign with the next key too early, and those signatures fail on
/// chain. The key it held before is kept in the record for that case.
pub fn install_landed_rotations<V: VaultStore, M: VaultStore>(
    vault: &mut Vault<V>,
    marks: &mut LeafMarks<M>,
    known: &[VectorContext],
    seen: MoveSeen<'_>,
) -> Result<Vec<WalletId>, LeafError> {
    let mut installed = Vec::new();
    for context in known {
        let Some(nonce) = context.nonce else {
            continue;
        };
        let Some(next_key) =
            marks.rotation_landed_holding(&context.account, &nonce, context.key.as_deref())
        else {
            continue;
        };
        let data = vault.data().map_err(|_| LeafError::Locked)?;
        let Some(record) = data
            .wallets
            .iter()
            .find(|wallet| wallet.vector_account() == Some(context.account))
        else {
            continue;
        };
        let id = record.id;
        // Installed already, when only the marks could not be saved then.
        let current = VectorSigner::from_record(&data.wallets, id)
            .map(|signer| signer.key())
            .ok();
        if current.as_deref() != Some(next_key.as_slice()) {
            let fresh = match seen {
                MoveSeen::Nonce { read_here } => {
                    if record.vector_phrase().is_some() {
                        return Err(LeafError::MoveUnseen {
                            label: record.label.clone(),
                            read_here,
                        });
                    }
                    true
                }
                MoveSeen::State { state, proof } => {
                    fresh_after_move(record, marks, state, proof).is_ok()
                }
            };
            let mut refused = None;
            vault
                .change(|data| {
                    if let Some(wallet) = data.wallets.iter_mut().find(|wallet| wallet.id == id) {
                        refused = wallet.install_vector_next_secret(&next_key, fresh).err();
                    }
                })
                .map_err(LeafError::Vault)?;
            if let Some(err) = refused {
                return Err(LeafError::Rotation(err.to_string()));
            }
        }
        marks
            .settle_rotation(&context.account, &nonce)
            .map_err(LeafError::Mark)?;
        installed.push(id);
    }
    Ok(installed)
}
