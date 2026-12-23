//! Rebuilding a transaction so the Vector wallets it names as signers can
//! sign it. A wallet's address is its account's system PDA, which the
//! System program owns, so what it signs runs unchanged: a transfer, rent
//! for a new account, a token account it owns.
//!
//! ```text
//! before                         after
//!                                Verify       A: update, zeroed signature
//!                                Verify       B: update, zeroed signature
//!                                Verify       C: update, zeroed signature
//! ix 0  signed by A              Advance      A, B, C
//! ix 1  signed by B              Passthrough  A, B: ix 0, ix 1
//! ix 2  no Vector signer         ix 2
//! ix 3  signed by C              Passthrough  C: ix 3
//! ```
//!
//! Instructions next to each other that Vector accounts sign share one
//! `Passthrough`, which runs as every account they name, as far as one can
//! carry them. The order of the instructions is kept, and one that no
//! Vector account signs stays where it was. A precompile, or a program that
//! reads the instructions sysvar, sees what the site built.
//!
//! Every `Verify` names the message the accounts sign, which takes in every
//! account's nonce. The wrap is made online, with the accounts read from
//! the chain, so it is built with a placeholder, its message computed from
//! the nonces read, and named before the transaction is compiled.
//!
//! What a transaction asks is only ever signed as a wallet's address. The
//! two things that sign as the account itself are the app's own close of it
//! ([`wrap_close`]) and its move to another key ([`wrap_migrate`]), each
//! built here whole, with nothing from a site in it.

use super::*;
use crate::keys::typed::TypedSigners;
use crate::tx::builder::compile_message_for;
use crate::tx::decode::TxBudget;
use crate::wallets::programmatic::ED25519_SIGNER_PROGRAM_ID;
use crate::wallets::vector::{
    account_passthrough, advance, advance_message, close, demoted_writable, initialize_at, migrate,
    multi_passthrough, name_message, passthrough_fits, system_pda, valid_until, xmss_update,
    AdvanceEntry, SchemeId, VectorError, PENDING_MESSAGE, XMSS_LEAVES,
};
use solana_instruction::Instruction;

/// Compute units added for each `Passthrough`: reading what it carries and
/// the calls it makes, and deriving each wallet's system PDA (about 1,500).
/// What runs inside is counted in the stated limit.
pub const PASSTHROUGH_CU: u32 = 5_000;

/// Compute units an advance takes besides its signers' and its
/// `Passthrough`s': the `Advance` itself and the compute budget
/// instructions. Counted only to refuse what cannot fit
/// ([`refuse_compute`]).
pub const ADVANCE_BASE_CU: u32 = 5_000;

/// Compute units a close asks for besides its signature's and its
/// `Passthrough`'s: what the program's `Close` takes to empty the account
/// into the receiver. A whole close was measured on the deployed programs
/// at 7.0K CU for Ed25519, 40.0K for XMSS, 177K for
/// Falcon-512 and 262K for ML-DSA-44, each under what this limit asks.
pub const CLOSE_CU: u32 = 5_000;

/// A Vector account a transaction may be wrapped for.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct VectorWrap {
    /// The program's account, which the `Advance` lists. The wallet signs as
    /// its system PDA ([`VectorWrap::address`]).
    pub account: Pubkey,
    /// The scheme of the key that signs for the account now.
    pub scheme: SchemeId,
    /// The account's nonce, as the chain holds it now. The message every
    /// account signs takes in each one's.
    pub nonce: [u8; 32],
    /// The update of its state its `Verify` carries, which an XMSS account
    /// needs and no other scheme takes: the lowest leaf that may sign after,
    /// [`xmss_keep`] of the floor, which fixes the leaf it signs with.
    pub update: Option<Vec<u8>>,
}

impl VectorWrap {
    /// The wallet's address: the account's system PDA, which the
    /// transaction names as a signer and its `Passthrough` signs as.
    pub fn address(&self) -> Pubkey {
        system_pda(&self.account)
    }
}

/// The update an XMSS `Verify` carries when `floor` is the lowest leaf of
/// the account's key no signature may have used: the leaf after it,
/// `floor + 1`. The key then has to sign with leaf `floor`, and the device
/// that holds it refuses a leaf below its own count.
///
/// `floor` is the best the wrapping device knows: the account's
/// `next_leaf` on chain, raised to this device's own count when it holds
/// the key (`vector_wallets::local_leaf_floor`), or to the leaf the device
/// that holds the key asked to rebuild for.
pub fn xmss_keep(floor: u32) -> Result<Vec<u8>, VectorError> {
    // The last leaf only signs a move to another key.
    if floor.saturating_add(1) >= XMSS_LEAVES {
        return Err(VectorError::TreeExhausted);
    }
    Ok(xmss_update(floor + 1).to_vec())
}

/// Rebuild `tx` so that each of `accounts` it needs as a signer signs
/// through its `Verify` and one `Advance`, listed in the order of
/// `accounts`. A run of instructions they sign becomes one `Passthrough`, whichever of them signs
/// each one, so an instruction two of them sign runs too. A Squads clear
/// signing instruction they do not sign joins the run after it, so the
/// checks for a vote run in the same `Passthrough` as the vote.
///
/// Each wallet is named by its address, the account's system PDA, and the
/// `Passthrough` signs as it, so the instructions run unchanged. The new
/// transaction is paid for by `relay_payer` and lives on
/// `blockhash`. Its compute limit is the one `tx` stated, or the default
/// for its instructions, plus each signature's and each `Passthrough`'s.
///
/// Every `Verify` names the message of the new transaction at the nonces
/// `accounts` give, read from the chain with the plan.
///
/// `slot` is the cluster's slot now. The `Advance` stays valid for
/// [`AUTHORIZATION_SLOTS`](crate::wallets::vector::AUTHORIZATION_SLOTS)
/// after it, or never expires when an XMSS account signs
/// ([`valid_until`]).
pub fn wrap_for_vector(
    tx: &DecodedTx,
    accounts: &[VectorWrap],
    relay_payer: Pubkey,
    blockhash: Hash,
    slot: u64,
) -> Result<Vec<u8>, WrapError> {
    wrap_for_vector_for_signers(
        tx,
        accounts,
        relay_payer,
        blockhash,
        slot,
        &TypedSigners::new(),
    )
}

/// [`wrap_for_vector`], where `relay_payer` may be one of the typed signers
/// of `signers`, a key of a scheme other than Ed25519: the new transaction
/// is then a v2 one (SIMD-0759), with that signer's entry laid out. With
/// none among its signers it is what [`wrap_for_vector`] makes, byte for
/// byte.
pub fn wrap_for_vector_for_signers(
    tx: &DecodedTx,
    accounts: &[VectorWrap],
    relay_payer: Pubkey,
    blockhash: Hash,
    slot: u64,
    signers: &TypedSigners,
) -> Result<Vec<u8>, WrapError> {
    if tx.uses_durable_nonce {
        return Err(WrapError::DurableNonce);
    }
    // An `Execute` may already be here: the programmatic wrap runs first and
    // leaves instructions the Vector accounts do not sign at the top level.
    // An `Advance` means this wrap already ran.
    if !vector_accounts(tx).is_empty() {
        return Err(WrapError::AlreadyWrapped);
    }
    refuse_payer(accounts, relay_payer)?;

    let mut used: Vec<&VectorWrap> = Vec::new();
    let native = tx.native_instructions();
    let mut signings: Vec<Vec<&VectorWrap>> = native
        .iter()
        .map(|instruction| {
            accounts
                .iter()
                .filter(|wrap| {
                    instruction
                        .accounts
                        .iter()
                        .any(|meta| meta.is_signer && meta.pubkey == wrap.address())
                })
                .collect()
        })
        .collect();
    // A Squads clear signing instruction no Vector account signs, such as a
    // `verifyBufferHash`, runs in the `Passthrough` of the instructions after
    // it, with the vote it belongs to
    // (`crate::wallets::squads::moves_into_authorization`).
    for index in (0..native.len().saturating_sub(1)).rev() {
        if signings[index].is_empty()
            && crate::wallets::squads::moves_into_authorization(&native[index])
        {
            signings[index] = signings[index + 1].clone();
        }
    }
    // Runs of instructions, each with the accounts it runs as. A run no
    // Vector account signs has none and stays at the top level.
    let mut runs: Vec<(Vec<&VectorWrap>, Vec<Instruction>)> = Vec::new();
    for ((index, instruction), signing) in native.into_iter().enumerate().zip(signings) {
        if let Some(wrap) = signing.first() {
            // Only a Vector account signing between two programmatic
            // instructions lands in an `Execute`; it would run its whole
            // authorization inside the `Passthrough`.
            if instruction.program_id == ED25519_SIGNER_PROGRAM_ID {
                return Err(WrapError::VectorInsideSubmit {
                    instruction: index,
                    account: wrap.address(),
                });
            }
        }
        for wrap in &signing {
            if !used.iter().any(|seen| seen.account == wrap.account) {
                used.push(wrap);
            }
        }
        match runs.last_mut() {
            Some((signers, run)) if signers.is_empty() && signing.is_empty() => {
                run.push(instruction)
            }
            Some((signers, run)) if !signers.is_empty() && !signing.is_empty() => {
                let joined = joined(accounts, signers, &signing);
                run.push(instruction);
                if passthrough_fits(joined.len(), run) {
                    *signers = joined;
                } else {
                    // One `Passthrough` cannot take it: the next one does.
                    let instruction = run.pop().expect("just pushed");
                    runs.push((signing, vec![instruction]));
                }
            }
            _ => runs.push((signing, vec![instruction])),
        }
    }
    if used.is_empty() {
        return Err(WrapError::NothingToWrap);
    }
    // The Advance lists the accounts in the order given, not the order met.
    used.sort_by_key(|wrap| {
        accounts
            .iter()
            .position(|other| other.account == wrap.account)
    });

    let passthroughs = u32::try_from(
        runs.iter()
            .filter(|(signers, _)| !signers.is_empty())
            .count(),
    )
    .unwrap_or(u32::MAX);
    refuse_compute(&used, passthroughs)?;

    let mut body = Vec::new();
    for (signers, run) in runs {
        if signers.is_empty() {
            body.extend(run);
            continue;
        }
        let accounts: Vec<Pubkey> = signers.iter().map(|wrap| wrap.account).collect();
        body.push(multi_passthrough(&accounts, &run)?);
    }
    let instructions = authorize(&used, body, relay_payer, slot)?;
    let limit = compute_limit(tx.stated_cu_limit(), &used, passthroughs);
    let config = tx.budget.rebuilt_config(limit);
    Ok(compile_message_for(
        &relay_payer,
        &instructions,
        blockhash,
        config,
        &signers.clone().with(&tx.typed_signers()),
    )?
    .wire)
}

/// The transaction that closes the account of `wrap`: its `Verify`, the
/// `Advance`, and a `Passthrough` that signs as the account itself, not its
/// system PDA, around the program's `Close`, which sends everything the
/// account holds (its rent) to `receiver`.
///
/// ```text
/// Verify       the account: update, zeroed signature
/// Advance      the account
/// Passthrough  as the account (flag 0): Close(account, receiver)
/// ```
///
/// Everything else is as [`wrap_for_vector`] does it: paid by
/// `relay_payer`, which may be neither the account nor its address; on
/// `blockhash`; the `Verify` names the message at `wrap.nonce`, with
/// `wrap.update` (an XMSS account's leaf after the one it signs with);
/// valid as [`valid_until`] of
/// `slot` says; and a compute limit of [`CLOSE_CU`], plus the signature's
/// and the `Passthrough`'s.
///
/// Only this builds a `Passthrough` that runs as an account. What a site
/// sends is wrapped by [`wrap_for_vector`], which signs only as a wallet's
/// address, so a `Close` there runs as nothing and fails.
///
/// The receiver may be neither the account, which the program refuses, nor
/// the wallet's address, whose SOL could not be moved until the account is
/// created again. The chain decides the rest: the program refuses a close
/// in the slot the account was created in.
pub fn wrap_close(
    wrap: &VectorWrap,
    receiver: Pubkey,
    relay_payer: Pubkey,
    blockhash: Hash,
    slot: u64,
) -> Result<Vec<u8>, WrapError> {
    wrap_close_for_signers(
        wrap,
        receiver,
        relay_payer,
        blockhash,
        slot,
        &TypedSigners::new(),
    )
}

/// [`wrap_close`], where `relay_payer` may be one of the typed signers of
/// `signers`: see [`wrap_for_vector_for_signers`].
pub fn wrap_close_for_signers(
    wrap: &VectorWrap,
    receiver: Pubkey,
    relay_payer: Pubkey,
    blockhash: Hash,
    slot: u64,
    signers: &TypedSigners,
) -> Result<Vec<u8>, WrapError> {
    let wraps = std::slice::from_ref(wrap);
    refuse_payer(wraps, relay_payer)?;
    if receiver == wrap.account || receiver == wrap.address() {
        return Err(WrapError::CloseToItself(receiver));
    }
    let inner = close(&wrap.account, &receiver);
    let body = vec![account_passthrough(wrap.account, &[inner])?];
    let instructions = authorize(&[wrap], body, relay_payer, slot)?;
    let limit = compute_limit(CLOSE_CU, &[wrap], 1);
    let config = TxBudget::default().rebuilt_config(limit);
    Ok(compile_message_for(&relay_payer, &instructions, blockhash, config, signers)?.wire)
}

/// The transaction that moves the account of `wrap` to `key` of `scheme`:
/// its `Verify`, signed by the key it holds now, the `Advance`, a
/// `Passthrough` that signs as the account itself around the program's
/// `Migrate`, which names `key` by its commitment, and then `key`'s first
/// `Initialize`, which `relay_payer` pays the rent of.
///
/// ```text
/// Verify       the account: update, zeroed signature
/// Advance      the account
/// Passthrough  as the account (flag 0): Migrate(account, new verifier,
///              state_len, SHA256(new verifier || new key))
/// Initialize   payer, account, new verifier: state_len, new key
/// ```
///
/// The `Initialize` goes in the same transaction so that a key its verifier
/// refuses fails the whole of it, and the account keeps its key: named
/// alone, the account would wait for a key that never lands. The signature
/// covers it, payer and all.
///
/// Everything else is as [`wrap_close`] does it, with a compute limit of
/// [`SchemeId::migrate_cu`] of the new scheme plus the signature's and the
/// `Passthrough`'s. The address, its SOL and tokens stay; the account's
/// nonce is cleared and nothing signs for it until its new identity is
/// complete, which for ML-DSA-44 and MAYO-2 takes the `Initialize`s with no
/// key that follow ([`initialize_at`]).
///
/// The new key does not sign, so the caller makes sure a key this device
/// holds, or knows another device holds, is the one named: a key nobody
/// has loses the account.
pub fn wrap_migrate(
    wrap: &VectorWrap,
    scheme: SchemeId,
    key: &[u8],
    relay_payer: Pubkey,
    blockhash: Hash,
    slot: u64,
) -> Result<Vec<u8>, WrapError> {
    wrap_migrate_for_signers(
        wrap,
        scheme,
        key,
        relay_payer,
        blockhash,
        slot,
        &TypedSigners::new(),
    )
}

/// [`wrap_migrate`], where `relay_payer` may be one of the typed signers of
/// `signers`: see [`wrap_for_vector_for_signers`].
pub fn wrap_migrate_for_signers(
    wrap: &VectorWrap,
    scheme: SchemeId,
    key: &[u8],
    relay_payer: Pubkey,
    blockhash: Hash,
    slot: u64,
    signers: &TypedSigners,
) -> Result<Vec<u8>, WrapError> {
    let wraps = std::slice::from_ref(wrap);
    refuse_payer(wraps, relay_payer)?;
    let inner = migrate(&wrap.account, scheme, key)?;
    let first = initialize_at(&relay_payer, &wrap.account, scheme, key, None, 1)?
        .into_iter()
        .flatten()
        .next()
        .ok_or(VectorError::MalformedAdvance)?;
    let body = vec![account_passthrough(wrap.account, &[inner])?, first];
    let instructions = authorize(&[wrap], body, relay_payer, slot)?;
    let limit = compute_limit(scheme.migrate_cu(), &[wrap], 1);
    let config = TxBudget::default().rebuilt_config(limit);
    Ok(compile_message_for(&relay_payer, &instructions, blockhash, config, signers)?.wire)
}

/// A fee payer that is one of `accounts`, or one's address, cannot sign:
/// neither has a key.
fn refuse_payer(accounts: &[VectorWrap], relay_payer: Pubkey) -> Result<(), WrapError> {
    if accounts
        .iter()
        .any(|wrap| wrap.account == relay_payer || wrap.address() == relay_payer)
    {
        return Err(WrapError::PayerCannotSign(relay_payer));
    }
    Ok(())
}

/// `body` behind the advance of `used`: a `Verify` for each, in order, with
/// its update and a zeroed signature, then the `Advance`, valid as
/// [`valid_until`] of `slot` says. Every `Verify` names the message of the
/// whole, paid by `relay_payer`, at the nonces `used` give.
fn authorize(
    used: &[&VectorWrap],
    body: Vec<Instruction>,
    relay_payer: Pubkey,
    slot: u64,
) -> Result<Vec<Instruction>, WrapError> {
    let zeros: Vec<Vec<u8>> = used
        .iter()
        .map(|wrap| vec![0; wrap.scheme.signature_len()])
        .collect();
    let signers: Vec<AdvanceEntry> = used
        .iter()
        .zip(&zeros)
        .map(|(wrap, signature)| AdvanceEntry {
            scheme: wrap.scheme,
            account: wrap.account,
            update: wrap.update.as_deref().unwrap_or_default(),
            signature,
        })
        .collect();
    let expiry = valid_until(slot, used.iter().map(|wrap| wrap.scheme));
    let mut instructions = advance(&PENDING_MESSAGE, expiry, &signers)?;
    instructions.extend(body);
    if let Some(key) = demoted_writable(&instructions, &relay_payer) {
        return Err(VectorError::DemotedWritable(key).into());
    }
    let nonces: Vec<[u8; 32]> = used.iter().map(|wrap| wrap.nonce).collect();
    let message = advance_message(&instructions, &relay_payer, &nonces)?;
    name_message(&mut instructions, &message)?;
    Ok(instructions)
}

/// Refuse an advance that takes more than a transaction may use, naming
/// the schemes: the chain would stop it part way, after its fee was paid.
/// What it takes is what was measured, with no margin: each signer's
/// [`SchemeId::signature_cu`], each `Passthrough`'s [`PASSTHROUGH_CU`] and
/// the `Advance`'s own. What the wrapped instructions take is not counted:
/// the compute limit a transaction states is a ceiling, not what it uses (a
/// v1 transaction states 200,000 an instruction when its maker says
/// nothing), and counting it would refuse transactions that land. The
/// rebuild's simulation measures it. The margin goes only on the limit the
/// transaction asks for ([`compute_limit`]), which the cluster's maximum
/// caps.
fn refuse_compute(used: &[&VectorWrap], passthroughs: u32) -> Result<(), WrapError> {
    let units = used
        .iter()
        .map(|wrap| wrap.scheme.signature_cu())
        .fold(0, u32::saturating_add)
        .saturating_add(passthroughs.saturating_mul(PASSTHROUGH_CU))
        .saturating_add(ADVANCE_BASE_CU);
    if units <= MAX_CU_LIMIT {
        return Ok(());
    }
    let mut counted: Vec<(SchemeId, usize)> = Vec::new();
    for wrap in used {
        match counted
            .iter_mut()
            .find(|(scheme, _)| *scheme == wrap.scheme)
        {
            Some((_, count)) => *count += 1,
            None => counted.push((wrap.scheme, 1)),
        }
    }
    let schemes: Vec<String> = counted
        .into_iter()
        .map(|(scheme, count)| match count {
            1 => format!("one {}", scheme.label()),
            _ => format!("{count} {}", scheme.label()),
        })
        .collect();
    let schemes = match schemes.split_last() {
        Some((last, [])) => last.clone(),
        Some((last, rest)) => format!("{} and {last}", rest.join(", ")),
        None => String::new(),
    };
    Err(WrapError::TooMuchCompute { schemes, units })
}

/// `base`, what the wrapped instructions take, plus each signature's and
/// each `Passthrough`'s.
fn compute_limit(base: u32, used: &[&VectorWrap], passthroughs: u32) -> u32 {
    let signatures: u32 = used.iter().map(|wrap| wrap.scheme.advance_cu()).sum();
    base.saturating_add(signatures)
        .saturating_add(passthroughs.saturating_mul(PASSTHROUGH_CU))
}

/// The accounts of `run` and of `more` together, in the order `accounts`
/// gives them.
fn joined<'a>(
    accounts: &'a [VectorWrap],
    run: &[&'a VectorWrap],
    more: &[&'a VectorWrap],
) -> Vec<&'a VectorWrap> {
    accounts
        .iter()
        .filter(|wrap| {
            run.iter()
                .chain(more)
                .any(|other| other.account == wrap.account)
        })
        .collect()
}
