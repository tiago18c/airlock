//! Vector: an account controlled by a key of one of several signing schemes
//! (`github.com/blueshift-gg/vector` and its verifier repositories, as our
//! forks pin them: see `docs/vector-fork.md`).
//!
//! One program holds every account and checks no signature. A scheme is a
//! *verifier program*, which checks its keys' signatures. An account is a
//! program-derived address made from its verifier and the key it was
//! created with, in the form the verifier reads (its initial key). What it
//! stores, its identity, may be longer: the verifier adds to it as the
//! account is created. Every signer of
//! a transaction signs one message off chain: the transaction, every
//! signer's nonce and next key. In that transaction, each signer's `Verify`
//! checks its signature on that message, the `Advance` right after them
//! checks the message is this transaction's and moves the nonces, and
//! `Passthrough` then runs instructions with the accounts as their signers:
//!
//! ```text
//! relay transaction      fee payer signs; has a recent blockhash
//! ├─ Verify              per account, by its verifier: its next key, its signature
//! ├─ Advance             the accounts, the expiry
//! └─ Passthrough         for one or more of those accounts
//!    └─ instructions     signed for by the accounts
//! ```
//!
//! An XMSS key signs once per leaf, so its `Verify` names what the account
//! holds next. The message covers it.
//!
//! What is here needs no node: the schemes and their sizes, the initial key,
//! identity and address of a key, an account's data, the message of a
//! transaction, an advance and a `Passthrough` read back from one, the check
//! of a signature, and whether the app offers Vector wallets at all. The
//! program's address and the verifiers' come from the client crates
//! (`vector-signer` and each scheme's SDK), and a signature is checked by
//! the code each verifier program links, with the program's own rules
//! around it written out here (`sign.rs`).

use solana_pubkey::Pubkey;

mod account;
mod advance;
mod digest;
mod falcon;
mod instructions;
mod keys;
mod offer;
mod passthrough;
mod phrase;
mod scheme;
mod sign;
mod xmss;

#[cfg(test)]
pub(crate) mod core_tests;
#[cfg(test)]
mod digest_tests;
#[cfg(test)]
mod instruction_tests;
#[cfg(test)]
mod tests;
#[cfg(test)]
mod verify_tests;

pub use crate::error::VectorError;
pub use account::{
    moved, unfinished_at, verifier_and_identity, VectorAccount, WalletAccount, WalletKeys,
};
pub use advance::{
    advance_accounts, advance_valid_until, name_message, read_advance, ReadAdvance, ReadSigner,
};
pub use digest::{advance_message, demoted_writable, signed_nonce};
pub(in crate::wallets) use falcon::{falcon512_key, mend_falcon512};
pub use instructions::{
    account_passthrough, advance, close, initialize, initialize_at, initialize_from,
    initialize_from_of, migrate, multi_passthrough, passthrough, passthrough_fits, rotation,
    rotation_message, verify_data, withdraw, AdvanceEntry, INITIALIZE_DISCRIMINATOR,
    MAX_INNER_ACCOUNTS, MAX_INSTRUCTION_ACCOUNTS, MAX_PASSTHROUGH_SIGNERS, MIGRATE_DISCRIMINATOR,
    PENDING_MESSAGE,
};
pub use keys::{
    new_falcon512_authority, new_held_key, new_mayo2_authority, new_mldsa44_authority,
    new_rotating_key, new_xmss_authority, parse_public_key, xmss_from_seed,
};
pub use offer::{scheme_offered, signs_here};
pub use passthrough::{
    parse_passthrough, rewrite_passthrough, system_pda, system_pda_under, Passthrough,
    PassthroughSigner, PASSTHROUGH_DISCRIMINATOR,
};
pub use phrase::{
    find_phrase_key, find_tree_key, new_key_phrase, normalize_key_phrase, phrase_key, phrase_seed,
    tree_key, PHRASE_SEARCH_AHEAD,
};
pub use scheme::{
    address, address_of_initial_key, commitment, initial_key, seed, split_xmss, stored_identity,
    stored_identity_shared, wallet_address, xmss_next_key, xmss_signature_leaf, xmss_update,
    Origin, SchemeId, HEADER_LEN, HEAD_LEN, UPDATE_HEADER_LEN, VECTOR_SEED, XMSS_IDENTITY_LEN,
};
pub use sign::{signed_message, verifier_check, verify, VectorKey, VectorSigner};
pub use xmss::{
    leaf_status_note, leaves_left, leaves_used, must_rotate, salt_of_signature, warn_leaves,
    XmssRetry, XmssRetryCache, XMSS_FORCE_ROTATE_USED, XMSS_LEAVES, XMSS_RECOVERY_FROM,
    XMSS_RECOVERY_LEAVES, XMSS_SALT_LEN, XMSS_SALT_OFFSET, XMSS_WARN_USED,
};

// What a wallet of this device does with its Vector account, named under this
// module too, so callers keep one path for both.
pub use crate::wallets::vector_wallets::{
    account_state, adopt_account_state, adopt_account_state_found, sign_rotation_from_read,
    Adopted, AnotherAttempt, KeySearch, RotationFromRead,
};
pub use crate::wallets::vector_wallets::{
    decide_xmss_arrival, xmss_account, xmss_arrival, XmssArrival, XmssChain, XmssFacts, XmssSeen,
    XmssUse,
};
pub use crate::wallets::vector_wallets::{
    fresh_after_move, move_proof, move_signature_sha256, moved_by_own_signature, MoveSeen,
    MoveUnproven,
};
pub use crate::wallets::vector_wallets::{
    held_vector_accounts, install_landed_rotations, keys_to_sign_with, local_leaf_floor,
    local_vector_keys, moves_landed_unseen, next_key_target, recovery_attempts_left, reserve,
    reserve_leaf, reserve_named_leaf, reserve_recovery_leaf, sign_rotation, FloorsFrom, LeafError,
    LeafFor, LeafMarks, Reserved, RotationError, LEAVES_SKIPPED_WITHOUT_MARK,
};
pub use crate::wallets::vector_wallets::{moved_to, MigrationCandidate, MigrationTarget};

/// Our deployment of the Vector program, on devnet. A wallet's record keeps
/// the program it was made under, so this is only what a new one is made
/// under.
pub const PROGRAM_ID: Pubkey = vector_signer::ID;

/// The first byte of an `Advance`'s data.
pub const ADVANCE_DISCRIMINATOR: u8 = vector_signer::VectorInstruction::Advance as u8;

/// The first byte, and all, of a `Close`'s data.
pub const CLOSE_DISCRIMINATOR: u8 = vector_signer::VectorInstruction::Close as u8;

/// Bytes of an `Advance`'s data: the discriminator, then `valid_until` (a
/// slot, u64 little-endian), and nothing else.
pub const ADVANCE_DATA_LEN: usize = 1 + 8;

/// The `valid_until` of an `Advance` that never expires.
pub const NEVER_EXPIRES: u64 = u64::MAX;

/// Slots an authorization this app wraps stays valid for: about an hour at
/// 400 ms a slot. Long enough to carry it to a key on another device and
/// back, and to refresh the blockhash, which the signature does not cover;
/// short enough that a relay cannot hold it back for later, and that one
/// which failed on chain cannot be landed again much later by anyone.
pub const AUTHORIZATION_SLOTS: u64 = 9_000;

/// The `valid_until` for an `Advance` that `schemes` sign, wrapped at
/// `slot`. One with an XMSS signer never expires: if it lapsed
/// before landing, the only way on would be a second signature with the same
/// key or leaf, which gives the key away.
pub fn valid_until(slot: u64, schemes: impl IntoIterator<Item = SchemeId>) -> u64 {
    if schemes.into_iter().any(SchemeId::is_stateful) {
        NEVER_EXPIRES
    } else {
        slot.saturating_add(AUTHORIZATION_SLOTS)
    }
}
