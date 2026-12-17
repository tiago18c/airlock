//! The Ed25519 programmatic signer: sign now, let someone else submit later.
//!
//! One program does it (`github.com/solana-program/ed25519-programmatic-signer`).
//! Its `Execute` verifies each authority's Ed25519 signature over an
//! *authorization message*, consumes a nonce it holds so the same message
//! cannot run twice, and runs the message's instructions, signing as each
//! authority's derived address (its *programmatic signer*).
//!
//! So a transaction has two layers:
//!
//! ```text
//! relay transaction      fee payer signs; has a recent blockhash
//! └─ Execute             authority signatures + authorization message
//!    └─ instructions     signed for by the derived addresses
//! ```
//!
//! The authorization message is a v1 message that is never a transaction:
//! its first instruction is the `ConsumeNonce` marker, which names the
//! program, the nonce account and the nonce authority, and its lifetime field
//! holds the nonce value. It has no blockhash and names no fee payer, so it
//! can be signed on an offline device at any time and relayed by any funded
//! wallet. The `Execute` carries its header and instructions and takes its
//! account keys from the instruction's own accounts.

use crate::limits::{MAX_ADDRESSES, MAX_SIGNATURES};
use solana_hash::Hash;
use solana_instruction::{AccountMeta, Instruction};
use solana_message::compiled_instruction::CompiledInstruction;
use solana_message::v1::{self, TransactionConfig};
use solana_message::MessageHeader;
use solana_pubkey::Pubkey;
use solana_signature::{Signature, SIGNATURE_BYTES};
use std::collections::{BTreeMap, BTreeSet};
use thiserror::Error;

pub use crate::idl::builtin::ED25519_SIGNER_PROGRAM_ID;

mod authorization;
mod nonce;
mod submit;

#[cfg(test)]
mod tests;

pub use authorization::*;
pub use nonce::*;
pub use submit::*;

const SLOT_HASHES_SYSVAR_ID: Pubkey =
    Pubkey::from_str_const("SysvarS1otHashes111111111111111111111111111");

/// Size of a signer nonce account: nonce, authority, slot it was initialized at.
pub const SIGNER_NONCE_LEN: usize = 72;

/// Lamports that are enough to keep a signer nonce account alive on any
/// cluster: two years of rent, at the highest rate Solana has charged, for its
/// data plus the 128 bytes every account is charged for. A cluster with a
/// lower rate needs less. The surplus stays in the account and comes back
/// when it is closed.
pub const SIGNER_NONCE_RENT_LAMPORTS: u64 = (128 + SIGNER_NONCE_LEN as u64) * 3_480 * 2;

const PROGRAMMATIC_SIGNER_SEED: &[u8] = b"programmatic-signer";
const NONCE_EXECUTE_TAG: &[u8] = b"spl-programmatic-signer::nonce::execute::v1";
const INITIALIZE_NONCE_TAG: u8 = 0;
pub(crate) const EXECUTE_TAG: u8 = 3;
const CONSUME_NONCE_TAG: u8 = 4;

#[derive(Debug, Error, Clone, PartialEq, Eq)]
pub enum ProgrammaticError {
    #[error("Add at least one instruction.")]
    NoInstructions,
    #[error("Add at least one authority.")]
    NoAuthorities,
    #[error("{authority} signs for {derived}, which no instruction needs as a signer and which is not the nonce authority.")]
    UnusedAuthority { authority: Pubkey, derived: Pubkey },
    #[error("This needs {count} signers. One authorization holds at most {max}.", max = MAX_SIGNATURES)]
    TooManySigners { count: usize },
    #[error("This touches {count} accounts. One authorization holds at most {max}.", max = MAX_ADDRESSES)]
    TooManyAccounts { count: usize },
    #[error("The signature from {0} is missing.")]
    MissingSignature(Pubkey),
    #[error("The signature from {0} does not match this authorization.")]
    BadSignature(Pubkey),
    #[error("{0} is not an authority of this authorization.")]
    NotAnAuthority(Pubkey),
    #[error("This is not an Execute instruction of the signer program.")]
    NotAnExecute,
    #[error("{0}")]
    Message(String),
}

/// The address the signer program signs as on behalf of `authority`.
///
/// This, not the authority's own key, is what a program sees as the signer.
/// Make it the Squads member, the token owner, the nonce authority.
pub fn programmatic_signer_address(authority: &Pubkey) -> Pubkey {
    Pubkey::find_program_address(
        &[PROGRAMMATIC_SIGNER_SEED, authority.as_ref()],
        &ED25519_SIGNER_PROGRAM_ID,
    )
    .0
}
