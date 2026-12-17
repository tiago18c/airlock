//! Reading an `Execute` instruction back: who signs it and what it runs.

use super::*;

/// One signer of an `Execute`, as its data states it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SubmitSigner {
    pub pubkey: Pubkey,
    pub role: SubmitRole,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SubmitRole {
    /// An ordinary key. It signs the transaction that carries the `Execute`.
    Forwarded,
    /// A key that signs the authorization message. Its derived address is
    /// what the wrapped instructions see as the signer.
    Authority {
        /// The signature is there and matches the authorization message.
        signed: bool,
        /// Where its 64 signature bytes start in the instruction data.
        offset: usize,
    },
}

/// An `Execute` instruction read back from its accounts and data.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Submission {
    /// The authorities and the forwarded signers. A key that is both is here
    /// twice. The derived addresses are signers of the message too, and are
    /// not listed.
    pub signers: Vec<SubmitSigner>,
    /// What the authorities sign: `ConsumeNonce`, then what runs.
    pub message: v1::Message,
    /// The exact bytes they sign.
    pub signing_bytes: Vec<u8>,
}

impl Submission {
    /// Read an instruction to the signer program. `None` when it is not a
    /// well-formed `Execute`.
    pub fn parse(instruction: &Instruction) -> Option<Self> {
        let keys: Vec<Pubkey> = instruction
            .accounts
            .iter()
            .map(|meta| meta.pubkey)
            .collect();
        Self::parse_parts(&keys, &instruction.data)
    }

    /// [`Self::parse`], from the instruction's account keys and its data.
    pub fn parse_parts(keys: &[Pubkey], data: &[u8]) -> Option<Self> {
        let mut read = Reader { data, at: 0 };
        if read.byte()? != EXECUTE_TAG {
            return None;
        }
        let mut places = Vec::new();
        for _ in 0..read.byte()? {
            let index = read.byte()?;
            let offset = read.at;
            let signature = <[u8; SIGNATURE_BYTES]>::try_from(read.take(SIGNATURE_BYTES)?).ok()?;
            places.push((index, offset, signature));
        }
        let count = usize::from(read.byte()?);
        let relay = read.take(count)?.to_vec();
        let header = read.take(3)?;
        let header = MessageHeader {
            num_required_signatures: header[0],
            num_readonly_signed_accounts: header[1],
            num_readonly_unsigned_accounts: header[2],
        };
        let nonce = Hash::new_from_array(read.take(32)?.try_into().ok()?);
        let mut instructions = Vec::new();
        for _ in 0..read.byte()? {
            let program_id_index = read.byte()?;
            let len = read.short_len()?;
            let accounts = read.take(len)?.to_vec();
            let len = read.short_len()?;
            let data = read.take(len)?.to_vec();
            instructions.push(CompiledInstruction {
                program_id_index,
                accounts,
                data,
            });
        }

        let message = v1::Message::new(
            header,
            TransactionConfig::empty(),
            nonce,
            keys.to_vec(),
            instructions,
        );
        message.validate().ok()?;
        crate::limits::check_v1(&message).ok()?;
        // Nothing after the instructions, and every length written the one
        // way the program writes it.
        let signatures: Vec<_> = places
            .iter()
            .map(|(index, _, signature)| (*index, *signature))
            .collect();
        if execute_data(&signatures, &relay, &message) != data {
            return None;
        }
        let required = usize::from(header.num_required_signatures);
        let distinct = |indexes: Vec<u8>| {
            indexes.iter().all(|index| usize::from(*index) < required)
                && indexes.iter().collect::<BTreeSet<_>>().len() == indexes.len()
        };
        if !distinct(signatures.iter().map(|(index, _)| *index).collect())
            || !distinct(relay.clone())
        {
            return None;
        }
        let consume = message.instructions.first()?;
        let [authority, account] = consume.accounts[..] else {
            return None;
        };
        if message
            .account_keys
            .get(usize::from(consume.program_id_index))
            != Some(&ED25519_SIGNER_PROGRAM_ID)
            || consume.data != [CONSUME_NONCE_TAG]
            || !message.is_signer(usize::from(authority))
            || !is_writable(&message, usize::from(account))
        {
            return None;
        }

        let signing_bytes = message.serialize();
        let signers = places
            .iter()
            .map(|(index, offset, signature)| {
                let pubkey = message.account_keys[usize::from(*index)];
                SubmitSigner {
                    pubkey,
                    role: SubmitRole::Authority {
                        signed: Signature::from(*signature).verify(pubkey.as_ref(), &signing_bytes),
                        offset: *offset,
                    },
                }
            })
            .chain(relay.iter().map(|index| SubmitSigner {
                pubkey: message.account_keys[usize::from(*index)],
                role: SubmitRole::Forwarded,
            }))
            .collect();
        Some(Self {
            signers,
            message,
            signing_bytes,
        })
    }

    /// The authorities, each with whether its signature is in place.
    pub fn authorities(&self) -> impl Iterator<Item = (Pubkey, bool)> + '_ {
        self.signers.iter().filter_map(|signer| match signer.role {
            SubmitRole::Authority { signed, .. } => Some((signer.pubkey, signed)),
            SubmitRole::Forwarded => None,
        })
    }

    /// The nonce the message was signed against: its account and authority
    /// from `ConsumeNonce`, its value from the message's lifetime field.
    pub fn nonce(&self) -> SignerNonce {
        let consume = &self.message.instructions[0];
        SignerNonce {
            account: self.message.account_keys[usize::from(consume.accounts[1])],
            authority: self.message.account_keys[usize::from(consume.accounts[0])],
            value: self.message.lifetime_specifier,
        }
    }

    /// What the program runs once the signatures hold: every instruction
    /// after `ConsumeNonce`, with its accounts resolved and flagged as the
    /// program passes them on. An authority signs the message only, so its
    /// own key is no signer of what runs unless it also signs the relay
    /// transaction.
    pub fn instructions(&self) -> Vec<Instruction> {
        let forwarded = |key: &Pubkey| {
            self.signers
                .iter()
                .any(|signer| signer.pubkey == *key && signer.role == SubmitRole::Forwarded)
        };
        let message_only: Vec<Pubkey> = self
            .authorities()
            .map(|(key, _)| key)
            .filter(|key| !forwarded(key))
            .collect();
        let mut instructions = message_instructions(&self.message);
        instructions.remove(0);
        for meta in instructions
            .iter_mut()
            .flat_map(|instruction| &mut instruction.accounts)
        {
            meta.is_signer &= !message_only.contains(&meta.pubkey);
        }
        instructions
    }
}

struct Reader<'a> {
    data: &'a [u8],
    at: usize,
}

impl<'a> Reader<'a> {
    fn take(&mut self, len: usize) -> Option<&'a [u8]> {
        let bytes = self.data.get(self.at..self.at.checked_add(len)?)?;
        self.at += len;
        Some(bytes)
    }

    fn byte(&mut self) -> Option<u8> {
        Some(self.take(1)?[0])
    }

    /// A compact u16 length. One written in more bytes than it needs is
    /// refused later, when the data is written again and compared.
    fn short_len(&mut self) -> Option<usize> {
        let mut len = 0usize;
        for shift in [0, 7, 14] {
            let byte = self.byte()?;
            len |= usize::from(byte & 0x7f) << shift;
            if byte & 0x80 == 0 {
                return Some(len);
            }
        }
        None
    }
}

/// Write `signature` into the place `authority` has in the data of an
/// `Execute` whose accounts are `keys`. The signature is checked against the
/// authorization message first.
pub fn fill_submit_signature(
    keys: &[Pubkey],
    data: &mut [u8],
    authority: &Pubkey,
    signature: &Signature,
) -> Result<(), ProgrammaticError> {
    let submission = Submission::parse_parts(keys, data).ok_or(ProgrammaticError::NotAnExecute)?;
    let offset = submission
        .signers
        .iter()
        .find_map(|signer| match signer.role {
            SubmitRole::Authority { offset, .. } if signer.pubkey == *authority => Some(offset),
            _ => None,
        })
        .ok_or(ProgrammaticError::NotAnAuthority(*authority))?;
    if !signature.verify(authority.as_ref(), &submission.signing_bytes) {
        return Err(ProgrammaticError::BadSignature(*authority));
    }
    data[offset..offset + SIGNATURE_BYTES].copy_from_slice(signature.as_ref());
    Ok(())
}

/// Every instruction of `message` with its accounts resolved and flagged.
pub fn message_instructions(message: &v1::Message) -> Vec<Instruction> {
    message
        .instructions
        .iter()
        .filter_map(|compiled| {
            let program_id = *message
                .account_keys
                .get(usize::from(compiled.program_id_index))?;
            let accounts = compiled
                .accounts
                .iter()
                .map(|index| {
                    let index = usize::from(*index);
                    Some(AccountMeta {
                        pubkey: *message.account_keys.get(index)?,
                        is_signer: message.is_signer(index),
                        is_writable: is_writable(message, index),
                    })
                })
                .collect::<Option<Vec<_>>>()?;
            Some(Instruction {
                program_id,
                accounts,
                data: compiled.data.clone(),
            })
        })
        .collect()
}
