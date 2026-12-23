//! Writing signatures into a transaction's slots.

use crate::error::SignError;
use crate::keys::signer::WalletSigner;
use crate::tx::decode::{parse_wire, TxFormat, WireView};
use solana_pubkey::Pubkey;
use solana_signature::{Signature, SIGNATURE_BYTES};
use typed_transaction::{SignatureScheme, TypedSignature};

/// Fill empty (or invalid) signature slots with matching local signers.
/// Already-valid signatures are kept. Partial signing is allowed. Works on
/// legacy, v0, v1 and v2 wires.
///
/// In a v2 wire a signer fills its typed entry, which has to be the one the
/// unsigned wire laid out for it: of its scheme, and for a scheme with a
/// public key, with its bump and public key. What it makes is verified
/// before it is written. In any other wire every signature is an Ed25519
/// one, so a key of another scheme cannot sign it.
pub fn apply_local_signatures(
    wire: &[u8],
    signers: &[&dyn WalletSigner],
) -> Result<Vec<u8>, SignError> {
    let view = parse_wire(wire).map_err(|e| SignError::Message(e.to_string()))?;
    let mut out = view.wire.clone();
    let mut wrote = 0usize;
    let mut missing = 0usize;

    for (i, slot) in view.slots.iter().enumerate() {
        if view.slot_valid(i) {
            continue;
        }
        let pubkey = view.static_keys[i];
        missing += 1;
        let Some(signer) = signers.iter().find(|s| s.pubkey() == pubkey) else {
            continue;
        };
        if view.format == TxFormat::V2 {
            let entry = signer.try_sign_typed(&view.message)?;
            check_entry(&view, i, &pubkey, &entry)?;
            out[slot.range()].copy_from_slice(entry.signature());
        } else {
            let signature = signer.try_sign_message(&view.message)?;
            out[slot.range()].copy_from_slice(signature.as_ref());
        }
        wrote += 1;
    }

    if wrote == 0 && missing > 0 {
        return Err(SignError::NoLocalSigner);
    }
    Ok(out)
}

/// The index of the slot `pubkey` signs.
fn slot_of(view: &WireView, pubkey: &Pubkey) -> Result<usize, SignError> {
    view.static_keys
        .iter()
        .take(view.num_required_signatures)
        .position(|key| key == pubkey)
        .ok_or_else(|| SignError::Message("this pubkey is not a required signer".into()))
}

/// Whether `entry` may be written into slot `index` of the v2 wire `view`,
/// the slot of `pubkey`: it is the entry laid out there, and its signature
/// verifies for `pubkey` over the message.
fn check_entry(
    view: &WireView,
    index: usize,
    pubkey: &Pubkey,
    entry: &TypedSignature,
) -> Result<(), SignError> {
    let slot = &view.slots[index];
    let bump = entry.bump();
    if slot.scheme != entry.scheme()
        || view.wire[slot.bump.clone()] != *bump.as_slice()
        || view.wire[slot.public_key.clone()] != *entry.public_key()
        || slot.len != entry.signature().len()
    {
        return Err(SignError::Message(format!(
            "the transaction's entry for this signer ({}) is not the one this key fills: it is of another scheme, bump or public key",
            slot.scheme
        )));
    }
    if !entry.verify(pubkey, &view.message) {
        return Err(SignError::Message(
            "signature does not match this transaction".into(),
        ));
    }
    Ok(())
}

/// Write one verified Ed25519 signature into the slot for `pubkey`, as one
/// made on another device or a hardware wallet is. In a v2 wire the slot
/// has to be an Ed25519 entry.
pub fn insert_signature(
    wire: &[u8],
    pubkey: &Pubkey,
    signature: &[u8; SIGNATURE_BYTES],
) -> Result<Vec<u8>, SignError> {
    let view = parse_wire(wire).map_err(|e| SignError::Message(e.to_string()))?;
    let index = slot_of(&view, pubkey)?;
    let slot = &view.slots[index];
    if slot.scheme != SignatureScheme::Ed25519 {
        return Err(SignError::Message(format!(
            "this signer signs with {}, not with an Ed25519 signature",
            slot.scheme
        )));
    }
    let sig = Signature::from(*signature);
    if !sig.verify(pubkey.as_ref(), &view.message) {
        return Err(SignError::Message(
            "signature does not match this transaction".into(),
        ));
    }
    let mut out = view.wire.clone();
    out[slot.range()].copy_from_slice(signature);
    Ok(out)
}

/// Copy the signature of slot `index` of `from` into `wire`, the same
/// transaction with other signatures. Whatever its scheme: the slot has to be
/// laid out alike in both, and what `from` holds there to verify.
pub fn copy_signature(wire: &[u8], from: &WireView, index: usize) -> Result<Vec<u8>, SignError> {
    let into = parse_wire(wire).map_err(|e| SignError::Message(e.to_string()))?;
    let entry = |view: &WireView| {
        let slot = view.slots.get(index)?;
        let bump = view.wire.get(slot.bump.clone())?.to_vec();
        let public_key = view.wire.get(slot.public_key.clone())?.to_vec();
        Some((slot.clone(), bump, public_key))
    };
    if into.message != from.message || entry(&into) != entry(from) || !from.slot_valid(index) {
        return Err(SignError::Message(
            "signature does not match this transaction".into(),
        ));
    }
    let range = from.slots[index].range();
    let mut out = into.wire;
    out[range.clone()].copy_from_slice(&from.wire[range]);
    Ok(out)
}

/// Write one verified typed signature into the slot for `pubkey`.
///
/// In a v2 wire the entry has to be the one laid out for `pubkey`: of its
/// scheme, and for a scheme with a public key, with the same bump and
/// public key. In any other wire only an Ed25519 signature has a place.
pub fn insert_typed_signature(
    wire: &[u8],
    pubkey: &Pubkey,
    signature: &TypedSignature,
) -> Result<Vec<u8>, SignError> {
    let view = parse_wire(wire).map_err(|e| SignError::Message(e.to_string()))?;
    if view.format != TxFormat::V2 {
        return match signature {
            TypedSignature::Ed25519(signature) => {
                insert_signature(wire, pubkey, &<[u8; SIGNATURE_BYTES]>::from(*signature))
            }
            other => Err(SignError::Message(format!(
                "only a v2 transaction holds a {} signature",
                other.scheme()
            ))),
        };
    }
    let index = slot_of(&view, pubkey)?;
    check_entry(&view, index, pubkey, signature)?;
    let mut out = view.wire.clone();
    out[view.slots[index].range()].copy_from_slice(signature.signature());
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::fixtures::transfer;
    use crate::keys::signer::KeypairSigner;
    use crate::tx::decode::{decode_transaction, LookupTables};
    use solana_hash::Hash;
    use solana_instruction::Instruction;
    use solana_message::v0::Message as V0Message;
    use solana_message::{Message as LegacyMessage, VersionedMessage};
    use solana_transaction::versioned::VersionedTransaction;

    fn legacy_wire(instructions: &[Instruction], payer: &Pubkey) -> Vec<u8> {
        let mut message = LegacyMessage::new(instructions, Some(payer));
        message.recent_blockhash = Hash::new_from_array([1; 32]);
        let nsig = usize::from(message.header.num_required_signatures);
        wincode::serialize(&VersionedTransaction {
            signatures: vec![Signature::default(); nsig],
            message: VersionedMessage::Legacy(message),
        })
        .unwrap()
    }

    fn v0_transfer_wire(payer: &Pubkey, to: &Pubkey) -> Vec<u8> {
        let header = solana_message::MessageHeader {
            num_required_signatures: 1,
            num_readonly_signed_accounts: 0,
            num_readonly_unsigned_accounts: 1,
        };
        let data = {
            let mut data = 2u32.to_le_bytes().to_vec();
            data.extend_from_slice(&5u64.to_le_bytes());
            data
        };
        let message = V0Message {
            header,
            account_keys: vec![*payer, crate::ids::SYSTEM_PROGRAM_ID, *to],
            recent_blockhash: Hash::new_from_array([1; 32]),
            instructions: vec![solana_message::compiled_instruction::CompiledInstruction {
                program_id_index: 1,
                accounts: vec![0, 2],
                data,
            }],
            address_table_lookups: vec![],
        };
        wincode::serialize(&VersionedTransaction {
            signatures: vec![Signature::default()],
            message: VersionedMessage::V0(message),
        })
        .unwrap()
    }

    #[test]
    fn signs_and_inserts_into_a_legacy_slot() {
        let from = KeypairSigner::new_random();
        let wire = legacy_wire(
            &[transfer(from.pubkey(), Pubkey::new_from_array([2; 32]), 5)],
            &from.pubkey(),
        );
        let signed = apply_local_signatures(&wire, &[&from as &dyn WalletSigner]).unwrap();
        let tx = decode_transaction(&signed, &LookupTables::new()).unwrap();
        assert!(tx.signers[0].valid);

        let again = apply_local_signatures(&signed, &[&from as &dyn WalletSigner]).unwrap();
        assert_eq!(again, signed);

        let view = parse_wire(&wire).unwrap();
        let signature = from.try_sign_message(&view.message).unwrap();
        let mut bytes = [0u8; SIGNATURE_BYTES];
        bytes.copy_from_slice(signature.as_ref());
        let inserted = insert_signature(&wire, &from.pubkey(), &bytes).unwrap();
        assert!(
            decode_transaction(&inserted, &LookupTables::new())
                .unwrap()
                .signers[0]
                .valid
        );
    }

    #[test]
    fn signs_and_keeps_signatures_on_a_v0_slot() {
        let from = KeypairSigner::new_random();
        let to = Pubkey::new_from_array([2; 32]);
        let wire = v0_transfer_wire(&from.pubkey(), &to);
        assert_eq!(
            parse_wire(&wire).unwrap().format,
            crate::tx::decode::TxFormat::V0
        );

        let signed = apply_local_signatures(&wire, &[&from as &dyn WalletSigner]).unwrap();
        let tx = decode_transaction(&signed, &LookupTables::new()).unwrap();
        assert!(tx.signers[0].valid);
        assert_eq!(
            parse_wire(&signed).unwrap().format,
            crate::tx::decode::TxFormat::V0
        );

        let kept = apply_local_signatures(&signed, &[&from as &dyn WalletSigner]).unwrap();
        assert_eq!(kept, signed);

        let view = parse_wire(&wire).unwrap();
        let signature = from.try_sign_message(&view.message).unwrap();
        let mut bytes = [0u8; SIGNATURE_BYTES];
        bytes.copy_from_slice(signature.as_ref());
        let inserted = insert_signature(&wire, &from.pubkey(), &bytes).unwrap();
        assert!(
            decode_transaction(&inserted, &LookupTables::new())
                .unwrap()
                .signers[0]
                .valid
        );
    }
}
