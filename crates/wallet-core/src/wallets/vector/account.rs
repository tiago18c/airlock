//! A Vector account's data.
//!
//! ```text
//!   0..32   nonce        what the next signature has to be made over
//!  32..64   seed         sha256(verifier || identity it was created with)
//!  64..96   verifier     the program that checks its signatures; zero until
//!                        Initialize has written the whole identity
//!  96..104  created      the slot it was created in (u64 LE)
//! 104       bump
//! 105       system bump  of the account's system PDA
//! 106..112  pad
//! 112..     identity     what its verifier reads (see `scheme`)
//! ```

use super::scheme::{
    identity, seed, split_xmss, SchemeId, BUMP_OFFSET, CREATED_OFFSET, HEADER_LEN, VERIFIER_OFFSET,
};
use super::VectorError;
use crate::chain::RawAccount;
use solana_pubkey::Pubkey;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct VectorAccount {
    /// The scheme of its verifier.
    pub scheme: SchemeId,
    /// What the account's next signature has to be made over. It changes
    /// with every advance that lands.
    pub nonce: [u8; 32],
    /// The SHA-256 of its verifier and the identity it was created with.
    pub seed: [u8; 32],
    /// The slot the account was created in. The program refuses to close it
    /// in that slot.
    pub created: u64,
    /// Its bump, and its system PDA's.
    pub bump: u8,
    pub system_bump: u8,
    /// What it stores after the header.
    identity: Vec<u8>,
}

impl VectorAccount {
    /// Read an account that belongs to the Vector program at `program` and
    /// is complete. One whose verifier is zero is not a Vector account yet
    /// ([`VectorError::Unfinished`]): its `Initialize` has not written the
    /// whole identity, or it is zeros someone assigned to the program. One
    /// whose verifier this build does not know is
    /// [`VectorError::UnknownVerifier`].
    pub fn parse(program: &Pubkey, account: &RawAccount) -> Result<Self, VectorError> {
        if account.owner != *program {
            return Err(VectorError::ForeignOwner {
                owner: account.owner,
                program: *program,
            });
        }
        let (header, identity) = account
            .data
            .split_at_checked(HEADER_LEN)
            .ok_or(VectorError::Truncated)?;
        let field = |start: usize| -> [u8; 32] {
            let mut out = [0u8; 32];
            out.copy_from_slice(&header[start..start + 32]);
            out
        };
        let verifier = Pubkey::new_from_array(field(VERIFIER_OFFSET));
        if verifier == Pubkey::default() {
            return Err(VectorError::Unfinished);
        }
        let scheme =
            SchemeId::from_verifier(&verifier).ok_or(VectorError::UnknownVerifier(verifier))?;
        if account.data.len() != scheme.account_len() {
            return Err(VectorError::Incomplete {
                scheme: scheme.label(),
                expected: scheme.account_len(),
                found: account.data.len(),
            });
        }
        let mut created = [0u8; 8];
        created.copy_from_slice(&header[CREATED_OFFSET..CREATED_OFFSET + 8]);
        Ok(Self {
            scheme,
            nonce: field(0),
            seed: field(32),
            created: u64::from_le_bytes(created),
            bump: header[BUMP_OFFSET],
            system_bump: header[BUMP_OFFSET + 1],
            identity: identity.to_vec(),
        })
    }

    /// This is the account that was created with `key`, as its holder has
    /// it (for Winternitz and XMSS, the first key).
    pub fn created_with(&self, key: &[u8]) -> bool {
        identity(self.scheme, key).is_ok_and(|identity| self.seed == seed(self.scheme, &identity))
    }

    /// What the account stores after its header, as its verifier reads it:
    /// what [`verify`](super::verify) takes.
    pub fn identity(&self) -> &[u8] {
        &self.identity
    }

    /// The key that verifies the account's next signature, as its holder
    /// has it, where the account keeps it. Falcon-512 and ML-DSA-44 keep
    /// only a prepared key, so that one has to come from whoever holds the
    /// key: [`Self::holds`] checks it.
    pub fn current_key(&self) -> Option<&[u8]> {
        match self.scheme {
            SchemeId::Ed25519 | SchemeId::Winternitz => Some(&self.identity),
            SchemeId::Xmss => split_xmss(&self.identity).map(|(key, _)| key),
            SchemeId::Falcon512 | SchemeId::MlDsa44 => None,
        }
    }

    /// The account's next signature is `key`'s, as its holder has it.
    pub fn holds(&self, key: &[u8]) -> bool {
        match self.scheme {
            SchemeId::Ed25519 | SchemeId::Winternitz | SchemeId::Xmss => {
                self.current_key() == Some(key)
            }
            SchemeId::Falcon512 | SchemeId::MlDsa44 => {
                identity(self.scheme, key).is_ok_and(|identity| identity == self.identity)
            }
        }
    }

    /// The lowest leaf the chain still accepts a signature from, for a
    /// scheme whose key signs once per leaf.
    pub fn next_leaf(&self) -> Option<u32> {
        match self.scheme {
            SchemeId::Xmss => split_xmss(&self.identity).map(|(_, leaf)| leaf),
            SchemeId::Ed25519 | SchemeId::Falcon512 | SchemeId::MlDsa44 | SchemeId::Winternitz => {
                None
            }
        }
    }
}
