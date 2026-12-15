//! Moving an XMSS account to its next key from the device that holds the
//! key, without a node.
//!
//! A rotation is an `Advance` and nothing else, so what the key signs does
//! not depend on who pays or on the blockhash (`rotation_message`). Only the
//! nonce is missing, and this device has signed everything the account ever
//! did: its nonce is the one it last signed at, or a digest it signed there.
//! So the rotation is signed once for each, and the device that sends it
//! picks the one the account holds. Each signature spends a leaf of the key
//! that is being retired anyway.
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
    install_landed_rotations, recovery_attempts_left, reserve_leaf, reserve_recovery_leaf,
    LeafError, LeafFor, LeafMarks,
};
use super::rotation::KeySearch;
use crate::ids::WalletId;
use crate::transport::protocol::AccountState;
use crate::transport::protocol::{KeyRotation, RotationSignature, MAX_ROTATION_NONCES};
use crate::wallets::record::{Authority, WalletRecord};
use crate::wallets::relay::VectorContext;
use crate::wallets::vault::Vault;
use crate::wallets::vector::{
    rotation_message, xmss_next_key, SchemeId, VectorAccount, VectorSigner, XMSS_LEAVES,
    XMSS_RECOVERY_FROM,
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
    let (account, created_with) = held_xmss(record)?;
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

    // The `Verify` names the next key at its first leaf.
    let named = xmss_next_key(&next_key, 0).map_err(|err| LeafError::Rotation(err.to_string()))?;
    let digests: Vec<[u8; 32]> = nonces
        .iter()
        .map(|nonce| rotation_message(SchemeId::Xmss, &created_with, &named, nonce))
        .collect::<Result<_, _>>()
        .map_err(|err| LeafError::Rotation(err.to_string()))?;
    marks
        .note_rotation(&account, &next_key, &digests)
        .map_err(LeafError::Mark)?;

    let mut signed = Vec::with_capacity(nonces.len());
    for (nonce, digest) in nonces.iter().zip(&digests) {
        // Signed here before: show it again. A second signature over the
        // same digest would only spend another leaf.
        if let Some(signature) = marks.rotation_signature(&account, &next_key, nonce) {
            signed.push(RotationSignature {
                nonce: *nonce,
                signature,
            });
            continue;
        }
        let signature = if restored {
            // A leaf no copy that kept its key signs with, and the salt
            // the same phrase makes again for this digest.
            let reserved = reserve_recovery_leaf(vault, marks, wallet, &key)?;
            signer
                .recovery_salt(&seed, reserved.leaf, digest)
                .and_then(|salt| signer.sign_leaf_with_salt(reserved.leaf, digest, &salt))
        } else {
            let reserved = reserve_leaf(vault, marks, wallet, &key, None, LeafFor::Rotation)?;
            signer.sign_leaf(reserved.leaf, digest)
        }
        .map_err(|err| LeafError::Rotation(err.to_string()))?;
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

/// The account of `record`, an XMSS wallet whose key is kept here, and the
/// key it was created with.
fn held_xmss(record: &WalletRecord) -> Result<(Pubkey, Vec<u8>), LeafError> {
    let label = || record.label.clone();
    let account = record.vector_account().ok_or(LeafError::NoWallet)?;
    let settings = record
        .kind
        .vector_settings()
        .ok_or_else(|| LeafError::NotStateful(label()))?;
    if settings.scheme != SchemeId::Xmss || !matches!(settings.authority, Authority::Held { .. }) {
        return Err(LeafError::NotStateful(label()));
    }
    Ok((account, settings.key.to_vec()))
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
    /// The read shows the rotation signed here landed. Its next key is
    /// installed and signs from now on, and nothing was signed.
    Landed { label: String },
    /// A restored wallet already spent an attempt, and the account is not
    /// at the nonce it was signed at. Another attempt spends another of the
    /// leaves kept for recovery, so nothing was signed or taken: the person
    /// confirms first, or sends the earlier one again.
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
    /// The attempts left, counting the one this would spend.
    pub left: u32,
}

/// [`sign_rotation`] on a device that has just read `wallet`'s account from
/// the node itself. `read` is what [`account_state`] makes of that read: the
/// state it would show the device that holds the key as a QR.
///
/// The read is taken as a scanned state is ([`adopt_account_state`]) when
/// this device knows no better:
///
/// - a wallet restored from its recovery phrase, which signs only at the
///   one nonce read, and needs the read again after the nonce moved;
/// - a wallet that has not signed for its account here, whose nonce this
///   device does not know;
/// - a wallet whose rotation, signed here, the read shows landed: its next
///   key is installed, and nothing more is signed.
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
/// A node can say what it likes, and each nonce it gives a restored wallet
/// would cost one of the four leaves kept for recovery. So once an attempt
/// is spent and the read is at another nonce, nothing is taken or signed
/// unless `spend_another`: [`RotationFromRead::Another`] says what the
/// person is asked to confirm. The first attempt needs no confirmation.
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
    spend_another: bool,
) -> Result<RotationFromRead, LeafError> {
    let data = vault.data().map_err(|_| LeafError::Locked)?;
    let record = data
        .wallets
        .iter()
        .find(|record| record.id == wallet)
        .ok_or(LeafError::NoWallet)?;
    let label = record.label.clone();
    let (account, _) = held_xmss(record)?;
    if read.account != account.to_bytes() {
        return Err(LeafError::Rotation(format!(
            "The account read is not the account of {label}. Nothing was signed."
        )));
    }
    let restored = record.vector_phrase().is_some_and(|phrase| phrase.restored);
    let landed = marks.rotation_landed(&account, &read.nonce).is_some();
    if restored && !landed && !spend_another {
        let held = VectorSigner::from_record(&data.wallets, wallet)
            .map_err(|err| LeafError::Rotation(err.to_string()))?
            .key();
        let kept = marks.kept_rotation(&account);
        let signed_at_read = kept
            .as_ref()
            .is_some_and(|kept| kept.signed.iter().any(|signed| signed.nonce == read.nonce));
        let left = recovery_attempts_left(vault, marks, wallet).unwrap_or(0);
        // Of the key held now: a read of another key moves the wallet to it,
        // whose leaves kept for recovery are all left.
        if read.key == held
            && marks.recovery_used(&account, &held) > 0
            && !signed_at_read
            && left > 0
        {
            return Ok(RotationFromRead::Another(AnotherAttempt {
                label,
                earlier: kept.and_then(|kept| kept.signed.last().map(|signed| signed.nonce)),
                now: read.nonce,
                left,
            }));
        }
    }
    if restored || landed || rotation_nonces(marks, &account).is_empty() {
        adopt_account_state_found(vault, marks, read, found)?;
    }
    if landed {
        return Ok(RotationFromRead::Landed { label });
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
    adopt_account_state_found(vault, marks, state, None)
}

/// [`adopt_account_state`], with where the key the state names was found
/// among the phrase's keys, away from the window
/// ([`VaultData::search_vector_key`]): that key alone is made to check it.
///
/// [`VaultData::search_vector_key`]: crate::wallets::vault::VaultData::search_vector_key
pub fn adopt_account_state_found<V: VaultStore, M: VaultStore>(
    vault: &mut Vault<V>,
    marks: &mut LeafMarks<M>,
    state: &AccountState,
    found: Option<&KeySearch>,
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
                adopted = data.adopt_vector_key_found(wallet, &state.key, state.leaf_floor, found);
            })
            .map_err(LeafError::Vault)?;
        adopted.map_err(|err| LeafError::Rotation(err.to_string()))?
    } else {
        let held = VectorSigner::from_record(&data.wallets, wallet)
            .map_err(|err| LeafError::Rotation(err.to_string()))?
            .key();
        if held != state.key {
            return Err(LeafError::Rotation(format!(
                "The account of {label} holds a key this device does not have."
            )));
        }
        None
    };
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
    })
}
