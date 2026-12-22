//! A smart account that runs instructions at once, with no stored
//! transaction and no proposal: `executeTransactionSync`, and
//! `executeTransactionSyncV2`, which other apps may send.
//!
//! The members that sign the one instruction stand in for the votes. The
//! program takes them as they are, provided that:
//!
//! - the multisig has no time lock;
//! - every one of them is a member and signs, each once;
//! - together they hold every permission (initiate, vote, execute);
//! - at least as many of them may vote as the threshold asks.
//!
//! The instruction names the multisig and the program, then lists the
//! members that sign, then every account of the instructions it runs, as a
//! stored message lists them (the vault first). The instructions travel in
//! its data, compiled against that whole list, members included. The second
//! version counts from the first account after the members instead, and can
//! carry an action for a policy to check in place of instructions, which is
//! not read here.
//!
//! v4 has no such instruction.

use super::*;
use solana_message::compiled_instruction::CompiledInstruction;

/// Which of the program's two instructions an execution at once is.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SyncVersion {
    /// `executeTransactionSync`, the one this app writes.
    V1,
    /// `executeTransactionSyncV2`.
    V2,
}

/// What one `executeTransactionSync`, or its second version, runs, read back
/// from it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SyncExecution {
    pub version: SyncVersion,
    pub squad: Squad,
    pub vault_index: u8,
    /// The vault that runs the instructions and signs for them.
    pub vault: Pubkey,
    /// The members that sign in place of votes, in their order.
    pub signers: Vec<Pubkey>,
    pub instructions: Vec<Instruction>,
}

impl Squad {
    /// Run `instructions` as vault `vault_index` in this transaction,
    /// approved by `signers`, who sign it. `None` for a v4 multisig, which
    /// cannot, and when the members and the accounts are more than one
    /// instruction can number.
    ///
    /// Whether `signers` are enough is for the caller to know: see the
    /// module's notes.
    pub fn execute_sync(
        &self,
        vault_index: u8,
        instructions: &[Instruction],
        signers: &[Pubkey],
    ) -> Option<Instruction> {
        self.execute_sync_as(SyncVersion::V1, vault_index, instructions, signers)
    }

    /// [`Self::execute_sync`], as the `version` another app may have sent.
    pub fn execute_sync_as(
        &self,
        version: SyncVersion,
        vault_index: u8,
        instructions: &[Instruction],
        signers: &[Pubkey],
    ) -> Option<Instruction> {
        if self.program != SquadsProgram::SmartAccount {
            return None;
        }
        let message = vault_message(&self.vault(vault_index), instructions);
        let num_signers = u8::try_from(signers.len()).ok()?;
        // How many accounts the numbering counts before the vault.
        let before = match version {
            SyncVersion::V1 => num_signers,
            SyncVersion::V2 => 0,
        };
        let compiled = message
            .instructions
            .iter()
            .map(|instruction| {
                let shift = |index: u8| index.checked_add(before);
                Some(CompiledInstruction {
                    program_id_index: shift(instruction.program_id_index)?,
                    accounts: instruction
                        .accounts
                        .iter()
                        .map(|index| shift(*index))
                        .collect::<Option<Vec<u8>>>()?,
                    data: instruction.data.clone(),
                })
            })
            .collect::<Option<Vec<_>>>()?;
        let runs = Value::Bytes(instructions_to_bytes(&compiled)?);
        let (name, runs) = match version {
            SyncVersion::V1 => ("executeTransactionSync", ("instructions", runs)),
            SyncVersion::V2 => (
                "executeTransactionSyncV2",
                (
                    "payload",
                    Value::Enum {
                        variant: "Transaction".into(),
                        fields: Box::new(record([("fields", Value::Tuple(vec![runs]))])),
                    },
                ),
            ),
        };
        let mut instruction = self.program.instruction(
            name,
            &[
                ("consensusAccount", self.address),
                ("program", self.program.program_id()),
            ],
            Some(record([
                ("accountIndex", vault_index.into()),
                ("numSigners", num_signers.into()),
                runs,
            ])),
        );
        instruction.accounts.extend(
            signers
                .iter()
                .map(|signer| AccountMeta::new_readonly(*signer, true)),
        );
        instruction.accounts.extend(message.execute_accounts());
        Some(instruction)
    }
}

impl SyncExecution {
    /// `None` when `instruction` is not a well-formed smart account
    /// `executeTransactionSync`, or an `executeTransactionSyncV2` that
    /// carries instructions.
    pub fn parse(instruction: &Instruction) -> Option<Self> {
        let program = SquadsProgram::from_program_id(&instruction.program_id)?;
        if program != SquadsProgram::SmartAccount {
            return None;
        }
        let parsed = program.client().parse_instruction(instruction).ok()??;
        let codama_nodes::Node::Instruction(node) = parsed.path.last()? else {
            return None;
        };
        let args = field(&parsed.data, "args")?;
        let (version, runs) = match node.name.as_ref() {
            "executeTransactionSync" => (SyncVersion::V1, field(args, "instructions")?),
            "executeTransactionSyncV2" => {
                let Value::Enum { variant, fields } = field(args, "payload")? else {
                    return None;
                };
                if variant != "Transaction" {
                    return None;
                }
                let Value::Tuple(inner) = field(fields, "fields")? else {
                    return None;
                };
                (SyncVersion::V2, inner.first()?)
            }
            _ => return None,
        };
        let vault_index: u8 = number(field(args, "accountIndex")?)?;
        let num_signers: usize = number(field(args, "numSigners")?)?;
        let compiled = instructions_from_bytes(bytes(runs)?)?;

        let squad = Squad {
            program,
            address: instruction.accounts.first()?.pubkey,
        };
        let vault = squad.vault(vault_index);
        // Everything after the multisig and the program, read straight from the
        // instruction rather than from how the IDL groups it.
        let listed = instruction.accounts.get(2..)?;
        let signers: Vec<Pubkey> = listed
            .get(..num_signers)?
            .iter()
            .map(|meta| meta.pubkey)
            .collect();
        let numbered = match version {
            SyncVersion::V1 => listed,
            SyncVersion::V2 => listed.get(num_signers..)?,
        };
        // As the program passes each account on: the vault signs, the
        // members that signed here do not, and the multisig is not written.
        let meta = |index: u8| {
            let listed = numbered.get(usize::from(index))?;
            Some(AccountMeta {
                pubkey: listed.pubkey,
                is_signer: listed.pubkey == vault
                    || (listed.is_signer && !signers.contains(&listed.pubkey)),
                is_writable: listed.is_writable && listed.pubkey != squad.address,
            })
        };
        let instructions = compiled
            .iter()
            .map(|compiled| {
                Some(Instruction {
                    program_id: numbered.get(usize::from(compiled.program_id_index))?.pubkey,
                    accounts: compiled
                        .accounts
                        .iter()
                        .map(|index| meta(*index))
                        .collect::<Option<Vec<_>>>()?,
                    data: compiled.data.clone(),
                })
            })
            .collect::<Option<Vec<_>>>()?;
        Some(Self {
            version,
            squad,
            vault_index,
            vault,
            signers,
            instructions,
        })
    }

    /// `instruction`, running `instructions` in place of what it runs: the
    /// same version, multisig, vault and members. `None` when it is not one
    /// [`Self::parse`] reads, or the instructions name more accounts than it
    /// can number.
    pub fn rewrite(instruction: &Instruction, instructions: &[Instruction]) -> Option<Instruction> {
        let sync = Self::parse(instruction)?;
        sync.squad
            .execute_sync_as(sync.version, sync.vault_index, instructions, &sync.signers)
    }
}
