//! An advance read back from a transaction: the `Advance`, and the `Verify`
//! of each account it lists, right before it and in its order.
//!
//! ```text
//! Verify_i  program   the account's verifier
//!           accounts  [vector_i, message, ...]   read-only; the message is
//!                                                an address with no account
//!           data      signature                  a key that never changes
//!                     1 || 0 (u16) || len (u16)  XMSS: one update, the
//!                       || next state || signature  whole state, its next
//!                                                leaf
//! Advance   accounts  [vector_1, (its nonce account)?, ..., vector_n, ...,
//!                      instructions sysvar]
//!           data      0 || valid_until (u64 LE)
//! ```
//!
//! Every `Verify` names the one message, which every signer signs. What a
//! `Verify` holds before its signature, and the length of its data, are in
//! the message; its signature and the address it names the message by are
//! not. Where the signature starts depends on the account's `state_len`,
//! which its scheme fixes ([`vector_interface::split_verify`]).

use super::instructions::MAX_INSTRUCTION_ACCOUNTS;
use super::scheme::SchemeId;
use super::{VectorError, ADVANCE_DATA_LEN, ADVANCE_DISCRIMINATOR, PROGRAM_ID};
use solana_instruction::Instruction;
use solana_pubkey::Pubkey;
use std::ops::Range;

/// A transaction's advance, as its instructions hold it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ReadAdvance {
    /// The position of the `Advance` among the instructions.
    pub index: usize,
    /// The last slot it may land in; [`NEVER_EXPIRES`](super::NEVER_EXPIRES)
    /// for none.
    pub valid_until: u64,
    /// The message every `Verify` names. Until the transaction is built
    /// with its signers' nonces in hand, it may be a placeholder: the
    /// message is computed without it ([`advance_message`](super::advance_message)).
    pub named_message: [u8; 32],
    /// Each signer, in the order the `Advance` lists them.
    pub signers: Vec<ReadSigner>,
}

/// One account an advance moves, and its `Verify`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ReadSigner {
    /// The Vector account.
    pub account: Pubkey,
    /// A nonce account of it that the `Advance` lists right after it: the
    /// signature is over that account's nonce with the vector's
    /// ([`signed_nonce`](super::signed_nonce)), and it is that account's
    /// nonce that moves. This app makes none.
    pub nonce_account: Option<Pubkey>,
    /// The position of its `Verify` among the instructions.
    pub verify: usize,
    /// The program of its `Verify`, which must be the account's verifier.
    pub verifier: Pubkey,
    /// The scheme of that verifier, when this build knows it.
    pub scheme: Option<SchemeId>,
    /// The state the account holds next, as its `Verify`'s update names
    /// it: the next leaf for XMSS, `None` for a key that never changes.
    pub update: Option<Vec<u8>>,
    /// Where the signature is in the `Verify`'s data: everything after the
    /// update. All zeros until the account has signed.
    pub signature_at: Range<usize>,
    /// The signature, as the `Verify` holds it.
    pub signature: Vec<u8>,
}

impl ReadSigner {
    /// For XMSS, the lowest leaf the account may sign with once the advance
    /// lands: the one after its signature's.
    pub fn next_leaf(&self) -> Option<u32> {
        let update: [u8; 4] = self.update.as_deref()?.try_into().ok()?;
        Some(u32::from_le_bytes(update))
    }
}

impl ReadSigner {
    /// The account has signed: its signature is not all zeros.
    pub fn signed(&self) -> bool {
        self.signature.iter().any(|byte| *byte != 0)
    }
}

impl ReadAdvance {
    /// The Vector accounts it moves, in order.
    pub fn accounts(&self) -> Vec<Pubkey> {
        self.signers.iter().map(|signer| signer.account).collect()
    }

    /// The instructions its `Verify`s take up, right before the `Advance`.
    pub fn verifies(&self) -> Range<usize> {
        self.index - self.signers.len()..self.index
    }

    /// The signer of `account`.
    pub fn signer(&self, account: &Pubkey) -> Option<&ReadSigner> {
        self.signers
            .iter()
            .find(|signer| signer.account == *account)
    }
}

/// The transaction's one `Advance` of the Vector program, with the `Verify`
/// of each account it lists. A second `Advance` could not be signed: each
/// would have to cover the other's `Verify`s.
pub fn read_advance(instructions: &[Instruction]) -> Result<ReadAdvance, VectorError> {
    let index = advance_index(instructions)?;
    let advance = &instructions[index];
    let valid_until = advance_valid_until(&advance.data).ok_or(VectorError::MalformedAdvance)?;
    let (_sysvar, listed) = advance
        .accounts
        .split_last()
        .ok_or(VectorError::MalformedAdvance)?;
    let listed: Vec<Pubkey> = listed.iter().map(|meta| meta.pubkey).collect();
    if listed.is_empty() {
        return Err(VectorError::MalformedAdvance);
    }

    // As many `Verify`s as the `Advance` lists vectors, each on the next
    // vector; an account listed after a vector that is not the next one's
    // `Verify`'s is its nonce account. Only one count reads the whole list.
    let first_of = |verify: &Instruction| verify.accounts.first().map(|meta| meta.pubkey);
    let pairings: Vec<(usize, Paired)> = (1..=listed.len().min(index))
        .filter_map(|count| {
            let vectors: Vec<Pubkey> = instructions[index - count..index]
                .iter()
                .map(first_of)
                .collect::<Option<_>>()?;
            pair(&listed, &vectors).map(|paired| (count, paired))
        })
        .collect();
    let [(count, paired)] = pairings.as_slice() else {
        return Err(VectorError::MissingVerify);
    };

    let mut named_message = None;
    let mut signers = Vec::with_capacity(*count);
    for (offset, (account, nonce_account)) in paired.iter().enumerate() {
        let verify = index - count + offset;
        let instruction = &instructions[verify];
        let message = instruction
            .accounts
            .get(1)
            .ok_or(VectorError::MalformedVerify("it names no message"))?;
        if message.is_writable {
            return Err(VectorError::MalformedVerify(
                "it marks the message writable",
            ));
        }
        match named_message {
            None => named_message = Some(message.pubkey),
            Some(named) if named == message.pubkey => {}
            Some(_) => {
                return Err(VectorError::MalformedVerify(
                    "the Verifys name two messages",
                ))
            }
        }
        let verifier = instruction.program_id;
        let scheme = SchemeId::from_verifier(&verifier);
        let data = &instruction.data;
        // A verifier this build does not know has a state of a length it
        // cannot tell: its signature is taken as all of the data, and the
        // message refused for it ([`advance_message`](super::advance_message)).
        let state_len = scheme.map_or(0, SchemeId::state_len);
        let (updates, signature) = vector_interface::split_verify(data, state_len).ok_or(
            VectorError::MalformedVerify("its updates do not fit its state"),
        )?;
        let update = match scheme {
            Some(scheme) if scheme.is_stateful() => {
                // The app reads only one update over the whole state, which
                // is what every verifier it knows asks of a `Verify`.
                let mut all = updates.iter();
                match (all.next(), all.next()) {
                    (Some(update), None)
                        if update.offset == 0 && update.bytes.len() == scheme.update_len() =>
                    {
                        Some(update.bytes.to_vec())
                    }
                    _ => {
                        return Err(VectorError::MalformedVerify(
                            "its update is not one whole state",
                        ))
                    }
                }
            }
            _ => None,
        };
        let signed_len = data.len() - signature.len();
        signers.push(ReadSigner {
            account: *account,
            nonce_account: *nonce_account,
            verify,
            verifier,
            scheme,
            update,
            signature_at: signed_len..data.len(),
            signature: signature.to_vec(),
        });
    }
    Ok(ReadAdvance {
        index,
        valid_until,
        named_message: named_message
            .map(|named| named.to_bytes())
            .unwrap_or_default(),
        signers,
    })
}

/// Each vector an `Advance` lists, with the nonce account listed after it.
type Paired = Vec<(Pubkey, Option<Pubkey>)>;

/// `listed`, the accounts of an `Advance`, read as `vectors` in order, each
/// followed by at most one nonce account.
fn pair(listed: &[Pubkey], vectors: &[Pubkey]) -> Option<Paired> {
    let mut paired = Vec::with_capacity(vectors.len());
    let mut at = 0;
    for (position, vector) in vectors.iter().enumerate() {
        if listed.get(at) != Some(vector) {
            return None;
        }
        at += 1;
        let next_vector = vectors.get(position + 1);
        let nonce_account = match listed.get(at) {
            Some(account) if Some(account) != next_vector => {
                at += 1;
                Some(*account)
            }
            _ => None,
        };
        paired.push((*vector, nonce_account));
    }
    (at == listed.len()).then_some(paired)
}

/// The position of the transaction's one `Advance`.
pub(super) fn advance_index(instructions: &[Instruction]) -> Result<usize, VectorError> {
    let mut found = instructions.iter().enumerate().filter(|(_, instruction)| {
        instruction.program_id == PROGRAM_ID
            && instruction.data.first() == Some(&ADVANCE_DISCRIMINATOR)
    });
    let (index, _) = found.next().ok_or(VectorError::NoAdvance)?;
    if found.next().is_some() {
        return Err(VectorError::TwoAdvances);
    }
    let advance = &instructions[index];
    if advance.accounts.len() < 2
        || advance.accounts.len() > MAX_INSTRUCTION_ACCOUNTS
        || advance.data.len() != ADVANCE_DATA_LEN
    {
        return Err(VectorError::MalformedAdvance);
    }
    Ok(index)
}

/// The accounts the transaction's `Advance` moves, in order: the Vector
/// accounts, not their nonce accounts.
pub fn advance_accounts(instructions: &[Instruction]) -> Result<Vec<Pubkey>, VectorError> {
    Ok(read_advance(instructions)?.accounts())
}

/// The `valid_until` an `Advance`'s data carries, or `None` when the data
/// is not an `Advance`'s: its discriminator, then the slot, and nothing
/// else.
pub fn advance_valid_until(data: &[u8]) -> Option<u64> {
    match data {
        [ADVANCE_DISCRIMINATOR, rest @ ..] => Some(u64::from_le_bytes(rest.try_into().ok()?)),
        _ => None,
    }
}

/// Name `message` in every `Verify` of the transaction's advance: the
/// address each one's second account is. The message does not depend on
/// what they named before, so it is computed from the transaction first and
/// then named here, before the transaction is compiled.
pub fn name_message(
    instructions: &mut [Instruction],
    message: &[u8; 32],
) -> Result<(), VectorError> {
    let read = read_advance(instructions)?;
    for verify in read.verifies() {
        instructions[verify].accounts[1].pubkey = Pubkey::new_from_array(*message);
    }
    Ok(())
}
