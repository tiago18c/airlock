//! Reads an instruction's data from the front, a field at a time. Each read is
//! `None` when fewer bytes are left than it takes.

use solana_instruction::{AccountMeta, Instruction};
use solana_pubkey::Pubkey;

/// The bytes not read yet.
pub(crate) struct Reader<'a>(pub &'a [u8]);

impl<'a> Reader<'a> {
    pub fn take(&mut self, n: usize) -> Option<&'a [u8]> {
        let (head, rest) = self.0.split_at_checked(n)?;
        self.0 = rest;
        Some(head)
    }

    pub fn array<const N: usize>(&mut self) -> Option<[u8; N]> {
        self.take(N)?.try_into().ok()
    }

    pub fn u8(&mut self) -> Option<u8> {
        Some(self.take(1)?[0])
    }

    pub fn bool(&mut self) -> Option<bool> {
        match self.u8()? {
            0 => Some(false),
            1 => Some(true),
            _ => None,
        }
    }

    pub fn pubkey(&mut self) -> Option<Pubkey> {
        Some(Pubkey::new_from_array(self.array()?))
    }

    /// A Borsh count, `u32`, no more than `max` and no more than the bytes
    /// left: every item it counts takes at least one.
    pub fn count(&mut self, max: usize) -> Option<usize> {
        let n = usize::try_from(u32::from_le_bytes(self.array()?)).ok()?;
        (n <= max && n <= self.0.len()).then_some(n)
    }

    /// A compact `u16` length, also when it is written in more bytes than it
    /// needs.
    pub fn short_len(&mut self) -> Option<usize> {
        let mut len = 0usize;
        for shift in [0, 7, 14] {
            let byte = self.u8()?;
            len |= usize::from(byte & 0x7f) << shift;
            if byte & 0x80 == 0 {
                return Some(len);
            }
        }
        None
    }

    /// A Borsh list of whole instructions, each account with its two flags:
    /// at most `max` of them, each with at most `accounts` accounts and
    /// `data` bytes.
    pub fn instructions(
        &mut self,
        max: usize,
        accounts: usize,
        data: usize,
    ) -> Option<Vec<Instruction>> {
        (0..self.count(max)?)
            .map(|_| {
                let program_id = self.pubkey()?;
                let accounts = (0..self.count(accounts)?)
                    .map(|_| {
                        Some(AccountMeta {
                            pubkey: self.pubkey()?,
                            is_signer: self.bool()?,
                            is_writable: self.bool()?,
                        })
                    })
                    .collect::<Option<_>>()?;
                let length = self.count(data)?;
                Some(Instruction {
                    program_id,
                    accounts,
                    data: self.take(length)?.to_vec(),
                })
            })
            .collect()
    }
}
