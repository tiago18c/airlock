//! A fee payer refilled by the wallet it pays for (D29).
//!
//! A programmatic signer or a Vector wallet cannot pay its own fees, so a
//! wallet that can pays them: an account's Ed25519 wallet, by default, for
//! the account's other wallets. Each transaction it pays for costs it the
//! fee, while the wallet that acts holds the funds. With the fee payer's
//! `refill_fees` set, a transaction the app rebuilds for such a wallet also
//! moves the fee back, from that wallet to the fee payer, inside what the
//! wallet authorizes. The amount is what the transaction pays, as
//! [`DecodedTx::fee_lamports`] reads it from the transaction itself.
//!
//! The refill is left out, and the transaction goes as it would have, when
//! the wallet that acts is the fee payer, when the transaction with it would
//! be over the size the chain takes, or when a balance read for the rebuild
//! says the wallet cannot pay it.
//!
//! Review names it from the transaction alone ([`refill_lamports`]), so a
//! device that only signs shows the same as the one that built it.

use crate::error::BuildError;
use crate::ids::SYSTEM_PROGRAM_ID;
use crate::tx::builder::compile_message_for;
#[cfg(test)]
use crate::tx::decode::decode_v1_transaction;
use crate::tx::decode::{decode_v1_like_transaction, DecodedTx, LAMPORTS_PER_SIGNATURE};
use solana_instruction::Instruction;
use solana_pubkey::Pubkey;

/// Compute units added to a transaction's stated limit for the refill: a
/// System transfer, called from inside an authorization or a `Passthrough`.
pub const REFILL_CU: u32 = 2_000;

/// What an account that holds no data must keep, at the least, to stay: the
/// rent exemption of an empty System account on every cluster today. A
/// transfer that leaves less than this, and more than nothing, fails.
pub const RENT_EXEMPT_EMPTY: u64 = 890_880;

/// The System program's `Transfer`: its index, then the lamports.
const TRANSFER: u32 = 2;
/// The System program's `CreateAccount`, which moves lamports too.
const CREATE_ACCOUNT: u32 = 0;

/// A refill the app is asked to add to a transaction it rebuilds.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct RefillAsk {
    /// The wallet the transaction acts as, which pays the fee back.
    pub from: Pubkey,
    /// The fee payer, whose `refill_fees` is set.
    pub to: Pubkey,
}

/// What became of a refill the app was asked to add.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Refill {
    /// It is in the transaction: `lamports` from `from` to `to`.
    Added {
        from: Pubkey,
        to: Pubkey,
        lamports: u64,
    },
    /// Left out: the transaction with it would be over the size the chain
    /// takes, or, for a vault, its proposal would go less far with it.
    DoesNotFit { from: Pubkey, to: Pubkey },
    /// Left out: the balance read for the rebuild says `from` cannot pay
    /// `lamports` besides what the transaction already moves out of it.
    CannotPay {
        from: Pubkey,
        to: Pubkey,
        lamports: u64,
        balance: u64,
    },
}

/// The System transfer that pays `lamports` back from `from` to `to`.
pub fn refill_instruction(from: &Pubkey, to: &Pubkey, lamports: u64) -> Instruction {
    solana_system_interface::instruction::transfer(from, to, lamports)
}

/// `tx` with the refill of `ask` at the end of its instructions, for
/// `lamports`, before it is wrapped for the wallet that acts.
///
/// It is compiled with `ask.from` paying, so the fee payer is a signer of
/// it only where another instruction already needs it to be: in the refill
/// it only receives. The wrap that follows names the real fee payer, as it
/// would have without the refill. The compute limit, when one
/// is stated, grows by [`REFILL_CU`]. Too large a result is
/// [`BuildError::TooLarge`].
pub fn with_refill(
    tx: &DecodedTx,
    ask: &RefillAsk,
    lamports: u64,
) -> Result<DecodedTx, BuildError> {
    let mut instructions = tx.native_instructions();
    instructions.push(refill_instruction(&ask.from, &ask.to, lamports));
    let mut budget = tx.budget;
    budget.compute_unit_limit = budget
        .compute_unit_limit
        .map(|limit| limit.saturating_add(REFILL_CU));
    let wire = compile_message_for(
        &ask.from,
        &instructions,
        tx.lifetime,
        budget.config(),
        &tx.typed_signers(),
    )?
    .wire;
    decode_v1_like_transaction(&wire).map_err(|err| BuildError::Message(err.to_string()))
}

/// Lamports `instructions` move out of `from` by System transfers and
/// account creations: what they spend before the refill would.
pub fn moved_out(instructions: &[Instruction], from: &Pubkey) -> u64 {
    instructions
        .iter()
        .filter(|ix| {
            ix.program_id == SYSTEM_PROGRAM_ID
                && ix.accounts.first().map(|meta| &meta.pubkey) == Some(from)
        })
        .filter_map(|ix| system_lamports(&ix.data, &[TRANSFER, CREATE_ACCOUNT]))
        .fold(0u64, u64::saturating_add)
}

/// What a Squads vault pays back to the fee payer (D29), written once into
/// the vault's message when the app builds it, from `carrying`, the
/// transaction that stores it:
///
/// - the fee of `carrying` itself, which creates the vault transaction and
///   its proposal, with whatever approvals it carries, and runs it too when
///   it `executes`, or runs it at once on a smart account;
/// - when it does not execute, one more transaction, the execution, at one
///   signature for the fee payer, one for the acting member when
///   `member_signs` (a key that is not the fee payer), and the priority fee
///   `carrying` sets.
///
/// Not covered: approvals sent later by other members or with other fee
/// payers, the rent the fee payer puts into the vault transaction's and
/// proposal's accounts, and anything at all when the proposal is rejected
/// or cancelled, since the vault's message, and the refill in it, never
/// runs.
pub fn squads_refill_lamports(carrying: &DecodedTx, executes: bool, member_signs: bool) -> u64 {
    if executes {
        return carrying.fee_lamports();
    }
    let signatures = 1 + u64::from(member_signs);
    let execution = signatures
        .saturating_mul(LAMPORTS_PER_SIGNATURE)
        .saturating_add(carrying.budget.priority_fee.unwrap_or(0));
    carrying.fee_lamports().saturating_add(execution)
}

/// Whether a wallet holding `balance` can pay `lamports` back after the
/// `spent` the transaction already moves out of it: it has them, and what is
/// left is either nothing or enough for the account to stay.
pub fn can_pay(balance: u64, spent: u64, lamports: u64) -> bool {
    let Some(left) = balance.checked_sub(spent.saturating_add(lamports)) else {
        return false;
    };
    left == 0 || left >= RENT_EXEMPT_EMPTY
}

/// The fee a transaction costs its fee payer, as Review reads it from the
/// transaction alone: what a refill pays back.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct PaidFee {
    pub payer: Pubkey,
    pub lamports: u64,
}

impl PaidFee {
    /// The fee `tx` pays, and who pays it.
    pub fn of(tx: &DecodedTx) -> Option<Self> {
        Some(Self {
            payer: tx.fee_payer()?,
            lamports: tx.fee_lamports(),
        })
    }
}

/// The lamports of a System `Transfer` that pays the fee payer back exactly
/// the fee of its transaction, `paid`, from another account: a refill,
/// however it got there, at the top level or inside an authorization.
/// `None` for any other instruction.
///
/// Read from the transaction alone, so the device that signs and the one
/// that built it name the same instruction.
pub fn refill_lamports(
    paid: &PaidFee,
    program_id: &Pubkey,
    accounts: &[Pubkey],
    data: &[u8],
) -> Option<u64> {
    if *program_id != SYSTEM_PROGRAM_ID {
        return None;
    }
    let [from, to] = accounts else {
        return None;
    };
    if *to != paid.payer || *from == paid.payer {
        return None;
    }
    let lamports = system_lamports(data, &[TRANSFER])?;
    (lamports == paid.lamports).then_some(lamports)
}

/// The lamports of a System instruction of one of `kinds`, which all start
/// with their index and then the lamports.
fn system_lamports(data: &[u8], kinds: &[u32]) -> Option<u64> {
    let kind = u32::from_le_bytes(data.get(..4)?.try_into().ok()?);
    if !kinds.contains(&kind) {
        return None;
    }
    Some(u64::from_le_bytes(data.get(4..12)?.try_into().ok()?))
}

#[cfg(test)]
#[path = "refill_tests.rs"]
mod tests;
