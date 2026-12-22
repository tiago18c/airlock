//! Squads multisigs: addresses and the instructions of a proposal's life.
//!
//! Two programs are covered. They share a design and differ in names, seeds
//! and a few accounts:
//!
//! - **v4** (`SQDS4ep…`): a *multisig* account, created from a throwaway key.
//! - **Smart account** (`SMRTzfY…`): a *settings* account, numbered by a
//!   counter in the program's own config.
//!
//! In both, the account that holds the funds (the *vault*) is a separate
//! address derived from the multisig. Spending from it takes four steps:
//! store the transaction, open a proposal for it, approve until the threshold
//! is met, execute. The smart account program can also run instructions at
//! once, when the members that sign together are enough (see `sync`). The
//! multisig changes itself (its members, threshold, time lock, spending
//! limits) through the same four steps, with a list of actions stored in
//! place of the instructions (see `change`, and `change_words` for what a
//! change says and leaves). A finished transaction's accounts can be closed
//! to return their rent (see `close`). What a stored vault transaction would
//! do if it ran now is asked of a node by simulating its instructions as a
//! transaction of their own (see `simulate`).
//!
//! Every instruction here is built, and every account read, from the
//! program's own public IDL, converted to Codama (`idls/squads-multisig.json`
//! and `idls/squads-smart-account.json`, see `builtin`), through the dynamic
//! client. Three things are not in those IDLs and are written out here:
//!
//! - the seeds of the derived addresses (spending limits' too), which an
//!   Anchor 0.29 IDL does not carry;
//! - the layout of the stored message, which the IDL passes as plain `bytes`;
//! - the accounts an execution lists after its own, which are the accounts
//!   of the stored message and so differ for every transaction: the lookup
//!   tables it reads, its own accounts, then the addresses read from those
//!   tables (see `TableBound`).

use std::sync::OnceLock;

use codama_dynamic_client::{ProgramClient, Value};
use serde::{Deserialize, Serialize};
use solana_instruction::{AccountMeta, Instruction};
use solana_message::legacy::Message as LegacyMessage;
use solana_pubkey::Pubkey;

use crate::idl::builtin::builtin_idl;
use crate::idl::network::IdlNetwork;
use crate::ids::SYSTEM_PROGRAM_ID;

pub use crate::ids::{
    SQUADS_CLEAR_SIGNING_PROGRAM_ID, SQUADS_SMART_ACCOUNT_PROGRAM_ID, SQUADS_V4_PROGRAM_ID,
};

mod change;
mod change_words;
mod clear_sign;
mod close;
mod config;
mod instructions;
mod message;
mod place;
mod program;
mod simulate;
mod state;
mod sync;
mod values;

#[cfg(test)]
pub(crate) mod change_tests;
#[cfg(test)]
pub(crate) mod tests;

pub use change::*;
pub use change_words::*;
pub use clear_sign::*;
pub use close::*;
pub use config::*;
pub use message::*;
pub use place::*;
pub use program::*;
pub use simulate::*;
pub use state::*;
pub use sync::*;
use values::*;

/// One multisig: the program it lives in and its config account.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct Squad {
    pub program: SquadsProgram,
    /// The multisig account (v4) or the settings account (smart account).
    pub address: Pubkey,
}

impl Squad {
    /// A v4 multisig is addressed by the key that signed its creation.
    pub fn v4(create_key: &Pubkey) -> Self {
        let program = SquadsProgram::V4;
        Self {
            program,
            address: program.address(&[program.prefix(), b"multisig", create_key.as_ref()]),
        }
    }

    /// A smart account is addressed by its number. See
    /// [`SquadsProgram::smart_account_count`].
    pub fn smart_account(number: u128) -> Self {
        let program = SquadsProgram::SmartAccount;
        Self {
            program,
            address: program.address(&[program.prefix(), b"settings", &number.to_le_bytes()]),
        }
    }

    /// Where the funds are. This is the address to send to and to spend from.
    pub fn vault(&self, index: u8) -> Pubkey {
        let seed: &[u8] = match self.program {
            SquadsProgram::V4 => b"vault",
            SquadsProgram::SmartAccount => b"smart_account",
        };
        self.program
            .address(&[self.program.prefix(), self.address.as_ref(), seed, &[index]])
    }

    pub fn transaction(&self, index: u64) -> Pubkey {
        self.program.address(&[
            self.program.prefix(),
            self.address.as_ref(),
            b"transaction",
            &index.to_le_bytes(),
        ])
    }

    pub fn proposal(&self, index: u64) -> Pubkey {
        self.program.address(&[
            self.program.prefix(),
            self.address.as_ref(),
            b"transaction",
            &index.to_le_bytes(),
            b"proposal",
        ])
    }

    /// What the IDL calls the multisig in the instructions about a proposal.
    fn owner_account(&self) -> &'static str {
        match self.program {
            SquadsProgram::V4 => "multisig",
            SquadsProgram::SmartAccount => "consensusAccount",
        }
    }
}
