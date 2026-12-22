//! Instructions that carry other instructions in their data, opened so what
//! they carry can be edited, and written again around the edit.

use crate::review::carriers::{carried, Carried};
use crate::review::{InnerKind, InnerMessage};
use crate::wallets::programmatic::{Authorization, SignerNonce};
use crate::wallets::squads::{StoredTransaction, SyncExecution};
use crate::wallets::vector::{rewrite_passthrough, PassthroughSigner};
use solana_instruction::Instruction;
use solana_pubkey::Pubkey;
use std::collections::BTreeMap;

/// What kind of instruction a [`Carrier`] is, and what it says about the
/// instructions it carries.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum CarrierKind {
    /// A Squads `vaultTransactionCreate` or `createTransaction`: what the
    /// vault runs once the proposal is approved.
    Squads { vault: Pubkey, vault_index: u8 },
    /// A smart account's `executeTransactionSync`: what the vault runs at
    /// once, approved by the members that sign.
    SquadsSync {
        vault: Pubkey,
        vault_index: u8,
        signers: Vec<Pubkey>,
    },
    /// A Vector `Passthrough`: what runs as its accounts.
    Passthrough { signers: Vec<PassthroughSigner> },
    /// A programmatic signer's `Execute`: what runs once the authorities
    /// have signed.
    Programmatic {
        authorities: Vec<Pubkey>,
        nonce_account: Pubkey,
    },
}

/// One instruction that carries others, as it was read.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Carrier {
    pub kind: CarrierKind,
    /// The instruction as it came.
    pub instruction: Instruction,
    /// What it carried, so an unchanged edit gives back the same bytes, and
    /// the signatures over them stay good.
    inner: Vec<Instruction>,
    nonce: Option<SignerNonce>,
}

impl Carrier {
    /// `instruction` and what it carries, when it is one of the kinds this
    /// app writes again. One that did not open is edited as its own form or
    /// bytes.
    pub fn open(instruction: &Instruction) -> Option<(Self, Vec<Instruction>)> {
        let Carried::Opened(InnerMessage { kind, instructions }) = carried(instruction) else {
            return None;
        };
        let mut nonce = None;
        let kind = match kind {
            InnerKind::SquadsTransaction { vault, vault_index } => {
                CarrierKind::Squads { vault, vault_index }
            }
            InnerKind::SquadsSync {
                vault,
                vault_index,
                signers,
            } => CarrierKind::SquadsSync {
                vault,
                vault_index,
                signers,
            },
            InnerKind::Passthrough { signers } => CarrierKind::Passthrough {
                signers: signers
                    .iter()
                    .map(|signer| PassthroughSigner {
                        account: signer.account,
                        system: signer.system.is_some(),
                    })
                    .collect(),
            },
            InnerKind::Authorization {
                authorities,
                nonce_account,
                nonce_authority,
                nonce_value,
                ..
            } => {
                nonce = Some(SignerNonce {
                    account: nonce_account,
                    authority: nonce_authority,
                    value: nonce_value,
                });
                CarrierKind::Programmatic {
                    authorities: authorities.iter().map(|key| key.authority).collect(),
                    nonce_account,
                }
            }
            // What a check carries has to stay what the proposal stores. The
            // other two this app only reads.
            InnerKind::SquadsCheck { .. }
            | InnerKind::ProposalTransaction { .. }
            | InnerKind::TokenBatch => return None,
        };
        let carrier = Self {
            kind,
            instruction: instruction.clone(),
            inner: instructions.clone(),
            nonce,
        };
        Some((carrier, instructions))
    }

    pub fn label(&self) -> &'static str {
        match self.kind {
            CarrierKind::Squads { .. } | CarrierKind::SquadsSync { .. } => "Squads vault",
            CarrierKind::Passthrough { .. } => "Vector",
            CarrierKind::Programmatic { .. } => "Programmatic signer",
        }
    }

    pub fn instruction_label(&self) -> &'static str {
        match self.kind {
            CarrierKind::Squads { .. } => "Stored transaction",
            CarrierKind::SquadsSync { .. } => "Execute at once",
            CarrierKind::Passthrough { .. } => "Passthrough",
            CarrierKind::Programmatic { .. } => "Execute",
        }
    }

    /// This instruction, carrying `instructions`. The same instructions give
    /// back the instruction as it came. Other instructions drop the
    /// signatures an authority made over the old ones: a programmatic
    /// signer's `Execute` is written with empty places for them.
    pub fn wrap(&self, instructions: &[Instruction]) -> Result<Instruction, String> {
        if instructions == self.inner.as_slice() {
            return Ok(self.instruction.clone());
        }
        match &self.kind {
            CarrierKind::Squads { .. } => {
                StoredTransaction::rewrite(&self.instruction, instructions).ok_or_else(|| {
                    "These instructions do not fit a transaction stored for a Squads vault."
                        .to_string()
                })
            }
            CarrierKind::SquadsSync { .. } => {
                SyncExecution::rewrite(&self.instruction, instructions).ok_or_else(|| {
                    "These instructions name more accounts than one Squads execution can."
                        .to_string()
                })
            }
            CarrierKind::Passthrough { .. } => {
                rewrite_passthrough(&self.instruction, instructions).map_err(|err| err.to_string())
            }
            CarrierKind::Programmatic { authorities, .. } => {
                let Some(nonce) = self.nonce else {
                    return Err("This Execute cannot be written again.".to_string());
                };
                Authorization::new(instructions, authorities, nonce)
                    .and_then(|authorization| {
                        authorization.submit_instruction_unsigned(&BTreeMap::new())
                    })
                    .map_err(|err| err.to_string())
            }
        }
    }
}
