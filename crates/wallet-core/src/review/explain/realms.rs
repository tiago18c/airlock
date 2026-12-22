//! What a Realms `InsertTransaction` adds to a proposal: the instructions the
//! governance runs, signing as itself or its treasury, once the proposal
//! passes. Read from the instruction's own bytes in spl-governance's layout,
//! so it does not wait on the IDL pack.

use crate::ids::REALMS_GOVERNANCE_PROGRAM_ID;
use crate::reader::Reader;
use solana_instruction::Instruction;
use solana_pubkey::Pubkey;

const INSERT_TRANSACTION: u8 = 9;

/// A transaction added to a proposal, read back from the instruction that
/// adds it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(in crate::review) struct ProposalTransaction {
    pub governance: Pubkey,
    pub proposal: Pubkey,
    pub option_index: u8,
    pub transaction_index: u16,
    pub instructions: Vec<Instruction>,
}

impl ProposalTransaction {
    /// `None` when `instruction` is not a well-formed `InsertTransaction`.
    pub fn parse(instruction: &Instruction) -> Option<Self> {
        if instruction.program_id != REALMS_GOVERNANCE_PROGRAM_ID {
            return None;
        }
        let mut data = Reader(&instruction.data);
        if data.u8()? != INSERT_TRANSACTION {
            return None;
        }
        let option_index = data.u8()?;
        let transaction_index = u16::from_le_bytes(data.array()?);
        // The legacy hold-up time, which the program ignores.
        data.array::<4>()?;
        let instructions = data.instructions(usize::MAX, usize::MAX, usize::MAX)?;
        if !data.0.is_empty() {
            return None;
        }
        Some(Self {
            governance: instruction.accounts.first()?.pubkey,
            proposal: instruction.accounts.get(1)?.pubkey,
            option_index,
            transaction_index,
            instructions,
        })
    }
}
