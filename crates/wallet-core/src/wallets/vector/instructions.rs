//! The programs' instructions, built here after every length and count has
//! been checked. `Withdraw` and `Close` come from the program's client
//! crate, `vector-signer`; the `Initialize`s, `Verify`s, `Advance` and
//! `Passthrough` are laid out here, as the program reads them: the crate
//! builds those only for keys it signs with itself, and the app builds them
//! before any key has signed, and for keys on other devices.
//!
//! Each builds for [`PROGRAM_ID`](super::PROGRAM_ID) and the verifiers of
//! [`SchemeId`]. A key is taken as its holder has it, and for XMSS it is
//! always the first key, which names the account after it has moved on.

use super::passthrough::{system_pda, PASSTHROUGH_DISCRIMINATOR};
use super::scheme::{address, commitment, initial_key, SchemeId};
use super::{VectorError, ADVANCE_DISCRIMINATOR, PROGRAM_ID};
use crate::ids::SYSTEM_PROGRAM_ID;
use solana_instruction::{AccountMeta, Instruction};
use solana_pubkey::Pubkey;
use solana_sdk_ids::sysvar::instructions::ID as INSTRUCTIONS_SYSVAR;
use std::collections::HashSet;

/// The first byte of an `Initialize`'s data, which the account's
/// `state_len` (u16 LE) follows, then the initial key in the first.
pub const INITIALIZE_DISCRIMINATOR: u8 = 2;

/// The first byte of a `Migrate`'s data, which the new key's `state_len`
/// (u16 LE) and its [`commitment`] follow.
pub const MIGRATE_DISCRIMINATOR: u8 = vector_signer::VectorInstruction::Migrate as u8;

/// Most accounts one instruction of a v1 message can list.
pub const MAX_INSTRUCTION_ACCOUNTS: usize = u8::MAX as usize;

/// Most accounts one `Passthrough` runs as: the runtime's limit on the
/// signers of one call, which the program keeps.
pub const MAX_PASSTHROUGH_SIGNERS: usize = vector_signer::MAX_PASSTHROUGH_SIGNERS;

/// Most accounts of one instruction a `Passthrough` runs: the program lays
/// each call out on its stack, with room for 64.
pub const MAX_INNER_ACCOUNTS: usize = 64;

/// What the `Verify`s of an advance name before its message is known. The
/// message does not depend on it: build with it, compute the message
/// ([`advance_message`](super::advance_message)), then
/// [`name_message`](super::name_message) before compiling.
pub const PENDING_MESSAGE: [u8; 32] = [0; 32];

/// The transactions that create the account of `key`, paid by `payer`, in
/// the order to send them: the `Initialize`s of each
/// ([`SchemeId::initialize_transactions`]). The first `Initialize` carries
/// the account's initial key; the program creates the account with it, and
/// it and each one after it append what the verifier's `Expand` returns,
/// until the account is complete. One transaction of one for every scheme
/// but ML-DSA-44, whose identity takes three, and MAYO-2, whose twelve
/// take six transactions.
///
/// Anyone may send them, and only `payer` signs: it pays the rent, each
/// `Initialize` topping it up as the account grows. They also finish an
/// account whose first `Initialize`s landed and a later one did not, and
/// change nothing in a complete one.
pub fn initialize(
    payer: &Pubkey,
    scheme: SchemeId,
    key: &[u8],
) -> Result<Vec<Vec<Instruction>>, VectorError> {
    initialize_from(payer, scheme, key, None)
}

/// [`initialize`], for the account of `key` as it is now: `len` bytes of it
/// created and not finished, or `None` when there is none yet. Only the
/// `Initialize`s still to come, with no key: the program continues the
/// account from its length, whoever sends them.
pub fn initialize_from(
    payer: &Pubkey,
    scheme: SchemeId,
    key: &[u8],
    len: Option<usize>,
) -> Result<Vec<Vec<Instruction>>, VectorError> {
    initialize_from_of(
        payer,
        scheme,
        key,
        len,
        scheme.initializes_per_transaction(),
    )
}

/// [`initialize_from`], with at most `per` `Initialize`s a transaction
/// ([`SchemeId::initialize_transactions_of`]): one, when two no longer fit
/// in one transaction's compute.
pub fn initialize_from_of(
    payer: &Pubkey,
    scheme: SchemeId,
    key: &[u8],
    len: Option<usize>,
    per: usize,
) -> Result<Vec<Vec<Instruction>>, VectorError> {
    let account = address(&PROGRAM_ID, scheme, key)?;
    initialize_at(payer, &account, scheme, key, len, per)
}

/// [`initialize_from_of`], for `account`, which `key` under `scheme` may
/// not name: one the program's `Migrate` gave that key ([`migrate`]).
///
/// `len` is the account's length when it is part way created, or `None`
/// when the first `Initialize` carries the key: there is no account yet, or
/// it holds the commitment to `key` a `Migrate` left. The program grows
/// either the same way from there, so they take the same transactions.
/// Each `Initialize` after the first carries no key, and continues the
/// account from where it is.
pub fn initialize_at(
    payer: &Pubkey,
    account: &Pubkey,
    scheme: SchemeId,
    key: &[u8],
    len: Option<usize>,
    per: usize,
) -> Result<Vec<Vec<Instruction>>, VectorError> {
    scheme.check_creatable(key)?;
    let initial = initial_key(scheme, key)?;
    let continued = Instruction {
        program_id: PROGRAM_ID,
        accounts: vec![
            AccountMeta::new(*payer, true),
            AccountMeta::new(*account, false),
            AccountMeta::new_readonly(SYSTEM_PROGRAM_ID, false),
            AccountMeta::new_readonly(scheme.verifier(), false),
        ],
        data: [
            &[INITIALIZE_DISCRIMINATOR][..],
            &scheme.state_len().to_le_bytes(),
        ]
        .concat(),
    };
    let mut first = continued.clone();
    if len.is_none() {
        first.data.extend_from_slice(&initial);
    }
    let mut all = std::iter::once(first).chain(std::iter::repeat(continued));
    Ok(scheme
        .initialize_transactions_of(len, per)
        .iter()
        .map(|&count| all.by_ref().take(count).collect())
        .collect())
}

/// The program's `Migrate`: name the key `key` of `scheme` for `account`,
/// in place of the one it has, by its [`commitment`]. The address, its
/// seed, its system PDA and what they hold stay. From then the account
/// holds only the commitment and a cleared nonce: nothing acts for it, the
/// key it had included, until `key`'s `Initialize`s
/// ([`initialize_at`] with no length) land, which anyone may send.
///
/// It runs only inside a `Passthrough` that signs as the account itself
/// ([`account_passthrough`]), signed by the key the account holds now:
/// [`wrap_migrate`](crate::wallets::relay::wrap_migrate) builds the whole
/// transaction. The new key does not sign, and only its verifier can
/// refuse it, at its first `Initialize`: a key nobody can sign with, or
/// whose bytes are lost, loses the account.
///
/// The program names a payer, which signs, and the System program after
/// the verifier: the payer tops up the rent of an identity under 32 bytes,
/// which grows to hold the commitment. Every identity of the app's schemes
/// is 32 bytes or more, so the account never grows here and nothing is
/// drawn. The payer named is the account itself, which signs already: what
/// the key signs then names no fee payer, which an XMSS [`rotation`] needs.
pub fn migrate(account: &Pubkey, scheme: SchemeId, key: &[u8]) -> Result<Instruction, VectorError> {
    scheme.check_creatable(key)?;
    Ok(Instruction {
        program_id: PROGRAM_ID,
        accounts: vec![
            AccountMeta::new(*account, true),
            AccountMeta::new_readonly(scheme.verifier(), false),
            AccountMeta::new(*account, true),
            AccountMeta::new_readonly(SYSTEM_PROGRAM_ID, false),
        ],
        data: [
            &[MIGRATE_DISCRIMINATOR][..],
            &scheme.state_len().to_le_bytes(),
            &commitment(scheme, key)?,
        ]
        .concat(),
    })
}

/// One account of an advance: the scheme of the key that signs for it now,
/// the account, the update of its state its `Verify` carries, and its
/// signature.
///
/// `update` is empty for a scheme whose key never changes. For XMSS it is
/// the leaf after the one that signs ([`xmss_update`](super::xmss_update)),
/// which `Advance` stores as the lowest that may sign next. A signature
/// not made yet is zeros of its scheme's length.
#[derive(Clone, Copy, Debug)]
pub struct AdvanceEntry<'a> {
    pub scheme: SchemeId,
    /// The program's account. Its address names the key it was created
    /// with, which is not the one that signs once `Migrate` moved it.
    pub account: Pubkey,
    pub update: &'a [u8],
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
    let accounts = check_signers(signers.iter().map(|entry| entry.account))?;
    for entry in signers {
        entry.scheme.check_update(entry.update)?;
        entry.scheme.check_signature(entry.signature)?;
    }
    // Each signer's `Verify`, by its verifier: the account and the message,
    // which no account is at, both read-only.
    let message = Pubkey::new_from_array(*message);
    let verifies = signers
        .iter()
        .zip(&accounts)
        .map(|(entry, account)| Instruction {
            program_id: entry.scheme.verifier(),
            accounts: vec![
                AccountMeta::new_readonly(*account, false),
                AccountMeta::new_readonly(message, false),
            ],
            data: verify_data(entry.scheme, entry.update, entry.signature),
        });
    // Then the `Advance`: every account, writable, then the instructions
    // sysvar; its data the last slot it may land in.
    let mut listed: Vec<AccountMeta> = accounts
        .iter()
        .map(|account| AccountMeta::new(*account, false))
        .collect();
    listed.push(AccountMeta::new_readonly(INSTRUCTIONS_SYSVAR, false));
    let advance = Instruction {
        program_id: PROGRAM_ID,
        accounts: listed,
        data: [&[ADVANCE_DISCRIMINATOR][..], &valid_until.to_le_bytes()].concat(),
    };
    Ok(verifies.chain([advance]).collect())
}

/// The `Verify` data of one signer of `scheme`: for one with a state its
/// one update, `update` over the whole state (the count, the offset and the
/// length, then the bytes), then the signature; for any other the signature
/// alone. What [`advance`] lays out, for writing a signature in place.
pub fn verify_data(scheme: SchemeId, update: &[u8], signature: &[u8]) -> Vec<u8> {
    if !scheme.is_stateful() {
        return signature.to_vec();
    }
    let len = u16::try_from(update.len()).unwrap_or(u16::MAX);
    [
        &[1][..],
        &0u16.to_le_bytes(),
        &len.to_le_bytes(),
        update,
        signature,
    ]
    .concat()
}

/// A transaction that only moves the XMSS `account` to `next_key`, another
/// XMSS key: the `Verify` of its key at the leaf before `update` on
/// `message`, with `signature`, the `Advance`, and a `Passthrough` of the
/// account's `Migrate` to `next_key`, and nothing else the signature
/// covers. It never expires: one whose signature lapsed would have to sign
/// again with the same leaf.
///
/// `next_key`'s `Initialize` ([`initialize_at`] with no length) finishes
/// the move, in a transaction of its own: in this one the signature would
/// cover its payer. Until it lands nothing acts for the account; anyone
/// may send it.
pub fn rotation(
    account: Pubkey,
    update: &[u8],
    next_key: &[u8],
    message: &[u8; 32],
    signature: &[u8],
) -> Result<Vec<Instruction>, VectorError> {
    let mut instructions = advance(
        message,
        super::NEVER_EXPIRES,
        &[AdvanceEntry {
            scheme: SchemeId::Xmss,
            account,
            update,
            signature,
        }],
    )?;
    let migrate = migrate(&account, SchemeId::Xmss, next_key)?;
    instructions.push(account_passthrough(account, &[migrate])?);
    Ok(instructions)
}

/// What the key of `account` signs in a [`rotation`] at `nonce`. The
/// transaction holds nothing but the advance and the move, which name no fee
/// payer, so this is the same whoever pays and whatever its blockhash and
/// compute limits: the device that holds the key can make it without a
/// node.
pub fn rotation_message(
    account: Pubkey,
    update: &[u8],
    next_key: &[u8],
    nonce: &[u8; 32],
) -> Result<[u8; 32], VectorError> {
    // An address the transaction does not list, so the fee payer's flags
    // touch none of its accounts.
    let anyone = Pubkey::new_from_array([0xfe; 32]);
    let zeros = vec![0; SchemeId::Xmss.signature_len()];
    let instructions = rotation(account, update, next_key, &PENDING_MESSAGE, &zeros)?;
    super::advance_message(&instructions, &anyone, &[*nonce])
}

/// Check what an advance lists: at least one account, no account twice,
/// and all of them in one instruction.
fn check_signers(
    signers: impl ExactSizeIterator<Item = Pubkey>,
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
    for account in signers {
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
    multi_passthrough(&[address(&PROGRAM_ID, scheme, key)?], instructions)
}

/// Run `instructions` as every wallet of `signers`, given as the program's
/// account of each. Each signs as its account's system
/// PDA, the wallet's address, which the System program owns: it can pay rent
/// and send SOL like any wallet, which the account, holding data, cannot.
/// Each instruction is signed by whichever of them it names, so
/// instructions of several wallets share one `Passthrough`. The
/// transaction's advance has to list every account.
pub fn multi_passthrough(
    signers: &[Pubkey],
    instructions: &[Instruction],
) -> Result<Instruction, VectorError> {
    passthrough_as(signers, RunAs::SystemPda, instructions)
}

/// Run `instructions` as `account` itself, not as its system PDA: what
/// only the account may sign, which is its own `Close` ([`close`]) and
/// `Migrate` ([`migrate`]). The transaction's advance has to list the
/// account.
///
/// The app builds this only around the close and the move it makes itself
/// ([`wrap_close`](crate::wallets::relay::wrap_close),
/// [`wrap_migrate`](crate::wallets::relay::wrap_migrate)). A transaction
/// from elsewhere is wrapped for the wallet's address alone, so nothing a
/// site sends runs as the account.
pub fn account_passthrough(
    account: Pubkey,
    instructions: &[Instruction],
) -> Result<Instruction, VectorError> {
    passthrough_as(&[account], RunAs::Account, instructions)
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
    signers: &[Pubkey],
    run_as: RunAs,
    instructions: &[Instruction],
) -> Result<Instruction, VectorError> {
    if signers.is_empty() {
        return Err(VectorError::NoSigners);
    }
    if signers.len() > MAX_PASSTHROUGH_SIGNERS {
        return Err(VectorError::TooManyPassthroughSigners(signers.len()));
    }
    let mut accounts = Vec::with_capacity(signers.len());
    for &account in signers {
        if accounts.contains(&account) {
            return Err(VectorError::SignerTwice(account));
        }
        accounts.push(account);
    }
    check_inner(signers.len(), instructions)?;
    // Who each account signs as: itself, or its system PDA.
    let (flag, signs_as): (u8, Vec<Pubkey>) = match run_as {
        RunAs::Account => (0, accounts.clone()),
        RunAs::SystemPda => (1, accounts.iter().map(system_pda).collect()),
    };
    // Accounts: the instructions sysvar, the accounts it runs as, then each
    // instruction's program and accounts. The program gives the accounts
    // their signatures as it calls, so none is a signer here.
    let mut metas = vec![AccountMeta::new_readonly(INSTRUCTIONS_SYSVAR, false)];
    metas.extend(
        accounts
            .iter()
            .map(|account| AccountMeta::new_readonly(*account, false)),
    );
    // Data: the discriminator, the number of accounts and each one's flag,
    // the number of instructions, and each one's number of accounts, the
    // number of its accounts that sign and the index of each, in order, its
    // data length (u16 LE) and data.
    let mut data = vec![PASSTHROUGH_DISCRIMINATOR, accounts.len() as u8];
    data.extend(std::iter::repeat_n(flag, accounts.len()));
    data.push(instructions.len() as u8);
    for instruction in instructions {
        metas.push(AccountMeta::new_readonly(instruction.program_id, false));
        metas.extend(instruction.accounts.iter().map(|meta| AccountMeta {
            is_signer: meta.is_signer && !signs_as.contains(&meta.pubkey),
            ..meta.clone()
        }));
        data.push(instruction.accounts.len() as u8);
        let signing = signer_indices(instruction);
        data.push(signing.len() as u8);
        data.extend_from_slice(&signing);
        data.extend_from_slice(&(instruction.data.len() as u16).to_le_bytes());
        data.extend_from_slice(&instruction.data);
    }
    Ok(Instruction {
        program_id: PROGRAM_ID,
        accounts: metas,
        data,
    })
}

/// The index of each account of `instruction` that signs, in order: what a
/// `Passthrough` names for it, and which the program gives its signature as
/// it calls, as the account or the system PDA it runs as, or passes on as
/// the transaction signed it.
pub(super) fn signer_indices(instruction: &Instruction) -> Vec<u8> {
    (0..=u8::MAX)
        .zip(&instruction.accounts)
        .filter(|(_, meta)| meta.is_signer)
        .map(|(index, _)| index)
        .collect()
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
    let account = address(&PROGRAM_ID, scheme, key)?;
    Ok(vector_signer::create_withdraw_instruction(
        &account, receiver, lamports,
    ))
}

/// Close `account` and send what it holds to `receiver`. It runs
/// only inside a `Passthrough` that signs as the account itself
/// ([`account_passthrough`]), and not in the slot the account was created
/// in. [`wrap_close`](crate::wallets::relay::wrap_close) builds the whole
/// transaction. Any scheme's account closes, XMSS too: created again, it
/// starts over at its first key, at leaf 0.
pub fn close(account: &Pubkey, receiver: &Pubkey) -> Instruction {
    vector_signer::create_close_instruction(account, receiver)
}
