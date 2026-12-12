//! Vector: an account controlled by a key of one of several signing schemes
//! (`github.com/blueshift-gg/vector`, Vector 2.0 with verifier programs, as
//! our fork pins it).
//!
//! One program holds every account and checks no signature. A scheme is a
//! *verifier program*, which checks its keys' signatures. An account is a
//! program-derived address made from its verifier and the identity it was
//! created with (its key, in the form the verifier reads). Every signer of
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
//! A Winternitz key signs once and an XMSS key once per leaf, so their
//! `Verify` names what the account holds next. The message covers it.
//!
//! What is here needs no node: the schemes and their sizes, the identity
//! and address of a key, an account's data, the message of a transaction,
//! an advance and a `Passthrough` read back from one, the check of a
//! signature, and whether the app offers Vector wallets at all. The
//! instructions are built by the program's client crate, `vector-core` of
//! our fork, which compiles in [`PROGRAM_ID`] and the verifiers' IDs, and a
//! signature is checked by the verifier programs' own code.

use solana_pubkey::Pubkey;

mod account;
mod advance;
mod digest;
mod instructions;
mod keys;
mod offer;
mod passthrough;
mod phrase;
mod scheme;
mod sign;
mod xmss;

#[cfg(test)]
mod core_tests;
#[cfg(test)]
mod digest_tests;
#[cfg(test)]
mod instruction_tests;
#[cfg(test)]
mod tests;

pub use crate::error::VectorError;
pub use account::VectorAccount;
pub use advance::{
    advance_accounts, advance_valid_until, name_message, read_advance, ReadAdvance, ReadSigner,
    VERIFY_KEEPS_KEY, VERIFY_NEXT_KEY,
};
pub use digest::{advance_message, demoted_writable, signed_nonce};
pub use instructions::{
    account_passthrough, advance, close, initialize, initialize_mldsa44, multi_passthrough,
    passthrough, passthrough_fits, rotation, rotation_message, verify_data, withdraw, AdvanceEntry,
    MAX_INNER_ACCOUNTS, MAX_INSTRUCTION_ACCOUNTS, MAX_PASSTHROUGH_SIGNERS, PENDING_MESSAGE,
};
pub use keys::{
    new_falcon512_authority, new_held_key, new_mldsa44_authority, new_rotating_key,
    new_winternitz_authority, new_xmss_authority, parse_public_key, winternitz_from_seed,
    xmss_from_seed,
};
pub use offer::{scheme_offered, signs_here};
pub use passthrough::{
    parse_passthrough, rewrite_passthrough, system_pda, system_pda_under, Passthrough,
    PassthroughSigner, PASSTHROUGH_DISCRIMINATOR,
};
pub use phrase::{
    find_phrase_key, find_tree_key, made_from_phrase, new_key_phrase, normalize_key_phrase,
    phrase_key, phrase_seed, tree_key, PHRASE_SEARCH_AHEAD,
};
pub use scheme::{
    address, address_of_identity, identity, seed, split_xmss, wallet_address, xmss_next_key,
    SchemeId, HEADER_LEN, MLDSA44_SCRATCH_LEN, VECTOR_SEED,
};
pub use sign::{signed_message, verify, VectorKey, VectorSigner};
pub use xmss::{
    leaf_status_note, leaves_left, leaves_used, must_rotate, salt_of_signature, warn_leaves,
    XmssRetry, XmssRetryCache, XMSS_FORCE_ROTATE_USED, XMSS_LEAVES, XMSS_RECOVERY_FROM,
    XMSS_RECOVERY_LEAVES, XMSS_SALT_LEN, XMSS_SALT_OFFSET, XMSS_WARN_USED,
};

// What a wallet of this device does with its Vector account, named under this
// module too, so callers keep one path for both.
pub use crate::wallets::vector_wallets::{account_state, adopt_account_state, Adopted};
pub use crate::wallets::vector_wallets::{
    held_vector_accounts, install_landed_rotations, keys_to_sign_with, local_leaf_floor,
    local_vector_keys, next_key_target, offered, recovery_attempts_left, reserve, reserve_leaf,
    reserve_named_leaf, reserve_recovery_leaf, sign_rotation, FloorsFrom, LeafError, LeafFor,
    LeafMarks, Reserved, RotationError, LEAVES_SKIPPED_WITHOUT_MARK,
};

/// Our deployment of the Vector program, on devnet. A wallet's record keeps
/// the program it was made under, so this is only what a new one is made
/// under.
pub const PROGRAM_ID: Pubkey = vector_core::PROGRAM_ID;

/// The first byte of an `Advance`'s data.
pub const ADVANCE_DISCRIMINATOR: u8 = vector_core::ADVANCE_DISCRIMINATOR;

/// The first byte, and all, of a `Close`'s data.
pub const CLOSE_DISCRIMINATOR: u8 = vector_core::CLOSE_DISCRIMINATOR;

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
/// `slot`. One with a Winternitz or XMSS signer never expires: if it lapsed
/// before landing, the only way on would be a second signature with the same
/// key or leaf, which gives the key away.
pub fn valid_until(slot: u64, schemes: impl IntoIterator<Item = SchemeId>) -> u64 {
    if schemes.into_iter().any(SchemeId::is_stateful) {
        NEVER_EXPIRES
    } else {
        slot.saturating_add(AUTHORIZATION_SLOTS)
    }
}
