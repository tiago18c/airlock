//! An advance read back from a transaction: the `Advance`, and the `Verify`
//! of each account it lists, right before it and in its order.
//!
//! ```text
//! Verify_i  program   the account's verifier
//!           accounts  [vector_i, message, ...]   read-only; the message is
//!                                                an address with no account
//!           data      0 || signature
//!                     1 || next key || signature  the next key as long as
//!                                                the identity
//! Advance   accounts  [vector_1, (its nonce account)?, ..., vector_n, ...,
//!                      instructions sysvar]
//!           data      0 || valid_until (u64 LE)
//! ```
//!
//! Every `Verify` names the one message, which every signer signs. What a
//! `Verify` holds before its signature is in the message; its signature and
//! any account after the first two are not.

use super::instructions::MAX_INSTRUCTION_ACCOUNTS;
use super::scheme::SchemeId;
use super::{VectorError, ADVANCE_DATA_LEN, ADVANCE_DISCRIMINATOR, PROGRAM_ID};
use solana_instruction::Instruction;
use solana_pubkey::Pubkey;
use std::ops::Range;

/// The first byte of a `Verify` that names no next key.
pub const VERIFY_KEEPS_KEY: u8 = 0;
/// The first byte of a `Verify` whose next key follows it.
pub const VERIFY_NEXT_KEY: u8 = 1;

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
    /// What the account holds next, as its `Verify` names it: a next key
    /// for Winternitz, a key and a leaf for XMSS, `None` for a key that
    /// never changes.
    pub next_key: Option<Vec<u8>>,
    /// Where the signature is in the `Verify`'s data: everything after the
    /// next key. All zeros until the account has signed.
    pub signature_at: Range<usize>,
    /// The signature, as the `Verify` holds it.
    pub signature: Vec<u8>,
    /// How many bytes of the `Verify`'s data the message covers: the flag
    /// and the next key.
    pub(super) signed_len: usize,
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
        let signed_len = match data.first() {
            Some(&VERIFY_KEEPS_KEY) => 1,
            Some(&VERIFY_NEXT_KEY) => {
                1 + scheme
                    .ok_or(VectorError::UnknownVerifier(verifier))?
                    .identity_len()
            }
            _ => {
                return Err(VectorError::MalformedVerify(
                    "its data starts with neither 0 nor 1",
                ))
            }
        };
        if data.len() < signed_len {
            return Err(VectorError::MalformedVerify("its data ends early"));
        }
        signers.push(ReadSigner {
            account: *account,
            nonce_account: *nonce_account,
            verify,
            verifier,
            scheme,
            next_key: (signed_len > 1).then(|| data[1..signed_len].to_vec()),
            signature_at: signed_len..data.len(),
            signature: data[signed_len..].to_vec(),
            signed_len,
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
