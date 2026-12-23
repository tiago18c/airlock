//! The message an authority signs, and the instruction that carries it.

use super::*;

/// Instructions wrapped so that programmatic signers can sign for them.
///
/// Built once, by whoever proposes the action. Every authority signs
/// [`Authorization::signing_bytes`]. Whoever holds the signatures calls
/// [`Authorization::submit_instruction`] and puts the result in an ordinary
/// transaction paid for by any wallet.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Authorization {
    /// What the authorities sign and the program runs: `ConsumeNonce`, then
    /// the instructions. Its lifetime field holds the nonce value.
    pub message: v1::Message,
    pub nonce: SignerNonce,
    /// Keys that sign the authorization message. Their derived addresses become signers.
    pub authorities: Vec<Pubkey>,
    /// Keys the instructions use directly as signers. They sign the relay transaction.
    pub forwarded: Vec<Pubkey>,
}

impl Authorization {
    /// Wrap `instructions` for `authorities`.
    pub fn new(
        instructions: &[Instruction],
        authorities: &[Pubkey],
        nonce: SignerNonce,
    ) -> Result<Self, ProgrammaticError> {
        if instructions.is_empty() {
            return Err(ProgrammaticError::NoInstructions);
        }
        let authorities: Vec<Pubkey> = authorities
            .iter()
            .copied()
            .collect::<BTreeSet<_>>()
            .into_iter()
            .collect();
        if authorities.is_empty() {
            return Err(ProgrammaticError::NoAuthorities);
        }

        // Every address something signs as: the nonce authority, and the
        // signers of the instructions.
        let signing: BTreeSet<Pubkey> = instructions
            .iter()
            .flat_map(|instruction| &instruction.accounts)
            .filter(|meta| meta.is_signer)
            .map(|meta| meta.pubkey)
            .chain(std::iter::once(nonce.authority))
            .collect();
        let derived: BTreeMap<Pubkey, Pubkey> = authorities
            .iter()
            .map(|authority| (programmatic_signer_address(authority), *authority))
            .collect();
        for (address, authority) in &derived {
            if !signing.contains(address) {
                return Err(ProgrammaticError::UnusedAuthority {
                    authority: *authority,
                    derived: *address,
                });
            }
        }
        // A signer that no authority derives must be a real key. It signs
        // the relay transaction, and Execute passes that on.
        let forwarded: Vec<Pubkey> = signing
            .into_iter()
            .filter(|address| !derived.contains_key(address))
            .collect();

        let message = authorization_message(&nonce, instructions, &authorities)?;
        Ok(Self {
            message,
            nonce,
            authorities,
            forwarded,
        })
    }

    /// The bytes each authority signs.
    pub fn signing_bytes(&self) -> Vec<u8> {
        self.message.serialize()
    }

    /// The nonce value once this has executed.
    ///
    /// It depends only on the current value and on this exact message, so it
    /// is known before anything is submitted. An authorization built against
    /// it can only execute after this one.
    pub fn next_nonce(&self) -> SignerNonce {
        let value = derive_next_nonce(
            &ED25519_SIGNER_PROGRAM_ID,
            &self.nonce.account,
            &self.nonce.value,
            &sha256(&[&self.signing_bytes()]),
        );
        SignerNonce {
            value: Hash::new_from_array(value),
            ..self.nonce
        }
    }

    /// Sign as one authority.
    pub fn sign(
        &self,
        signer: &dyn crate::keys::signer::WalletSigner,
    ) -> Result<Signature, ProgrammaticError> {
        let authority = signer.pubkey();
        if !self.authorities.contains(&authority) {
            return Err(ProgrammaticError::NotAnAuthority(authority));
        }
        signer
            .try_sign_message(&self.signing_bytes())
            .map_err(|err| ProgrammaticError::Message(err.to_string()))
    }

    /// The `Execute` instruction for a relay transaction.
    ///
    /// Every authority needs a signature here. Every forwarded signer is marked
    /// as a signer of the instruction, so it has to sign the relay transaction.
    pub fn submit_instruction(
        &self,
        signatures: &BTreeMap<Pubkey, Signature>,
    ) -> Result<Instruction, ProgrammaticError> {
        self.submit(signatures, false)
    }

    /// Like [`Self::submit_instruction`], with room left for the signatures
    /// that have not arrived. An empty place is 64 zero bytes, which no key
    /// signs, so the instruction has its final size and fails on chain until
    /// [`fill_submit_signature`] has filled every one.
    pub fn submit_instruction_unsigned(
        &self,
        signatures: &BTreeMap<Pubkey, Signature>,
    ) -> Result<Instruction, ProgrammaticError> {
        self.submit(signatures, true)
    }

    pub(super) fn submit(
        &self,
        signatures: &BTreeMap<Pubkey, Signature>,
        leave_room: bool,
    ) -> Result<Instruction, ProgrammaticError> {
        let bytes = self.signing_bytes();
        let required = usize::from(self.message.header.num_required_signatures);

        let mut places = Vec::new();
        let mut relay = Vec::new();
        for (index, signer) in self.message.account_keys[..required].iter().enumerate() {
            if self.forwarded.contains(signer) {
                relay.push(index as u8);
            }
            if !self.authorities.contains(signer) {
                continue;
            }
            let signature = match signatures.get(signer) {
                Some(signature) => {
                    if !signature.verify(signer.as_ref(), &bytes) {
                        return Err(ProgrammaticError::BadSignature(*signer));
                    }
                    <[u8; SIGNATURE_BYTES]>::from(*signature)
                }
                None if leave_room => [0u8; SIGNATURE_BYTES],
                None => return Err(ProgrammaticError::MissingSignature(*signer)),
            };
            places.push((index as u8, signature));
        }

        // The nonce account and what the instructions name keep the
        // message's write flag. A signer only the message names, such as an
        // authority listed first, takes no write lock.
        let nonce_index = self
            .message
            .instructions
            .first()
            .and_then(|consume| consume.accounts.get(1))
            .copied();
        let named: BTreeSet<u8> = self
            .message
            .instructions
            .iter()
            .skip(1)
            .flat_map(|instruction| instruction.accounts.iter().copied())
            .chain(nonce_index)
            .collect();
        let accounts = self
            .message
            .account_keys
            .iter()
            .enumerate()
            .map(|(index, key)| AccountMeta {
                pubkey: *key,
                is_signer: self.forwarded.contains(key),
                is_writable: named.contains(&(index as u8)) && is_writable(&self.message, index),
            })
            .collect();
        Ok(Instruction {
            program_id: ED25519_SIGNER_PROGRAM_ID,
            accounts,
            data: execute_data(&places, &relay, &self.message),
        })
    }
}

/// The `ConsumeNonce` marker every authorization message starts with. It is
/// never run: it puts the program, the nonce authority and the nonce account
/// in the signed bytes.
pub(super) fn consume_nonce(nonce: &SignerNonce) -> Instruction {
    Instruction {
        program_id: ED25519_SIGNER_PROGRAM_ID,
        accounts: vec![
            AccountMeta::new_readonly(nonce.authority, true),
            AccountMeta::new(nonce.account, false),
        ],
        data: vec![CONSUME_NONCE_TAG],
    }
}

/// The message the authorities sign: `ConsumeNonce`, then `instructions`,
/// with `nonce`'s value as its lifetime and no fee settings, because it is
/// never a transaction itself.
///
/// Account order: writable signers, the other signers, writable accounts,
/// read-only accounts, each in the order they are first named. The format
/// needs a first writable signer that is no program. When the instructions
/// write to no signer, a signer they do not name carries the flag: the nonce
/// authority, else the first authority. No instruction is handed that
/// account, so the flag grants nothing.
pub(super) fn authorization_message(
    nonce: &SignerNonce,
    instructions: &[Instruction],
    authorities: &[Pubkey],
) -> Result<v1::Message, ProgrammaticError> {
    struct Named {
        key: Pubkey,
        signer: bool,
        writable: bool,
        program: bool,
        in_instructions: bool,
    }
    let consume = consume_nonce(nonce);
    let mut named: Vec<Named> = Vec::new();
    let mut name = |entry: Named| match named.iter_mut().find(|known| known.key == entry.key) {
        Some(known) => {
            known.signer |= entry.signer;
            known.writable |= entry.writable;
            known.program |= entry.program;
            known.in_instructions |= entry.in_instructions;
        }
        None => named.push(entry),
    };
    for (instruction, in_instructions) in std::iter::once((&consume, false))
        .chain(instructions.iter().map(|instruction| (instruction, true)))
    {
        for meta in &instruction.accounts {
            name(Named {
                key: meta.pubkey,
                signer: meta.is_signer,
                writable: meta.is_writable,
                program: false,
                in_instructions,
            });
        }
        name(Named {
            key: instruction.program_id,
            signer: false,
            writable: false,
            program: true,
            in_instructions: false,
        });
    }
    for authority in authorities {
        name(Named {
            key: *authority,
            signer: true,
            writable: false,
            program: false,
            in_instructions: false,
        });
    }
    if named.len() > usize::from(MAX_ADDRESSES) {
        return Err(ProgrammaticError::TooManyAccounts { count: named.len() });
    }
    let signers = named.iter().filter(|entry| entry.signer).count();
    if signers > usize::from(MAX_SIGNATURES) {
        return Err(ProgrammaticError::TooManySigners { count: signers });
    }

    if !named
        .iter()
        .any(|entry| entry.signer && entry.writable && !entry.program)
    {
        let first = named
            .iter_mut()
            .find(|entry| entry.signer && !entry.program && !entry.in_instructions)
            .ok_or_else(|| {
                ProgrammaticError::Message(
                    "The instructions write to no signer, and name every signer without writing to it, so the authorization has no first signer."
                        .into(),
                )
            })?;
        first.writable = true;
    }
    // Stable, so each group keeps the order its accounts were named in. A
    // program that is also a writable signer goes after the others, since
    // the first account cannot be a program.
    named.sort_by_key(|entry| {
        (
            !entry.signer,
            !entry.writable,
            entry.signer && entry.writable && entry.program,
        )
    });

    let count = |pick: fn(&Named) -> bool| named.iter().filter(|entry| pick(entry)).count() as u8;
    let header = MessageHeader {
        num_required_signatures: count(|entry| entry.signer),
        num_readonly_signed_accounts: count(|entry| entry.signer && !entry.writable),
        num_readonly_unsigned_accounts: count(|entry| !entry.signer && !entry.writable),
    };
    let account_keys: Vec<Pubkey> = named.iter().map(|entry| entry.key).collect();
    let keys = solana_message::AccountKeys::new(&account_keys, None);
    let mut compiled = keys
        .try_compile_instructions(std::slice::from_ref(&consume))
        .map_err(|err| ProgrammaticError::Message(err.to_string()))?;
    compiled.extend(
        keys.try_compile_instructions(instructions)
            .map_err(|err| ProgrammaticError::Message(err.to_string()))?,
    );
    let message = v1::Message::new(
        header,
        TransactionConfig::empty(),
        nonce.value,
        account_keys,
        compiled,
    );
    message
        .validate()
        .map_err(|err| ProgrammaticError::Message(err.to_string()))?;
    // The rest of what a v1 message is held to, which `validate` left to
    // validators in `solana-message` 6.
    crate::limits::check_v1(&message)
        .map_err(|reason| ProgrammaticError::Message(reason.into()))?;
    Ok(message)
}

/// The data of an `Execute`: a signature for each authority with its place
/// among the message's signers, the places of the signers that sign the
/// relay transaction, then the message without its account keys, which are
/// the instruction's accounts.
pub(super) fn execute_data(
    signatures: &[(u8, [u8; SIGNATURE_BYTES])],
    relay: &[u8],
    message: &v1::Message,
) -> Vec<u8> {
    let mut data = vec![EXECUTE_TAG, signatures.len() as u8];
    for (index, signature) in signatures {
        data.push(*index);
        data.extend_from_slice(signature);
    }
    data.push(relay.len() as u8);
    data.extend_from_slice(relay);
    data.extend_from_slice(&[
        message.header.num_required_signatures,
        message.header.num_readonly_signed_accounts,
        message.header.num_readonly_unsigned_accounts,
    ]);
    data.extend_from_slice(message.lifetime_specifier.as_ref());
    data.push(message.instructions.len() as u8);
    for instruction in &message.instructions {
        data.push(instruction.program_id_index);
        short_len(&mut data, instruction.accounts.len());
        data.extend_from_slice(&instruction.accounts);
        short_len(&mut data, instruction.data.len());
        data.extend_from_slice(&instruction.data);
    }
    data
}

/// A length as Solana's compact u16: seven bits a byte, low bits first.
fn short_len(out: &mut Vec<u8>, len: usize) {
    let mut rest = len as u16;
    loop {
        let byte = (rest & 0x7f) as u8;
        rest >>= 7;
        if rest == 0 {
            out.push(byte);
            return;
        }
        out.push(byte | 0x80);
    }
}

pub(super) fn is_writable(message: &v1::Message, index: usize) -> bool {
    message.is_maybe_writable_with_reserved_addresses(index, None::<&std::collections::HashSet<_>>)
}

/// The program's `derive_execute_nonce`: what a nonce account holds after an
/// `Execute` of the message whose hash is `message_hash` moved it on from
/// `value`.
pub(super) fn derive_next_nonce(
    program_id: &Pubkey,
    nonce_account: &Pubkey,
    value: &Hash,
    message_hash: &[u8; 32],
) -> [u8; 32] {
    sha256(&[
        NONCE_EXECUTE_TAG,
        program_id.as_ref(),
        nonce_account.as_ref(),
        value.as_ref(),
        message_hash,
    ])
}

pub(super) fn sha256(parts: &[&[u8]]) -> [u8; 32] {
    use sha2::{Digest, Sha256};
    let mut hasher = Sha256::new();
    for part in parts {
        hasher.update(part);
    }
    hasher.finalize().into()
}
