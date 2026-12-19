//! Moving an XMSS account to its next key from the device that holds the
//! key, without a node.
//!
//! A rotation is an advance and a `Migrate` of the account to the next key,
//! run as the account, and nothing else, so what the key signs does not
//! depend on who pays or on the blockhash (`rotation_message`); the next
//! key's `Initialize`, which anyone may send, follows in a transaction of
//! its own. Only the nonce is missing, and this device has signed
//! everything the account ever did: its nonce is the one it last signed at,
//! or a digest it signed there. So the rotation is signed once for each,
//! and the device that sends it picks the one the account holds. Each
//! signature spends a leaf of the key that is being retired anyway, and
//! names it: the `Verify` carries the leaf after it.
//!
//! A wallet restored from its recovery phrase knows none of that: a lost
//! copy signed for the account, and may have signed with any leaf it was
//! allowed. So it signs at the one nonce the online device read, with a
//! leaf no copy that kept its key ever signs with (`reserve_recovery_leaf`),
//! and with a salt made from the key, so that the phrase typed in a second
//! time makes the same signature rather than a second one. When the nonce
//! moved before the rotation landed, the next state it takes gives it
//! another attempt, with the leaf below.
//!
//! A device that reads the chain itself takes its own read as it would a
//! scanned one ([`sign_rotation_from_read`]), when it has nothing better:
//! a restored wallet, one that has not signed here, and one whose rotation
//! the read shows landed. Taking a state signs nothing and reserves no leaf.

use super::leaves::{
    install_landed_rotations, recovery_attempts_left, recovery_spent, reserve_leaf,
    reserve_recovery_leaf, LeafError, LeafFor, LeafMarks, MoveSeen,
};
use super::moves::{fresh_after_move, moved_by_own_signature, MoveUnproven};
use super::rotation::KeySearch;
use crate::ids::WalletId;
use crate::transport::protocol::{AccountState, MoveProof};
use crate::transport::protocol::{KeyRotation, RotationSignature, MAX_ROTATION_NONCES};
use crate::wallets::record::{Authority, WalletRecord};
use crate::wallets::relay::VectorContext;
use crate::wallets::vault::Vault;
use crate::wallets::vector::{
    rotation_message, xmss_update, SchemeId, VectorAccount, VectorSigner, XMSS_LEAVES,
    XMSS_RECOVERY_FROM, XMSS_RECOVERY_LEAVES,
};
use solana_pubkey::Pubkey;
use wallet_vault::store::VaultStore;
use zeroize::Zeroizing;

/// Sign the move of `wallet`'s XMSS account to its next key, making that
/// key first when there is none. What is about to be signed is recorded
/// before it is signed: the leaves, and the digests that say later that the
/// rotation landed. Each signature is kept once made, so pressing again
/// shows the same ones and signs only at a nonce it has not signed at.
pub fn sign_rotation<V: VaultStore, M: VaultStore>(
    vault: &mut Vault<V>,
    marks: &mut LeafMarks<M>,
    wallet: WalletId,
) -> Result<KeyRotation, LeafError> {
    let data = vault.data().map_err(|_| LeafError::Locked)?;
    let record = data
        .wallets
        .iter()
        .find(|record| record.id == wallet)
        .ok_or(LeafError::NoWallet)?;
    let label = record.label.clone();
    let account = held_xmss(record)?;
    let mut nonces = rotation_nonces(marks, &account);
    let restored = record.vector_phrase().is_some_and(|phrase| phrase.restored);
    if nonces.is_empty() {
        return Err(if restored {
            LeafError::RestoredNoState(label)
        } else {
            LeafError::NoTrail(label)
        });
    }
    if restored {
        // The state the online device read: one nonce, and one leaf.
        nonces.truncate(1);
    }
    nonces.truncate(MAX_ROTATION_NONCES);

    if record.vector_prepared_next_key().is_none() {
        let mut refused = None;
        vault
            .change(|data| {
                refused = data.prepare_vector_next_key(wallet).err();
            })
            .map_err(LeafError::Vault)?;
        if let Some(err) = refused {
            return Err(LeafError::Rotation(err.to_string()));
        }
    }
    let data = vault.data().map_err(|_| LeafError::Locked)?;
    let next_key = data
        .wallets
        .iter()
        .find(|record| record.id == wallet)
        .and_then(|record| record.vector_prepared_next_key())
        .ok_or(LeafError::NoWallet)?
        .to_vec();
    let signer = VectorSigner::from_record(&data.wallets, wallet)
        .map_err(|err| LeafError::Rotation(err.to_string()))?;
    let key = signer.key();
    // What a restored wallet's salt is made from.
    let seed = data
        .wallets
        .iter()
        .find(|record| record.id == wallet)
        .and_then(|record| match record.kind.vector_settings()?.authority {
            Authority::Held { secret, .. } => Some(Zeroizing::new(secret.0.clone())),
            Authority::Wallet { .. } | Authority::Outside => None,
        })
        .ok_or(LeafError::NoWallet)?;

    let mut signed = Vec::with_capacity(nonces.len());
    for nonce in &nonces {
        // Signed here before: show it again. A second signature at the same
        // nonce would only spend another leaf.
        if let Some(signature) = marks.rotation_signature(&account, &next_key, nonce) {
            signed.push(RotationSignature {
                nonce: *nonce,
                signature,
            });
            continue;
        }
        // The leaf first: the `Verify` carries the one after it, which the
        // digest covers. A restored wallet takes a leaf no copy that kept
        // its key signs with.
        let reserved = if restored {
            reserve_recovery_leaf(vault, marks, wallet, &key)?
        } else {
            reserve_leaf(vault, marks, wallet, &key, None, LeafFor::Rotation)?
        };
        let digest = rotation_message(account, &xmss_update(reserved.leaf + 1), &next_key, nonce)
            .map_err(|err| LeafError::Rotation(err.to_string()))?;
        // What says later that the rotation landed, recorded before it is
        // signed.
        marks
            .note_rotation(&account, &next_key, &[digest])
            .map_err(LeafError::Mark)?;
        let signature = if restored {
            // The salt the same phrase makes again for this digest.
            signer
                .recovery_salt(&seed, reserved.leaf, &digest)
                .and_then(|salt| signer.sign_leaf_with_salt(reserved.leaf, &digest, &salt))
        } else {
            signer.sign_leaf(reserved.leaf, &digest)
        }
        .map_err(|err| LeafError::Rotation(err.to_string()))?;
        // What shows, once a move lands, that it was this signature.
        marks
            .note_move(&account, &next_key, &signature)
            .map_err(LeafError::Mark)?;
        marks
            .keep_rotation_signature(&account, &next_key, nonce, &signature)
            .map_err(LeafError::Mark)?;
        signed.push(RotationSignature {
            nonce: *nonce,
            signature,
        });
    }
    Ok(KeyRotation {
        account: account.to_bytes(),
        verifier: SchemeId::Xmss.verifier().to_bytes(),
        next_key,
        signed,
    })
}

/// The account of `record`, an XMSS wallet whose key is kept here.
fn held_xmss(record: &WalletRecord) -> Result<Pubkey, LeafError> {
    let label = || record.label.clone();
    let account = record.vector_account().ok_or(LeafError::NoWallet)?;
    let settings = record
        .kind
        .vector_settings()
        .ok_or_else(|| LeafError::NotStateful(label()))?;
    if settings.scheme != SchemeId::Xmss || !matches!(settings.authority, Authority::Held { .. }) {
        return Err(LeafError::NotStateful(label()));
    }
    Ok(account)
}

/// The nonces a rotation of `account` is signed at here: those its own
/// signatures may have left it at. Its rotation's own digests are where the
/// account is once it has moved, and the key that signs this cannot sign
/// there. Empty when this device has not signed for it, nor been shown
/// where it is.
fn rotation_nonces<M: VaultStore>(marks: &LeafMarks<M>, account: &Pubkey) -> Vec<[u8; 32]> {
    let pending = marks.rotation_digests(account);
    let mut nonces = marks.possible_nonces(account);
    nonces.retain(|nonce| !pending.contains(nonce));
    nonces
}

/// What pressing Rotate key came to on a device that read the account.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum RotationFromRead {
    /// The rotation to send now: signed, or the one signed before shown
    /// again.
    Signed(KeyRotation),
    /// The read shows the account moved to the next key made here, by a
    /// signature made here. That key is installed and signs from now on,
    /// and nothing was signed.
    Landed { label: String },
    /// The read shows the account moved to the next key made here, and
    /// nothing shows that the signature that moved it was made here
    /// ([`MoveUnproven`]). That key is installed as a restored copy's, and
    /// nothing was signed.
    TakenRestored { label: String, why: MoveUnproven },
    /// The wallet held that key as a restored copy's, for want of a proof
    /// of the move, and the read now shows the move was signed here: the
    /// key is this device's alone again, and nothing was signed.
    Yours { label: String },
    /// A restored wallet has an attempt out, and the account is not at the
    /// nonce it was signed at, or the read is not the one the person
    /// confirmed. Another attempt spends another of the leaves kept for
    /// recovery, so nothing was signed or taken: the person confirms first,
    /// or sends the earlier one again.
    Another(AnotherAttempt),
}

/// An attempt at moving a restored wallet's account on that is still out,
/// and what the node says now.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AnotherAttempt {
    pub label: String,
    /// The nonce the last rotation signed here was signed at, when it is
    /// still kept.
    pub earlier: Option<[u8; 32]>,
    /// The nonce the node says the account is at now.
    pub now: [u8; 32],
    /// The key the node says the account holds.
    pub key: Vec<u8>,
    /// The leaves of that key the node says are used.
    pub floor: u32,
    /// That key is not the one this device holds: another attempt takes it
    /// first, and moves on from it.
    pub other_key: bool,
    /// The attempts left, counting the one this would spend.
    pub left: u32,
}

impl AnotherAttempt {
    /// Whether `read` is the state this attempt was shown at: confirming it
    /// signs at that state only.
    pub fn shows(&self, read: &AccountState) -> bool {
        self.now == read.nonce && self.key == read.key && self.floor == read.leaf_floor
    }
}

/// [`sign_rotation`] on a device that has just read `wallet`'s account from
/// the node itself. `read` is what [`account_state`] makes of that read: the
/// state it would show the device that holds the key as a QR, and `proof`
/// what the node shows of the move that left the account there, when it
/// found one ([`MoveProof`]).
///
/// A read that shows the account moved to the next key made here is taken
/// ([`adopt_account_state`]), and nothing is signed: the key comes in as
/// this device's alone only when `proof` shows the move was signed here
/// ([`RotationFromRead::Landed`]), and restored otherwise
/// ([`RotationFromRead::TakenRestored`]).
///
/// Otherwise the read is taken when this device knows no better:
///
/// - a wallet restored from its recovery phrase, which signs only at the
///   one nonce read, and needs the read again after the nonce moved;
/// - a wallet that has not signed for its account here, whose nonce this
///   device does not know.
///
/// Any other wallet signs at the nonces its own signatures left, as with no
/// node, and the read is not taken. Those include the nonce of any read a
/// node can give, and one read is a moment: a node a little behind this
/// device's last transaction would narrow the rotation to a nonce the
/// account is about to leave.
///
/// Taking the read signs nothing and reserves no leaf, so an attempt of a
/// restored wallet is spent only by [`sign_rotation`], as there. Pressed
/// again at the same nonce, it shows what it signed before.
///
/// A node can say what it likes, and each nonce it gives a restored wallet,
/// with each key it names, would cost one of the four leaves kept for
/// recovering that key. So once a restored wallet has an attempt out (a
/// leaf kept for recovery used, or a rotation kept), nothing is taken or
/// signed at another nonce, or of another key, unless the person confirmed
/// that very state: `confirmed` is the [`RotationFromRead::Another`] they
/// were shown, and a read that is not the state it showed is shown to them
/// again. The first attempt needs no confirmation.
///
/// `found` is where the key the read names is among the phrase's keys,
/// found away from the window ([`VaultData::search_vector_key`]).
///
/// [`VaultData::search_vector_key`]: crate::wallets::vault::VaultData::search_vector_key
pub fn sign_rotation_from_read<V: VaultStore, M: VaultStore>(
    vault: &mut Vault<V>,
    marks: &mut LeafMarks<M>,
    wallet: WalletId,
    read: &AccountState,
    found: Option<&KeySearch>,
    proof: Option<&MoveProof>,
    confirmed: Option<&AnotherAttempt>,
) -> Result<RotationFromRead, LeafError> {
    let data = vault.data().map_err(|_| LeafError::Locked)?;
    let record = data
        .wallets
        .iter()
        .find(|record| record.id == wallet)
        .ok_or(LeafError::NoWallet)?;
    let label = record.label.clone();
    let account = held_xmss(record)?;
    if read.account != account.to_bytes() {
        return Err(LeafError::Rotation(format!(
            "The account read is not the account of {label}. Nothing was signed."
        )));
    }
    let restored = record.vector_phrase().is_some_and(|phrase| phrase.restored);
    let held = VectorSigner::from_record(&data.wallets, wallet)
        .map_err(|err| LeafError::Rotation(err.to_string()))?
        .key();
    // The move this device waits for: to the next key it made, by the
    // rotation signed here or by a transaction that named that key.
    let waited = record.vector_prepared_next_key() == Some(read.key.as_slice())
        || marks
            .rotation_landed(&account, &read.nonce)
            .is_some_and(|next| next == read.key);
    if waited {
        let fresh = fresh_after_move(record, marks, read, proof);
        adopt_account_state_found(vault, marks, read, found, proof)?;
        return Ok(match fresh {
            Ok(()) => RotationFromRead::Landed { label },
            Err(why) => RotationFromRead::TakenRestored { label, why },
        });
    }
    // The key was taken restored for want of a proof, and the proof now
    // shows the move that reached it was signed here: it is this device's
    // alone, and moving it on again would spend a leaf kept for recovery on
    // nothing.
    if restored && read.key == held && moved_by_own_signature(marks, read, proof).is_ok() {
        let adopted = adopt_account_state_found(vault, marks, read, found, proof)?;
        if !adopted.restored {
            return Ok(RotationFromRead::Yours { label });
        }
    }
    let data = vault.data().map_err(|_| LeafError::Locked)?;
    let record = data
        .wallets
        .iter()
        .find(|record| record.id == wallet)
        .ok_or(LeafError::NoWallet)?;
    if restored {
        let kept = marks.kept_rotation(&account);
        let signed_at_read = read.key == held
            && kept
                .as_ref()
                .is_some_and(|kept| kept.signed.iter().any(|signed| signed.nonce == read.nonce));
        // Counted in the vault too: marks lost or older still leave an
        // attempt out, and the next one asked about.
        let out = recovery_spent(record, marks, &account, &held) > 0 || kept.is_some();
        let other_key = read.key != held;
        let left = if other_key {
            // Counted as the signer counts it once the key is taken: the
            // higher of the marks and the vault's count for that key's
            // number, when the search found it among the phrase's keys.
            let in_vault = match (found, record.vector_phrase()) {
                (Some(KeySearch::At(number)), Some(phrase)) => phrase.recovery_spent_of(*number),
                _ => 0,
            };
            let spent = marks.recovery_used(&account, &read.key).max(in_vault);
            XMSS_RECOVERY_LEAVES.saturating_sub(spent)
        } else {
            recovery_attempts_left(vault, marks, wallet).unwrap_or(0)
        };
        let shown = confirmed.is_some_and(|confirmed| confirmed.shows(read));
        let changed = confirmed.is_some() && !shown;
        if changed || (out && !signed_at_read && left > 0 && !shown) {
            return Ok(RotationFromRead::Another(AnotherAttempt {
                label,
                earlier: kept.and_then(|kept| kept.signed.last().map(|signed| signed.nonce)),
                now: read.nonce,
                key: read.key.clone(),
                floor: read.leaf_floor,
                other_key,
                left,
            }));
        }
    }
    if restored || rotation_nonces(marks, &account).is_empty() {
        adopt_account_state_found(vault, marks, read, found, proof)?;
    }
    sign_rotation(vault, marks, wallet).map(RotationFromRead::Signed)
}

/// What the chain says of the Vector account at `address`, for a device
/// that cannot read it.
pub fn account_state(address: &Pubkey, read: &VectorAccount, created_with: &[u8]) -> AccountState {
    AccountState {
        account: address.to_bytes(),
        verifier: read.scheme.verifier().to_bytes(),
        nonce: read.nonce,
        leaf_floor: read.next_leaf().unwrap_or(0),
        key: read
            .current_key()
            .map_or_else(|| created_with.to_vec(), <[u8]>::to_vec),
    }
}

/// What taking an account state changed.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Adopted {
    pub wallet: WalletId,
    pub label: String,
    /// The number of the key made from the phrase that signs now, when that
    /// changed.
    pub index: Option<u32>,
    /// The wallet is restored now: it signs only a move to its next key.
    pub restored: bool,
    /// Why the key the account moved to came in restored, when the state
    /// moved the wallet to it and it did.
    pub why: Option<MoveUnproven>,
}

/// Take what another device read of an account whose key is kept here: a
/// rotation it shows landed is installed, a key made from the wallet's
/// phrase that the account holds is found and signs from then on, and the
/// account's nonce and leaf floor are where signing starts.
///
/// The state is only as good as the device that read it. A wrong key or
/// nonce makes this device sign what fails on chain. It cannot make it use
/// a leaf twice, and a key made from a phrase can always be made again.
pub fn adopt_account_state<V: VaultStore, M: VaultStore>(
    vault: &mut Vault<V>,
    marks: &mut LeafMarks<M>,
    state: &AccountState,
) -> Result<Adopted, LeafError> {
    adopt_account_state_found(vault, marks, state, None, None)
}

/// [`adopt_account_state`], with where the key the state names was found
/// among the phrase's keys, away from the window
/// ([`VaultData::search_vector_key`]): that key alone is made to check it,
/// and with the proof of the move that left the account there, read beside
/// the state when there was one.
///
/// A key the account moved to comes in as this device's alone only when
/// the proof shows this device signed that move ([`fresh_after_move`]);
/// otherwise a key made from a recovery phrase comes in restored. A
/// restored wallet that holds the key already, and whose own move the proof
/// shows reached it, is restored no longer.
///
/// [`VaultData::search_vector_key`]: crate::wallets::vault::VaultData::search_vector_key
pub fn adopt_account_state_found<V: VaultStore, M: VaultStore>(
    vault: &mut Vault<V>,
    marks: &mut LeafMarks<M>,
    state: &AccountState,
    found: Option<&KeySearch>,
    proof: Option<&MoveProof>,
) -> Result<Adopted, LeafError> {
    let account = Pubkey::new_from_array(state.account);
    let data = vault.data().map_err(|_| LeafError::Locked)?;
    let record = data
        .wallets
        .iter()
        .find(|record| record.vector_account() == Some(account))
        .ok_or(LeafError::NoWallet)?;
    let (wallet, label) = (record.id, record.label.clone());
    let scheme = record
        .kind
        .vector_settings()
        .map(|settings| settings.scheme)
        .filter(|scheme| scheme.verifier().to_bytes() == state.verifier && scheme.is_stateful())
        .ok_or_else(|| LeafError::NotStateful(label.clone()))?;
    // More leaves than a key has is not something a chain says. Taken, it
    // would count every leaf of the key as used here, for good.
    if scheme == SchemeId::Xmss && state.leaf_floor > XMSS_LEAVES {
        return Err(LeafError::FloorPastKey {
            label,
            floor: state.leaf_floor,
        });
    }
    // Leaves kept for recovering a key are used only by the one signature
    // that moves it on, which leaves the next key at leaf 0: no device of
    // this app leaves a key at a floor among them. Taken, such a floor would
    // be marked here for good and spend every attempt at recovery on one
    // read, so it is refused, and nothing is marked.
    if scheme == SchemeId::Xmss && state.leaf_floor >= XMSS_RECOVERY_FROM {
        return Err(LeafError::FloorInRecovery {
            label,
            floor: state.leaf_floor,
        });
    }
    let own = moved_by_own_signature(marks, state, proof);
    let held_before = VectorSigner::from_record(&data.wallets, wallet)
        .map_err(|err| LeafError::Rotation(err.to_string()))?
        .key();
    install_landed_rotations(
        vault,
        marks,
        &[VectorContext {
            account,
            scheme,
            nonce: Some(state.nonce),
            key: Some(state.key.clone()),
            leaf_floor: state.leaf_floor,
            cannot_sign: None,
        }],
        MoveSeen::State { state, proof },
    )?;

    let data = vault.data().map_err(|_| LeafError::Locked)?;
    let record = data
        .wallets
        .iter()
        .find(|record| record.id == wallet)
        .ok_or(LeafError::NoWallet)?;
    let index = if record.vector_phrase().is_some() {
        let mut adopted = Ok(None);
        vault
            .change(|data| {
                adopted = data.adopt_vector_key_found(
                    wallet,
                    &state.key,
                    state.leaf_floor,
                    found,
                    own.is_ok(),
                );
            })
            .map_err(LeafError::Vault)?;
        adopted.map_err(|err| LeafError::Rotation(err.to_string()))?
    } else {
        let held = VectorSigner::from_record(&data.wallets, wallet)
            .map_err(|err| LeafError::Rotation(err.to_string()))?
            .key();
        if held != state.key {
            // A transaction that named the next key made here moved it.
            if record.vector_prepared_next_key() != Some(state.key.as_slice()) {
                return Err(LeafError::Rotation(format!(
                    "The account of {label} holds a key this device does not have."
                )));
            }
            let mut refused = None;
            vault
                .change(|data| {
                    if let Some(record) = data.wallets.iter_mut().find(|r| r.id == wallet) {
                        refused = record.install_vector_next_secret(&state.key, true).err();
                    }
                })
                .map_err(LeafError::Vault)?;
            if let Some(err) = refused {
                return Err(LeafError::Rotation(err.to_string()));
            }
        }
        None
    };
    let restored = vault
        .data()
        .map_err(|_| LeafError::Locked)?
        .wallets
        .iter()
        .find(|record| record.id == wallet)
        .and_then(|record| record.vector_phrase())
        .is_some_and(|phrase| phrase.restored);
    let why = (restored && held_before != state.key)
        .then(|| own.err())
        .flatten();
    marks
        .reset_trail(&account, &state.nonce)
        .map_err(LeafError::Mark)?;
    if scheme == SchemeId::Xmss {
        marks
            .raise(&account, &state.key, state.leaf_floor)
            .map_err(LeafError::Mark)?;
    }
    Ok(Adopted {
        wallet,
        label,
        index,
        restored,
        why,
    })
}
