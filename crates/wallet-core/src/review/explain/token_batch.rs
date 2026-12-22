//! What a token program's `Batch` runs: other instructions of the same program,
//! one after another. Both programs read the same layout. After the tag, each
//! instruction gives how many accounts it takes, how long its data is, and the
//! data; the accounts follow each other in the batch's own list, in that order.

use crate::ids::{TOKEN_2022_PROGRAM_ID, TOKEN_PROGRAM_ID};
use solana_instruction::Instruction;

const BATCH: u8 = 255;

/// The instructions of a `Batch`. `None` for any other instruction, and for a
/// batch the program refuses: an empty one, one inside another, one with an
/// instruction of no data, and one cut short. Accounts left over do not make it
/// refuse, so they do not keep the batch closed here either.
pub(in crate::review) fn parse(instruction: &Instruction) -> Option<Vec<Instruction>> {
    if ![TOKEN_PROGRAM_ID, TOKEN_2022_PROGRAM_ID].contains(&instruction.program_id) {
        return None;
    }
    let mut data = instruction.data.strip_prefix(&[BATCH])?;
    let mut accounts = &instruction.accounts[..];
    let mut instructions = Vec::new();
    while !data.is_empty() {
        let [count, length, rest @ ..] = data else {
            return None;
        };
        let (own, rest) = rest.split_at_checked(usize::from(*length))?;
        if matches!(own.first(), None | Some(&BATCH)) {
            return None;
        }
        let (taken, left) = accounts.split_at_checked(usize::from(*count))?;
        instructions.push(Instruction {
            program_id: instruction.program_id,
            accounts: taken.to_vec(),
            data: own.to_vec(),
        });
        (data, accounts) = (rest, left);
    }
    (!instructions.is_empty()).then_some(instructions)
}
