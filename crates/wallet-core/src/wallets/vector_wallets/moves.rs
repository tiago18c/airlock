//! Whose signature moved an XMSS account to its next key.
//!
//! The message a move is signed over names the next key, the leaf that
//! signs it and the nonce, and nothing of who signs it
//! ([`rotation_message`]), so every copy of a
//! recovery phrase that signs a move at one nonce signs the same message,
//! and the account's nonce after it is the same whichever copy's lands. A
//! copy that took "the account is at my rotation's digest" or "the account
//! holds the next key I made" as "my rotation landed" would come in fresh
//! on the next key beside the copy whose signature did land, and the two
//! would sign with the same leaves of it.
//!
//! Only the signature tells them apart: a copy that kept its key signs a
//! move with a leaf below [`XMSS_RECOVERY_FROM`] and a salt from the OS, and
//! a restored one with a leaf kept for recovery and a salt made from the
//! key. So each device keeps the SHA-256 of every signature it makes that
//! moves an account on ([`LeafMarks::moved_here`]), and takes the next key
//! as its only holder when the transaction that moved the account carried
//! one of them, and the key has not signed since ([`moved_by_own_signature`]).
//! Otherwise the key comes in restored.
//!
//! Two restored copies that sign a move at the same nonce make the same
//! signature, by design, and both come in fresh if it lands: nothing in
//! them tells them apart, and anything that did would have two restored
//! copies shown one state sign it twice with one leaf. That case is left to
//! the person: a restored wallet's row says not to type the words into
//! another device until its move has landed, and a copy that reads the
//! account after the move landed sees it was not its own
//! (docs/signing.md, "Whose move landed").
//!
//! [`rotation_message`]: crate::wallets::vector::rotation_message
//! [`XMSS_RECOVERY_FROM`]: crate::wallets::vector::XMSS_RECOVERY_FROM

use super::leaves::LeafMarks;
use crate::transport::protocol::{AccountState, MoveProof};
use crate::tx::decode::decode_v1_like_transaction;
use crate::wallets::record::WalletRecord;
use crate::wallets::relay::migration_of;
use crate::wallets::vector::{commitment, read_advance, SchemeId};
use sha2::{Digest as _, Sha256};
use solana_pubkey::Pubkey;
use wallet_vault::store::VaultStore;

/// Why a wallet took the key its account moved to as restored.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MoveUnproven {
    /// Nothing showed which signature moved the account: the node's
    /// history of it did not reach the transaction, or the device that read
    /// it sent its state with no proof (one from before proofs).
    NotShown,
    /// A signature not made here moved it: another copy of the phrase.
    AnotherCopy,
    /// The key it moved to has signed since: whoever signed holds it.
    SignedSince,
}

/// Whether this device's own signature moved the account to the key
/// `state` says it holds, and that key has signed nothing since: the
/// account is still at the nonce the move left (`proof` was read at the
/// same nonce) and at leaf 0 of the key.
pub fn moved_by_own_signature<M: VaultStore>(
    marks: &LeafMarks<M>,
    state: &AccountState,
    proof: Option<&MoveProof>,
) -> Result<(), MoveUnproven> {
    if state.leaf_floor != 0 {
        return Err(MoveUnproven::SignedSince);
    }
    let Some(proof) =
        proof.filter(|proof| proof.account == state.account && proof.nonce == state.nonce)
    else {
        return Err(MoveUnproven::NotShown);
    };
    let account = Pubkey::new_from_array(state.account);
    if marks.moved_here(&account, &state.key, &proof.signature_sha256) {
        Ok(())
    } else {
        Err(MoveUnproven::AnotherCopy)
    }
}

/// Whether `record` takes the key its account moved to, as `state` has
/// it, as its only holder. A key no recovery phrase makes again has no
/// other copy to have moved it, so it does. One made from a phrase does
/// only when [`moved_by_own_signature`].
pub fn fresh_after_move<M: VaultStore>(
    record: &WalletRecord,
    marks: &LeafMarks<M>,
    state: &AccountState,
    proof: Option<&MoveProof>,
) -> Result<(), MoveUnproven> {
    if record.vector_phrase().is_none() {
        return Ok(());
    }
    moved_by_own_signature(marks, state, proof)
}

/// The SHA-256 of the signature with which the landed transaction `wire`
/// moved the XMSS account `account` to `key`: the account's XMSS `Verify`
/// signs a `Migrate` of it, run as the account, that names `key`. `None`
/// when it does not, or cannot be read. The `Initialize` that gave the
/// account `key` after it carries no signature of the account.
pub fn move_signature_sha256(wire: &[u8], account: &Pubkey, key: &[u8]) -> Option<[u8; 32]> {
    let tx = decode_v1_like_transaction(wire).ok()?;
    let instructions = tx.native_instructions();
    let read = read_advance(&instructions).ok()?;
    let signer = read.signer(account)?;
    if signer.scheme != Some(SchemeId::Xmss) || !signer.signed() {
        return None;
    }
    let named = commitment(SchemeId::Xmss, key).ok()?;
    let (verifier, migrated_to) = migration_of(&instructions, account)?;
    (verifier == SchemeId::Xmss.verifier() && migrated_to == named)
        .then(|| Sha256::digest(&signer.signature).into())
}

/// The proof `wire` gives of the move that left `state`'s account where
/// it is, to show beside the state (kind 9): `None` when `wire` did not
/// move it to the key it holds.
pub fn move_proof(wire: &[u8], state: &AccountState) -> Option<MoveProof> {
    let account = Pubkey::new_from_array(state.account);
    move_signature_sha256(wire, &account, &state.key).map(|signature_sha256| MoveProof {
        account: state.account,
        nonce: state.nonce,
        signature_sha256,
    })
}
