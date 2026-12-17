//! What a validator holds a v1 transaction (SIMD-0385) to, beyond what its
//! bytes can say.
//!
//! `solana-message` had these as constants, and `v1::Message::validate`
//! refused a message over them. From 6.0 it checks only what the wire format
//! can hold (255 instructions and addresses), and from 6.1 it marks its size
//! constant as deprecated: the limits are the protocol's, for a validator to
//! enforce. A wallet shows them and builds within them, so they are written
//! out here, and [`check_v1`] is what `validate` no longer does.

use solana_message::v1;
use std::collections::BTreeSet;

/// The most bytes of a v1 transaction: its message and its signatures.
pub const MAX_TRANSACTION_SIZE: usize = 4096;

/// The most addresses a v1 message names.
pub const MAX_ADDRESSES: u8 = 64;

/// The most instructions of a v1 message.
pub const MAX_INSTRUCTIONS: u8 = 64;

/// The most signatures of a v1 transaction.
pub const MAX_SIGNATURES: u8 = 12;

/// The rules of SIMD-0385 that `v1::Message::validate` checked up to
/// `solana-message` 5 and no longer does: the counts above, no address named
/// twice, and a heap size in whole KiB between the least and the most.
/// Call it beside `validate`, which keeps the rest.
pub(crate) fn check_v1(message: &v1::Message) -> Result<(), &'static str> {
    if message.header.num_required_signatures > MAX_SIGNATURES {
        return Err("too many signatures (max 12)");
    }
    if message.instructions.len() > usize::from(MAX_INSTRUCTIONS) {
        return Err("too many instructions (max 64)");
    }
    if message.account_keys.len() > usize::from(MAX_ADDRESSES) {
        return Err("too many addresses (max 64)");
    }
    let unique: BTreeSet<_> = message.account_keys.iter().collect();
    if unique.len() != message.account_keys.len() {
        return Err("duplicate addresses found in message");
    }
    if let Some(heap) = message.config.heap_size {
        if heap % 1024 != 0 || !(v1::MIN_HEAP_SIZE..=v1::MAX_HEAP_SIZE).contains(&heap) {
            return Err("heap size must be a multiple of 1024");
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use solana_hash::Hash;
    use solana_message::compiled_instruction::CompiledInstruction;
    use solana_message::v1::TransactionConfig;
    use solana_message::MessageHeader;
    use solana_pubkey::Pubkey;

    /// A message of `signers` signers, `keys` addresses and `instructions`
    /// instructions, which `validate` takes.
    fn message(signers: u8, keys: usize, instructions: usize) -> v1::Message {
        let account_keys: Vec<Pubkey> = (0..keys)
            .map(|at| {
                let mut bytes = [0; 32];
                bytes[..8].copy_from_slice(&(at as u64 + 1).to_le_bytes());
                Pubkey::new_from_array(bytes)
            })
            .collect();
        let instruction = CompiledInstruction {
            program_id_index: (keys - 1) as u8,
            accounts: vec![0],
            data: vec![],
        };
        v1::Message::new(
            MessageHeader {
                num_required_signatures: signers,
                num_readonly_signed_accounts: 0,
                num_readonly_unsigned_accounts: 1,
            },
            TransactionConfig::empty(),
            Hash::new_from_array([7; 32]),
            account_keys,
            vec![instruction; instructions],
        )
    }

    /// Each of these the SDK's `validate` now takes, and the check here
    /// refuses as the SDK did.
    #[test]
    fn what_validate_dropped_is_still_refused() {
        let at_the_limits = message(MAX_SIGNATURES, 64, 64);
        assert_eq!(at_the_limits.validate(), Ok(()));
        assert_eq!(check_v1(&at_the_limits), Ok(()));

        let cases = [
            (message(13, 20, 1), "too many signatures (max 12)"),
            (message(1, 3, 65), "too many instructions (max 64)"),
            (message(1, 65, 1), "too many addresses (max 64)"),
        ];
        for (over, reason) in cases {
            assert_eq!(over.validate(), Ok(()), "{reason}");
            assert_eq!(check_v1(&over), Err(reason));
        }

        let mut twice = message(1, 4, 1);
        twice.account_keys[2] = twice.account_keys[1];
        assert_eq!(twice.validate(), Ok(()));
        assert_eq!(
            check_v1(&twice),
            Err("duplicate addresses found in message")
        );

        for heap in [1, 32 * 1024 + 1, 16 * 1024, 257 * 1024] {
            let mut odd = message(1, 3, 1);
            odd.config.heap_size = Some(heap);
            assert_eq!(odd.validate(), Ok(()), "{heap}");
            assert_eq!(
                check_v1(&odd),
                Err("heap size must be a multiple of 1024"),
                "{heap}"
            );
        }
        for heap in [32 * 1024, 64 * 1024, 256 * 1024] {
            let mut whole = message(1, 3, 1);
            whole.config.heap_size = Some(heap);
            assert_eq!(check_v1(&whole), Ok(()), "{heap}");
        }
    }
}
