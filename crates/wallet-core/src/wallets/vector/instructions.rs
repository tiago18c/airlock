//! The programs' instructions, built by the client crate after every length
//! and count has been checked here. The crate's builders `assert!` on what
//! they are given, and nothing the app is handed may reach one unchecked.
//!
//! Each builds for [`PROGRAM_ID`](super::PROGRAM_ID), the program the crate
//! was compiled for, and the verifiers it was compiled with. A key is taken
//! as its holder has it, and for Winternitz and XMSS it is always the first
//! key, which names the account after it has moved on.

use super::advance::{VERIFY_KEEPS_KEY, VERIFY_NEXT_KEY};
use super::scheme::{address, identity, SchemeId};
use super::VectorError;
use solana_instruction::Instruction;
use solana_pubkey::Pubkey;
use std::collections::HashSet;

/// Most accounts one instruction of a v1 message can list.
pub const MAX_INSTRUCTION_ACCOUNTS: usize = u8::MAX as usize;

/// Most accounts one `Passthrough` runs as: the runtime's limit on the
/// signers of one call, which the program keeps.
pub const MAX_PASSTHROUGH_SIGNERS: usize = vector_core::MAX_PASSTHROUGH_SIGNERS;

/// Most accounts of one instruction a `Passthrough` runs: the program lays
/// each call out on its stack, with room for 64.
pub const MAX_INNER_ACCOUNTS: usize = 64;

/// What the `Verify`s of an advance name before its message is known. The
/// message does not depend on it: build with it, compute the message
/// ([`advance_message`](super::advance_message)), then
/// [`name_message`](super::name_message) before compiling.
pub const PENDING_MESSAGE: [u8; 32] = [0; 32];

/// The `Initialize` that creates the account of `key`, for a scheme whose
/// identity fits a transaction: every scheme but ML-DSA-44
/// ([`initialize_mldsa44`]). Anyone may send it, and `payer` pays the rent.
pub fn initialize(
    payer: &Pubkey,
    scheme: SchemeId,
    key: &[u8],
) -> Result<Vec<Instruction>, VectorError> {
    scheme.check_creatable(key)?;
    if scheme.needs_scratch() {
        return Err(VectorError::NeedsScratch);
    }
    Ok(vec![vector_core::create_initialize_instruction(
        payer,
        &scheme.verifier(),
        &identity(scheme, key)?,
    )])
}

/// Every instruction that creates the ML-DSA-44 account of `key`, for one
/// transaction that `payer` and `scratch` both sign: `scratch` is created
/// with `scratch_lamports`, the rent for
/// [`MLDSA44_SCRATCH_LEN`](super::MLDSA44_SCRATCH_LEN) bytes; the verifier
/// expands the key into it; `Initialize` copies it into the account, three
/// times, since an account grows 10,240 bytes an instruction; and the
/// verifier closes `scratch`, back to `payer`. `scratch` is a new keypair,
/// used once.
pub fn initialize_mldsa44(
    payer: &Pubkey,
    scratch: &Pubkey,
    scratch_lamports: u64,
    key: &[u8],
) -> Result<Vec<Instruction>, VectorError> {
    let scheme = SchemeId::MlDsa44;
    scheme.check_creatable(key)?;
    let key: &[u8; vector_core::MLDSA44_PUBLIC_KEY_LEN] =
        key.try_into().map_err(|_| scheme.wrong_key(key))?;
    Ok(vector_core::create_initialize_mldsa44(
        payer,
        scratch,
        scratch_lamports,
        key,
    ))
}

/// One account of an advance: its scheme, the key it was created with (as
/// its holder has it), what it holds next, and its signature.
///
/// `next_key` is empty for a scheme whose key never changes. For
/// Winternitz it is a new key. For XMSS it is an identity
/// ([`xmss_next_key`](super::xmss_next_key)): the key the account holds now
/// with the leaf after the one that signs, or a new key at leaf 0. A
/// signature not made yet is zeros of its scheme's length.
#[derive(Clone, Copy, Debug)]
pub struct AdvanceEntry<'a> {
    pub scheme: SchemeId,
    pub key: &'a [u8],
    pub next_key: &'a [u8],
    pub signature: &'a [u8],
}

/// The instructions of an advance for `signers`: the `Verify` of each, in
/// order, on `message`, then the `Advance`. Put them together, in this
/// order. Past slot `valid_until` the program refuses it; every signature
/// covers it ([`valid_until`](super::valid_until) picks one).
///
/// Every signer signs `message`, which the instructions around these and
/// every signer's nonce make; until it is known, pass [`PENDING_MESSAGE`]
/// and name it later.
pub fn advance(
    message: &[u8; 32],
    valid_until: u64,
    signers: &[AdvanceEntry],
) -> Result<Vec<Instruction>, VectorError> {
    check_signers(signers.iter().map(|entry| (entry.scheme, entry.key)))?;
    let identities = signers
        .iter()
        .map(|entry| {
            entry.scheme.check_next_key(entry.next_key)?;
            entry.scheme.check_signature(entry.signature)?;
            identity(entry.scheme, entry.key)
        })
        .collect::<Result<Vec<_>, _>>()?;
    let verifiers: Vec<Pubkey> = signers
        .iter()
        .map(|entry| entry.scheme.verifier())
        .collect();
    let signed: Vec<_> = signers
        .iter()
        .zip(&identities)
        .zip(&verifiers)
        .map(|((entry, identity), verifier)| {
            (
                vector_core::AdvanceSigner {
                    next_key: entry.next_key,
                    ..vector_core::AdvanceSigner::new(verifier, identity)
                },
                entry.signature,
            )
        })
        .collect();
    let valid_until = (valid_until != super::NEVER_EXPIRES).then_some(valid_until);
    Ok(vector_core::create_advance_instructions(
        message,
        &signed,
        valid_until,
    ))
}

/// The `Verify` data of one signer: the flag, its next key, its signature.
/// What [`advance`] lays out, for writing a signature in place.
pub fn verify_data(next_key: &[u8], signature: &[u8]) -> Vec<u8> {
    let flag = if next_key.is_empty() {
        VERIFY_KEEPS_KEY
    } else {
        VERIFY_NEXT_KEY
    };
    [&[flag][..], next_key, signature].concat()
}

/// A transaction that only moves the account of `key` (its first key) to
/// `next_key`: its `Verify` on `message` with `signature`, and the
/// `Advance`, and nothing else the signature covers. It never expires: only
/// a Winternitz or XMSS account names a next key, and one whose signature
/// lapsed would have to sign again with the same key or leaf.
pub fn rotation(
    scheme: SchemeId,
    key: &[u8],
    next_key: &[u8],
    message: &[u8; 32],
    signature: &[u8],
) -> Result<Vec<Instruction>, VectorError> {
    advance(
        message,
        super::NEVER_EXPIRES,
        &[AdvanceEntry {
            scheme,
            key,
            next_key,
            signature,
        }],
    )
}

/// What the key of `key`'s account signs in a [`rotation`] at `nonce`. The
/// transaction holds nothing but the advance, which names no fee payer, so
/// this is the same whoever pays and whatever its blockhash and compute
/// limits: the device that holds the key can make it without a node.
pub fn rotation_message(
    scheme: SchemeId,
    key: &[u8],
    next_key: &[u8],
    nonce: &[u8; 32],
) -> Result<[u8; 32], VectorError> {
    // An address the advance does not list, so the fee payer's flags touch
    // none of its accounts.
    let anyone = Pubkey::new_from_array([0xfe; 32]);
    let zeros = vec![0; scheme.signature_len()];
    let instructions = rotation(scheme, key, next_key, &PENDING_MESSAGE, &zeros)?;
    super::advance_message(&instructions, &anyone, &[*nonce])
}

/// Check what an advance lists: at least one account, each key the length
/// of its scheme, no account twice, and all of them in one instruction.
fn check_signers<'a>(
    signers: impl ExactSizeIterator<Item = (SchemeId, &'a [u8])>,
) -> Result<Vec<Pubkey>, VectorError> {
    if signers.len() == 0 {
        return Err(VectorError::NoSigners);
    }
    // The accounts, then the instructions sysvar.
    if signers.len() + 1 > MAX_INSTRUCTION_ACCOUNTS {
        return Err(VectorError::TooManySigners(signers.len()));
    }
    let mut seen = HashSet::new();
    let mut accounts = Vec::with_capacity(signers.len());
    for (scheme, key) in signers {
        let account = address(&super::PROGRAM_ID, scheme, key)?;
        if !seen.insert(account) {
            return Err(VectorError::SignerTwice(account));
        }
        accounts.push(account);
    }
    Ok(accounts)
}

/// Run `instructions` as the wallet of `key`: the system PDA of its account,
/// which signs each of them. The transaction's advance has to list the
/// account.
pub fn passthrough(
    scheme: SchemeId,
    key: &[u8],
    instructions: &[Instruction],
) -> Result<Instruction, VectorError> {
    multi_passthrough(&[(scheme, key)], instructions)
}

/// Run `instructions` as every wallet of `signers`, given as scheme and the
/// key each account was created with. Each signs as its account's system
/// PDA, the wallet's address, which the System program owns: it can pay rent
/// and send SOL like any wallet, which the account, holding data, cannot.
/// Each instruction is signed by whichever of them it names, so
/// instructions of several wallets share one `Passthrough`. The
/// transaction's advance has to list every account.
pub fn multi_passthrough(
    signers: &[(SchemeId, &[u8])],
    instructions: &[Instruction],
) -> Result<Instruction, VectorError> {
    passthrough_as(signers, RunAs::SystemPda, instructions)
}

/// Run `instructions` as the account of `key` itself, not as its system
/// PDA: what only the account may sign, which is its own `Close`
/// ([`close`]). The transaction's advance has to list the account.
///
/// The app builds this only around the close it makes itself
/// ([`wrap_close`](crate::wallets::relay::wrap_close)). A transaction from
/// elsewhere is wrapped for the wallet's address alone, so nothing a site
/// sends runs as the account.
pub fn account_passthrough(
    scheme: SchemeId,
    key: &[u8],
    instructions: &[Instruction],
) -> Result<Instruction, VectorError> {
    passthrough_as(&[(scheme, key)], RunAs::Account, instructions)
}

/// Who the signers of a `Passthrough` sign as.
#[derive(Clone, Copy)]
enum RunAs {
    /// Each account's system PDA, the wallet's address (flag 1).
    SystemPda,
    /// Each account itself (flag 0).
    Account,
}

fn passthrough_as(
    signers: &[(SchemeId, &[u8])],
    run_as: RunAs,
    instructions: &[Instruction],
) -> Result<Instruction, VectorError> {
    if signers.is_empty() {
        return Err(VectorError::NoSigners);
    }
    if signers.len() > MAX_PASSTHROUGH_SIGNERS {
        return Err(VectorError::TooManyPassthroughSigners(signers.len()));
    }
    let mut seen = HashSet::new();
    let mut identities = Vec::with_capacity(signers.len());
    for (scheme, key) in signers {
        let identity = identity(*scheme, key)?;
        let account = super::address_of_identity(&super::PROGRAM_ID, *scheme, &identity)?;
        if !seen.insert(account) {
            return Err(VectorError::SignerTwice(account));
        }
        identities.push(identity);
    }
    check_inner(signers.len(), instructions)?;
    let verifiers: Vec<Pubkey> = signers
        .iter()
        .map(|(scheme, _)| scheme.verifier())
        .collect();
    let listed: Vec<_> = verifiers
        .iter()
        .zip(&identities)
        .map(|(verifier, identity)| match run_as {
            RunAs::SystemPda => vector_core::PassthroughSigner::system(verifier, identity),
            RunAs::Account => vector_core::PassthroughSigner::vector(verifier, identity),
        })
        .collect();
    Ok(vector_core::create_passthrough_instruction(
        &listed,
        instructions,
    ))
}

/// Whether one `Passthrough` running as `signers` accounts can carry
/// `instructions`.
pub fn passthrough_fits(signers: usize, instructions: &[Instruction]) -> bool {
    signers <= MAX_PASSTHROUGH_SIGNERS && check_inner(signers, instructions).is_ok()
}

/// What one `Passthrough` can carry: 255 instructions, each with at most
/// [`MAX_INNER_ACCOUNTS`] accounts and 65,535 bytes of data, and every
/// account of all of them in the one list a message gives an instruction.
pub(super) fn check_inner(signers: usize, instructions: &[Instruction]) -> Result<(), VectorError> {
    if instructions.len() > usize::from(u8::MAX) {
        return Err(VectorError::TooManyInstructions(instructions.len()));
    }
    // The instructions sysvar and the accounts it runs as come first.
    let mut accounts = 1 + signers;
    for (index, instruction) in instructions.iter().enumerate() {
        if instruction.accounts.len() > MAX_INNER_ACCOUNTS {
            return Err(VectorError::InnerAccounts {
                index,
                found: instruction.accounts.len(),
            });
        }
        if instruction.data.len() > usize::from(u16::MAX) {
            return Err(VectorError::InnerData {
                index,
                found: instruction.data.len(),
            });
        }
        accounts += 1 + instruction.accounts.len();
    }
    if accounts > MAX_INSTRUCTION_ACCOUNTS {
        return Err(VectorError::PassthroughAccounts(accounts));
    }
    Ok(())
}

/// Move `lamports` from the account of `key` to `receiver`. It runs only
/// inside that account's `Passthrough`, and never takes the account below
/// its rent: only [`close`] empties it.
pub fn withdraw(
    scheme: SchemeId,
    key: &[u8],
    receiver: &Pubkey,
    lamports: u64,
) -> Result<Instruction, VectorError> {
    Ok(vector_core::create_withdraw_subinstruction(
        &scheme.verifier(),
        &identity(scheme, key)?,
        receiver,
        lamports,
    ))
}

/// Close the account of `key` and send what it holds to `receiver`. It runs
/// only inside a `Passthrough` that signs as the account itself
/// ([`account_passthrough`]), and not in the slot the account was created
/// in. [`wrap_close`](crate::wallets::relay::wrap_close) builds the whole
/// transaction. Any scheme's account closes, Winternitz and XMSS
/// too: created again, it starts over at its first key, which for
/// Winternitz has already signed, and for XMSS at leaf 0.
pub fn close(scheme: SchemeId, key: &[u8], receiver: &Pubkey) -> Result<Instruction, VectorError> {
    Ok(vector_core::create_close_subinstruction(
        &scheme.verifier(),
        &identity(scheme, key)?,
        receiver,
    ))
}
