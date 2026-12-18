//! What every signer of an advance signs, and the one case where the
//! program would hash something other than what the app can compute.
//!
//! ```text
//! digest = SHA256(the instructions sysvar, but in each Verify the digest's
//!                 address and the signature)
//! digest = SHA256(digest || nonce_i)                for each signer i
//! signed = "vector:" || digest
//! ```
//!
//! The instructions sysvar holds every instruction of the transaction, and
//! last the index of the running one, the `Advance`. The digest takes all of
//! it but two parts of each `Verify`, which cannot be in it: the address it
//! names the digest by, which is the digest, and its signature, which is
//! made over it. What comes before the signature in the `Verify`, an XMSS
//! account's update of its state, is covered, and so is the data's length,
//! so a signature cannot be padded or cut
//! ([`vector_interface::digest_parts`] says where the parts are, for the
//! program and here). Each signer is then hashed in, in the order the
//! `Advance` lists them: the nonce it signs over. So to sign, a device
//! needs the transaction, and every signer's nonce (a nonce account's with
//! its vector's, [`signed_nonce`](super::signed_nonce), for one that signs
//! over one). The digest is also every signer's next nonce.
//!
//! The sysvar is laid out here by the same crate the runtime uses, from the
//! transaction as it is; a test holds the result to the fork's published
//! vectors.
//!
//! The sysvar flags an account the way the runtime does, and the runtime
//! clears some writable flags the message sets. Neither this nor the crate
//! models that, so [`demoted_writable`] finds a transaction where it would
//! apply, and such a transaction is refused instead of signed.

use super::advance::read_advance;
use super::VectorError;
use sha2::{Digest, Sha256};
use solana_instruction::{BorrowedAccountMeta, BorrowedInstruction, Instruction};
use solana_instructions_sysvar::construct_instructions_data;
use solana_pubkey::Pubkey;
use solana_sdk_ids::{
    address_lookup_table, bpf_loader, bpf_loader_deprecated, bpf_loader_upgradeable,
    compute_budget, config, ed25519_program, feature, loader_v4, native_loader, secp256k1_program,
    secp256r1_program, stake, system_program, sysvar, vote, zk_elgamal_proof_program,
    zk_token_proof_program,
};
use std::collections::HashMap;

/// The message every signer of the transaction's advance signs, and every
/// signer's nonce once it lands.
///
/// `instructions` are the transaction's, in order: its `Advance` and the
/// `Verify` of each account it lists right before it. What the `Verify`s
/// sign and the message they name do not matter: neither is in the
/// message, though the length of the signature is. Each account is flagged
/// as the transaction flags it: signer or writable when any instruction
/// says so, and the fee payer both.
///
/// `nonces` are what each signer signs over, in the order the `Advance`
/// lists them ([`ReadAdvance::signers`](super::ReadAdvance)): its account's
/// nonce, or over a nonce account [`signed_nonce`](super::signed_nonce).
pub fn advance_message(
    instructions: &[Instruction],
    fee_payer: &Pubkey,
    nonces: &[[u8; 32]],
) -> Result<[u8; 32], VectorError> {
    let read = read_advance(instructions)?;
    if nonces.len() != read.signers.len() {
        return Err(VectorError::AdvanceMismatch);
    }
    // Where each `Verify`'s signature starts: after its scheme's state.
    let state_lens: Vec<u16> = read
        .signers
        .iter()
        .map(|signer| {
            signer
                .scheme
                .map(super::SchemeId::state_len)
                .ok_or(VectorError::UnknownVerifier(signer.verifier))
        })
        .collect::<Result<_, _>>()?;
    let mut message = transaction_hash(
        instructions,
        fee_payer,
        read.verifies(),
        &state_lens,
        read.index,
    )?;
    for nonce in nonces {
        message = Sha256::new()
            .chain_update(message)
            .chain_update(nonce)
            .finalize()
            .into();
    }
    Ok(message)
}

/// The SHA-256 of the instructions sysvar of `instructions`, ending with
/// `advance`, the running instruction's index, but the digest's address
/// and the signature in each of the `Verify`s at `verifies`, whose
/// accounts' states are `state_lens` bytes long.
fn transaction_hash(
    instructions: &[Instruction],
    fee_payer: &Pubkey,
    verifies: std::ops::Range<usize>,
    state_lens: &[u16],
    advance: usize,
) -> Result<[u8; 32], VectorError> {
    let mut flags: HashMap<Pubkey, (bool, bool)> = HashMap::new();
    flags.insert(*fee_payer, (true, true));
    for meta in instructions
        .iter()
        .flat_map(|instruction| &instruction.accounts)
    {
        let entry = flags.entry(meta.pubkey).or_default();
        entry.0 |= meta.is_signer;
        entry.1 |= meta.is_writable;
    }
    let borrowed: Vec<BorrowedInstruction> = instructions
        .iter()
        .map(|instruction| BorrowedInstruction {
            program_id: &instruction.program_id,
            accounts: instruction
                .accounts
                .iter()
                .map(|meta| {
                    let (is_signer, is_writable) = flags[&meta.pubkey];
                    BorrowedAccountMeta {
                        pubkey: &meta.pubkey,
                        is_signer,
                        is_writable,
                    }
                })
                .collect(),
            data: &instruction.data,
        })
        .collect();
    let mut sysvar =
        construct_instructions_data(&borrowed).map_err(|_| VectorError::MalformedAdvance)?;
    // The runtime ends the sysvar with the running instruction's index. The
    // crate leaves it zero.
    let len = sysvar.len();
    let running = u16::try_from(advance).map_err(|_| VectorError::MalformedAdvance)?;
    sysvar[len - 2..].copy_from_slice(&running.to_le_bytes());

    // The parts the program hashes, found by the program's own code.
    let mut parts: Vec<&[u8]> = vec![&[]; 1 + 3 * verifies.len()];
    let count = vector_interface::digest_parts(&sysvar, verifies, state_lens, &mut parts)
        .ok_or(VectorError::MalformedAdvance)?;
    let mut hash = Sha256::new();
    for part in &parts[..count] {
        hash.update(part);
    }
    Ok(hash.finalize().into())
}

/// The nonce a signer signs over a nonce account of its vector, in place of
/// the vector's own: `SHA256(nonce account's nonce || vector's nonce)`.
pub fn signed_nonce(nonce_account_nonce: &[u8; 32], vector_nonce: &[u8; 32]) -> [u8; 32] {
    Sha256::new()
        .chain_update(nonce_account_nonce)
        .chain_update(vector_nonce)
        .finalize()
        .into()
}

/// An account the message marks writable that the runtime will not let be
/// written, so the instructions sysvar flags it read-only and the digest
/// made here would not be the program's.
///
/// The runtime clears the flag of a reserved key, and of a program called
/// by an instruction of the transaction unless the upgradeable loader is
/// among its accounts. `instructions` and `fee_payer` are as in
/// [`advance_message`].
pub fn demoted_writable(instructions: &[Instruction], fee_payer: &Pubkey) -> Option<Pubkey> {
    let loader_present = instructions.iter().any(|instruction| {
        instruction.program_id == bpf_loader_upgradeable::ID
            || instruction
                .accounts
                .iter()
                .any(|meta| meta.pubkey == bpf_loader_upgradeable::ID)
    });
    let called = |key: &Pubkey| {
        instructions
            .iter()
            .any(|instruction| instruction.program_id == *key)
    };
    let mut writable = instructions
        .iter()
        .flat_map(|instruction| &instruction.accounts)
        .filter(|meta| meta.is_writable)
        .map(|meta| &meta.pubkey)
        // The fee payer is always writable in the message.
        .chain(std::iter::once(fee_payer));
    writable
        .find(|key| is_reserved(key) || (called(key) && !loader_present))
        .copied()
}

/// Keys the runtime never lets a transaction write: built-in programs and
/// sysvars. The runtime's list grows with feature activations. One it adds
/// later, not here, is a transaction that fails on chain when it lands,
/// with nothing signed for anything else.
fn is_reserved(key: &Pubkey) -> bool {
    RESERVED.contains(key)
}

pub(super) const RESERVED: [Pubkey; 31] = [
    address_lookup_table::ID,
    bpf_loader::ID,
    bpf_loader_deprecated::ID,
    bpf_loader_upgradeable::ID,
    compute_budget::ID,
    config::ID,
    ed25519_program::ID,
    feature::ID,
    loader_v4::ID,
    secp256k1_program::ID,
    secp256r1_program::ID,
    #[allow(deprecated)]
    stake::config::ID,
    stake::ID,
    system_program::ID,
    vote::ID,
    zk_elgamal_proof_program::ID,
    zk_token_proof_program::ID,
    sysvar::clock::ID,
    sysvar::epoch_rewards::ID,
    sysvar::epoch_schedule::ID,
    sysvar::fees::ID,
    sysvar::instructions::ID,
    sysvar::last_restart_slot::ID,
    sysvar::recent_blockhashes::ID,
    sysvar::rent::ID,
    sysvar::rewards::ID,
    sysvar::slot_hashes::ID,
    sysvar::slot_history::ID,
    sysvar::stake_history::ID,
    native_loader::ID,
    sysvar::ID,
];
