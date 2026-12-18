//! v2 transactions (SIMD-0759) through the builder, the reader and the
//! signers: what a typed signer changes, and that nothing else changes.

use crate::error::{BuildError, DecodeError};
use crate::fixtures::{blockhash, pk, transfer};
use crate::ids::TxId;
use crate::keys::signer::{KeypairSigner, MlDsa44Signer, WalletSigner};
use crate::keys::typed::TypedSigners;
use crate::tx::builder::{
    compile_for_signers, compile_v1, compile_v1_budget, unsigned_wire, CompiledTx,
    ComputeBudgetSpec, NonceSpec,
};
use crate::tx::convert::{to_v1, to_v1_for_signers, Limits};
use crate::tx::decode::{
    decode_transaction, decode_v1_like_transaction, decode_v1_transaction, parse_wire,
    LookupTables, TxFormat,
};
use crate::tx::renew::{onto_nonce, renew};
use crate::tx::signatures::{apply_local_signatures, insert_signature, insert_typed_signature};
use crate::tx::site_message::{check_message, SiteMessageError};
use solana_instruction::{AccountMeta, Instruction};
use solana_message::v1::V1_PREFIX;
use solana_message::v2::V2_PREFIX;
use solana_message::{Message as LegacyMessage, VersionedMessage};
use solana_pubkey::Pubkey;
use solana_signature::{Signature, SIGNATURE_BYTES};
use solana_transaction::versioned::VersionedTransaction;
use solana_typed_signature::{SignatureScheme, TypedSignature, TypedSignatures};

/// An ML-DSA-44 key, the same for the same `seed`.
fn ml_dsa(seed: u8) -> MlDsa44Signer {
    MlDsa44Signer::from_seed(&[seed; 32]).unwrap()
}

/// The one entry `signer` makes over `message`.
fn entry_of(signer: &dyn WalletSigner, message: &[u8]) -> TypedSignatures {
    let mut entry = TypedSignatures::new();
    signer.try_sign_typed(message, &mut entry).unwrap();
    entry
}

/// An ML-DSA-44 entry of these parts.
fn ml_dsa_entry(bump: u8, public_key: &[u8], signature: &[u8]) -> TypedSignatures {
    let mut entry = TypedSignatures::new();
    entry
        .push_parts(SignatureScheme::MlDsa44, bump, public_key, signature)
        .unwrap();
    entry
}

fn ed25519(seed: u8) -> KeypairSigner {
    KeypairSigner::from_seed(&[seed; 32]).unwrap()
}

fn directory(signers: &[&MlDsa44Signer]) -> TypedSigners {
    let mut typed = TypedSigners::new();
    for signer in signers {
        assert_eq!(typed.insert(signer.description()).unwrap(), signer.pubkey());
    }
    typed
}

fn compile_typed(
    payer: Pubkey,
    instructions: Vec<Instruction>,
    typed: &TypedSigners,
) -> CompiledTx {
    compile_for_signers(
        payer,
        instructions,
        None,
        Some(blockhash(1)),
        ComputeBudgetSpec::default(),
        typed,
    )
    .unwrap()
}

/// `payer` pays and `other` signs too: a transfer from each.
fn two_signers(payer: Pubkey, other: Pubkey, typed: &TypedSigners) -> CompiledTx {
    compile_typed(
        payer,
        vec![transfer(payer, pk(2), 5), transfer(other, pk(2), 7)],
        typed,
    )
}

/// An instruction of `payer` that carries `len` bytes of data.
fn padded(payer: Pubkey, len: usize) -> Instruction {
    Instruction::new_with_bytes(pk(9), &vec![7; len], vec![AccountMeta::new(payer, true)])
}

fn decoded(wire: &[u8]) -> crate::tx::decode::DecodedTx {
    decode_transaction(wire, &LookupTables::new()).unwrap()
}

/// Whether every entry of the v2 `wire` verifies by the proposal's rules,
/// as the SDK reads them, and the transaction is one a validator would
/// take: the SDK's `verify_and_hash_message` sanitizes it and verifies
/// every entry.
fn all_valid(wire: &[u8]) -> bool {
    let tx: VersionedTransaction = wincode::deserialize_exact(wire).unwrap();
    matches!(tx.message, VersionedMessage::V2(_)) && tx.verify_and_hash_message().is_ok()
}

#[test]
fn with_no_typed_signer_the_builder_makes_the_v1_transaction_it_always_made() {
    let payer = ed25519(1).pubkey();
    let instructions = vec![transfer(payer, pk(2), 5)];
    let v1 = compile_v1(payer, instructions.clone(), None, Some(blockhash(1))).unwrap();
    assert_eq!(v1.wire[0], V1_PREFIX);
    assert_eq!(v1.wire[0], 0x81);
    assert_eq!(v1.wire.len(), v1.message.len() + SIGNATURE_BYTES);
    assert_eq!(parse_wire(&v1.wire).unwrap().format, TxFormat::V1);

    // No directory, an empty one, and one that names nobody who signs: the
    // same bytes.
    let budget = ComputeBudgetSpec {
        cu_limit: Some(50_000),
        cu_price_micro_lamports: Some(10),
        loaded_accounts_data_size: None,
    };
    let plain = compile_v1_budget(
        payer,
        instructions.clone(),
        None,
        Some(blockhash(1)),
        budget.clone(),
    )
    .unwrap();
    for typed in [TypedSigners::new(), directory(&[&ml_dsa(1), &ml_dsa(2)])] {
        let built = compile_for_signers(
            payer,
            instructions.clone(),
            None,
            Some(blockhash(1)),
            budget.clone(),
            &typed,
        )
        .unwrap();
        assert_eq!(built, plain);
        assert_eq!(built.wire[0], 0x81);
    }
    // And a v1 wire holds no typed signer and asks for nothing.
    assert_eq!(decoded(&plain.wire).typed_signers(), TypedSigners::new());
}

#[test]
fn a_typed_fee_payer_makes_a_v2_transaction_that_reads_back() {
    let payer = ml_dsa(1);
    let other = ed25519(2);
    let typed = directory(&[&payer]);
    let built = two_signers(payer.pubkey(), other.pubkey(), &typed);

    assert_eq!(built.wire[0], V2_PREFIX);
    assert_eq!(built.message[0], 0x82);
    assert_eq!(built.required_signers, vec![payer.pubkey(), other.pubkey()]);
    // The message, the payer's 3,734-byte entry, the other's 65-byte one.
    assert_eq!(built.wire.len(), built.message.len() + 3_734 + 65);
    assert!(built.wire.starts_with(&built.message));

    let view = parse_wire(&built.wire).unwrap();
    assert_eq!(view.format, TxFormat::V2);
    assert_eq!(view.message, built.message);
    assert_eq!(view.num_required_signatures, 2);
    assert_eq!(view.static_keys[..2], [payer.pubkey(), other.pubkey()]);
    assert_eq!(
        view.slots
            .iter()
            .map(|slot| (slot.scheme, slot.len))
            .collect::<Vec<_>>(),
        vec![
            (SignatureScheme::MlDsa44, 2_420),
            (SignatureScheme::Ed25519, 64)
        ]
    );
    assert_eq!(
        view.signature_offsets,
        vec![
            built.message.len() + 1 + 1 + 1_312,
            built.message.len() + 3_734 + 1
        ]
    );
    assert_eq!(
        &view.wire[view.slots[0].public_key.clone()],
        payer.public_key()
    );
    assert_eq!(view.wire[view.slots[0].bump.clone()], [payer.bump()]);
    assert!(view.slots[1].public_key.is_empty() && view.slots[1].bump.is_empty());
    assert_eq!(view.valid_signatures(), 0);
    assert!(!view.slot_filled(0) && !view.slot_filled(1));
    assert_eq!(view.ed25519_signature(0), None);
    assert_eq!(view.ed25519_signature(1), Some([0; 64]));
    assert!(view.lookup_table_keys.is_empty());
    assert_eq!(view.typed_signers(), TypedSigners::of_wire(&built.wire));

    // The same message as the v1 transaction of these instructions, but for
    // the version byte: accounts, instructions, limits and fee.
    let tx = decoded(&built.wire);
    let v1 = decoded(
        &compile_v1(
            payer.pubkey(),
            vec![
                transfer(payer.pubkey(), pk(2), 5),
                transfer(other.pubkey(), pk(2), 7),
            ],
            None,
            Some(blockhash(1)),
        )
        .unwrap()
        .wire,
    );
    assert_eq!(tx.format, TxFormat::V2);
    assert_eq!(tx.message[1..], v1.message[1..]);
    assert_eq!(
        (&tx.accounts, &tx.instructions, tx.budget, tx.lifetime),
        (&v1.accounts, &v1.instructions, v1.budget, v1.lifetime)
    );
    assert_eq!(tx.fee_payer(), Some(payer.pubkey()));
    assert_eq!(tx.fee_lamports(), 10_000);
    assert_eq!(tx.fee_lamports(), v1.fee_lamports());
    assert!(tx.signers.iter().all(|slot| !slot.filled && !slot.valid));
    assert_eq!(
        tx.signer_schemes(),
        vec![SignatureScheme::MlDsa44, SignatureScheme::Ed25519]
    );
    assert_eq!(v1.signer_schemes(), vec![SignatureScheme::Ed25519; 2]);
    assert_eq!((tx.size_limit(), v1.size_limit()), (8_192, 4_096));
    assert!(!tx.too_large() && tx.too_large_note(false).is_none());
    assert_eq!(
        tx.typed_signers().get(&payer.pubkey()),
        typed.get(&payer.pubkey())
    );

    // What takes a v1 transaction alone refuses it, and says why.
    assert_eq!(
        decode_v1_transaction(&built.wire),
        Err(DecodeError::V2NotCarried)
    );
    assert!(DecodeError::V2NotCarried.to_string().contains("v2"));
    assert_eq!(decode_v1_like_transaction(&built.wire).unwrap(), tx);
    assert_eq!(decode_v1_like_transaction(&v1.wire).unwrap(), v1);
    // The SDK reads what was built, as a v2 transaction.
    let read: VersionedTransaction = wincode::deserialize_exact(&built.wire).unwrap();
    assert!(matches!(read.message, VersionedMessage::V2(_)));
    assert_eq!(read.sanitize(), Ok(()));
    assert_eq!(read.message.serialize(), built.message);
    assert_eq!(wincode::serialize(&read).unwrap(), built.wire);
    assert!(!read.is_signed() && !tx.fully_signed());
}

#[test]
fn formats_say_what_they_are() {
    assert!(TxFormat::V1.is_v1_like() && TxFormat::V2.is_v1_like());
    assert!(!TxFormat::Legacy.is_v1_like() && !TxFormat::V0.is_v1_like());
    assert!(TxFormat::V1.crosses_devices() && TxFormat::V2.crosses_devices());
    for format in [TxFormat::Legacy, TxFormat::V0] {
        assert!(!format.crosses_devices(), "{format:?}");
    }
    assert_eq!(
        [TxFormat::Legacy, TxFormat::V0, TxFormat::V1, TxFormat::V2].map(TxFormat::name),
        ["legacy", "v0", "v1", "v2"]
    );
    assert_eq!(
        [TxFormat::Legacy, TxFormat::V0, TxFormat::V1, TxFormat::V2].map(TxFormat::size_limit),
        [1_232, 1_232, 4_096, 8_192]
    );
}

#[test]
fn each_signer_fills_its_own_entry_in_any_order() {
    let payer = ml_dsa(1);
    let second = ml_dsa(2);
    let other = ed25519(3);
    let typed = directory(&[&payer, &second]);
    let wire = compile_typed(
        payer.pubkey(),
        vec![
            transfer(payer.pubkey(), pk(2), 5),
            transfer(second.pubkey(), pk(2), 6),
            transfer(other.pubkey(), pk(2), 7),
        ],
        &typed,
    )
    .wire;
    assert_eq!(parse_wire(&wire).unwrap().slots.len(), 3);
    assert!(!all_valid(&wire));

    let signers: [&dyn WalletSigner; 3] = [&payer, &second, &other];
    // All at once.
    let at_once = apply_local_signatures(&wire, &signers).unwrap();
    assert!(all_valid(&at_once));
    assert_eq!(parse_wire(&at_once).unwrap().valid_signatures(), 3);
    assert!(decoded(&at_once).fully_signed());
    // Signing again changes nothing: valid entries are kept.
    assert_eq!(apply_local_signatures(&at_once, &signers).unwrap(), at_once);

    // One at a time, in every order. ML-DSA signing is randomized, so the
    // bytes differ from one order to the next, and every result is valid.
    for order in [[0, 1, 2], [2, 1, 0], [1, 2, 0], [2, 0, 1]] {
        let mut partial = wire.clone();
        for (done, index) in order.into_iter().enumerate() {
            partial = apply_local_signatures(&partial, &[signers[index]]).unwrap();
            let view = parse_wire(&partial).unwrap();
            assert_eq!(view.valid_signatures(), done + 1, "{order:?}");
            assert_eq!(partial.len(), wire.len());
            assert_eq!(view.message, parse_wire(&wire).unwrap().message);
            assert_eq!(all_valid(&partial), done == 2, "{order:?}");
        }
        // The Ed25519 entry is the same whatever came before it.
        let slot = parse_wire(&partial).unwrap().slots[2].range();
        assert_eq!(partial[slot.clone()], at_once[slot]);
    }

    // A key that signs nothing here is no signer.
    assert_eq!(
        apply_local_signatures(&wire, &[&ed25519(9) as &dyn WalletSigner]),
        Err(crate::error::SignError::NoLocalSigner)
    );
}

#[test]
fn a_signer_whose_entry_was_laid_out_for_another_key_or_scheme_is_refused() {
    let payer = ml_dsa(1);
    let undescribed = ml_dsa(2);
    // The second signer is an ML-DSA key the directory did not hold, so its
    // entry is an empty Ed25519 one, as the SDK lays out every signer's
    // (`VersionedTransaction::new_unsigned`). The key's entry takes its
    // place, and the wire grows by the difference.
    let wire = two_signers(payer.pubkey(), undescribed.pubkey(), &directory(&[&payer])).wire;
    assert_eq!(
        parse_wire(&wire).unwrap().slots[1].scheme,
        SignatureScheme::Ed25519
    );
    let grown = apply_local_signatures(&wire, &[&undescribed as &dyn WalletSigner]).unwrap();
    assert_eq!(grown.len(), wire.len() + 3734 - 65);
    let view = parse_wire(&grown).unwrap();
    assert_eq!(view.slots[1].scheme, SignatureScheme::MlDsa44);
    assert_eq!(view.valid_signatures(), 1);
    let signed = apply_local_signatures(&grown, &[&payer as &dyn WalletSigner]).unwrap();
    assert!(all_valid(&signed));
    // An Ed25519 entry that holds a signature is no placeholder.
    let by_ed25519 = ed25519(4);
    let wire = two_signers(payer.pubkey(), by_ed25519.pubkey(), &directory(&[&payer])).wire;
    let filled = apply_local_signatures(&wire, &[&by_ed25519 as &dyn WalletSigner]).unwrap();
    let pretender = MlDsa44Signer::from_seed(&[4; 32]).unwrap();
    let refused = insert_typed_signature(
        &filled,
        &by_ed25519.pubkey(),
        entry_of(&pretender, &parse_wire(&filled).unwrap().message)
            .first()
            .unwrap(),
    )
    .unwrap_err();
    assert!(refused.to_string().contains("Ed25519"), "{refused}");

    // In a v1 wire every signature is Ed25519: the key makes none.
    let v1 = compile_v1(
        payer.pubkey(),
        vec![transfer(payer.pubkey(), pk(2), 5)],
        None,
        Some(blockhash(1)),
    )
    .unwrap()
    .wire;
    assert_eq!(v1[0], 0x81);
    let refused = apply_local_signatures(&v1, &[&payer as &dyn WalletSigner]).unwrap_err();
    assert!(refused.to_string().contains("ML-DSA-44"), "{refused}");

    // The same key at another bump is another address, and its entry is
    // not the one laid out.
    let wire = two_signers(payer.pubkey(), ed25519(3).pubkey(), &directory(&[&payer])).wire;
    let entry = entry_of(&payer, &parse_wire(&wire).unwrap().message);
    let entry = entry.first().unwrap();
    assert_eq!(entry.scheme(), SignatureScheme::MlDsa44);
    let moved = ml_dsa_entry(
        entry.bump().wrapping_sub(1),
        entry.public_key(),
        entry.signature(),
    );
    assert!(insert_typed_signature(&wire, &payer.pubkey(), moved.first().unwrap()).is_err());
}

#[test]
fn a_transaction_is_named_by_its_signature_or_by_its_message() {
    let payer = ed25519(1);
    let v1 = compile_v1(
        payer.pubkey(),
        vec![transfer(payer.pubkey(), pk(2), 5)],
        None,
        Some(blockhash(1)),
    )
    .unwrap()
    .wire;
    assert_eq!(parse_wire(&v1).unwrap().id(), None);
    let signed = apply_local_signatures(&v1, &[&payer as &dyn WalletSigner]).unwrap();
    let view = parse_wire(&signed).unwrap();
    let signature = view.signature().unwrap();
    assert_eq!(view.id(), Some(TxId::Signature(signature)));
    assert_eq!(decoded(&signed).id(), view.id());
    assert_eq!(view.id().unwrap().to_string(), signature.to_string());

    let payer = ml_dsa(1);
    let other = ed25519(2);
    let wire = two_signers(payer.pubkey(), other.pubkey(), &directory(&[&payer])).wire;
    // Not until its fee payer has signed, as for v1.
    assert_eq!(parse_wire(&wire).unwrap().id(), None);
    let by_other = apply_local_signatures(&wire, &[&other as &dyn WalletSigner]).unwrap();
    assert_eq!(parse_wire(&by_other).unwrap().id(), None);

    let by_payer = apply_local_signatures(&wire, &[&payer as &dyn WalletSigner]).unwrap();
    let view = parse_wire(&by_payer).unwrap();
    // Never a signature, even with an Ed25519 fee payer's in the first entry.
    assert_eq!(view.signature(), None);
    let id = view.id().unwrap();
    assert_eq!(
        id,
        TxId::MessageHash(VersionedMessage::txid_raw_message(&view.message))
    );
    // The SDK's transaction id, of the transaction it reads.
    let read: VersionedTransaction = wincode::deserialize_exact(&by_payer).unwrap();
    assert_eq!(id.message_hash(), Some(read.txid()));
    assert_eq!(id.to_string().len(), 64);
    assert_eq!(id.to_string().parse(), Ok(id));
    // The id is of the message: another signature, or a second one by the
    // same key, leaves it.
    let both = apply_local_signatures(&by_payer, &[&other as &dyn WalletSigner]).unwrap();
    assert_eq!(parse_wire(&both).unwrap().id(), Some(id));
    assert_eq!(decoded(&both).id(), Some(id));
    let again = apply_local_signatures(&wire, &[&payer as &dyn WalletSigner]).unwrap();
    assert_ne!(again, by_payer);
    assert_eq!(parse_wire(&again).unwrap().id(), Some(id));

    let all_ed25519 = unsigned_wire(
        crate::tx::builder::message_of(&parse_wire(&v1).unwrap().message).unwrap(),
        &TypedSigners::of_wire(&wire),
    )
    .0;
    let signed = apply_local_signatures(&all_ed25519, &[&ed25519(1) as &dyn WalletSigner]).unwrap();
    let view = parse_wire(&signed).unwrap();
    assert_eq!(view.format, TxFormat::V2);
    assert!(view.slot_valid(0));
    assert_eq!(view.signature(), None);
    assert!(matches!(view.id(), Some(TxId::MessageHash(_))));
}

#[test]
fn a_signature_made_elsewhere_goes_into_its_entry_once_it_verifies() {
    let payer = ml_dsa(1);
    let device = ed25519(2);
    let wire = two_signers(payer.pubkey(), device.pubkey(), &directory(&[&payer])).wire;
    let message = parse_wire(&wire).unwrap().message;

    // A hardware wallet's 64 bytes, into the Ed25519 entry of a v2 wire.
    let signature: [u8; 64] = device.try_sign_message(&message).unwrap().into();
    let inserted = insert_signature(&wire, &device.pubkey(), &signature).unwrap();
    let view = parse_wire(&inserted).unwrap();
    assert!(view.slot_valid(1) && !view.slot_valid(0));
    assert_eq!(view.ed25519_signature(1), Some(signature));
    assert_eq!(inserted.len(), wire.len());
    // As a typed entry too.
    assert_eq!(
        insert_typed_signature(
            &wire,
            &device.pubkey(),
            TypedSignature::from(&Signature::from(signature))
        )
        .unwrap(),
        inserted
    );

    // Tampered, made by another key, or made for a v1 message of the same
    // body: none verifies, and nothing is written.
    let mut tampered = signature;
    tampered[10] ^= 1;
    assert!(insert_signature(&wire, &device.pubkey(), &tampered).is_err());
    let wrong_key: [u8; 64] = ed25519(7).try_sign_message(&message).unwrap().into();
    assert!(insert_signature(&wire, &device.pubkey(), &wrong_key).is_err());
    let mut as_v1 = message.clone();
    as_v1[0] = 0x81;
    let over_v1: [u8; 64] = device.try_sign_message(&as_v1).unwrap().into();
    assert!(insert_signature(&wire, &device.pubkey(), &over_v1).is_err());
    // Not a signer, and not an Ed25519 entry.
    assert!(insert_signature(&wire, &ed25519(7).pubkey(), &signature).is_err());
    let refused = insert_signature(&wire, &payer.pubkey(), &signature).unwrap_err();
    assert!(refused.to_string().contains("ML-DSA-44"), "{refused}");
    // An account that does not sign is not a signer either.
    assert!(insert_signature(&wire, &pk(2), &signature).is_err());

    // The ML-DSA entry, made elsewhere with the same key.
    let entry = entry_of(&payer, &message);
    let entry = entry.first().unwrap();
    let with_payer = insert_typed_signature(&inserted, &payer.pubkey(), entry).unwrap();
    assert!(all_valid(&with_payer));
    // Another key's entry, a tampered one, one over another message, and
    // one offered for the wrong signer.
    let stranger = entry_of(&ml_dsa(5), &message);
    assert!(insert_typed_signature(&wire, &payer.pubkey(), stranger.first().unwrap()).is_err());
    let mut bad = entry.signature().to_vec();
    bad[100] ^= 1;
    let bad = ml_dsa_entry(entry.bump(), entry.public_key(), &bad);
    assert!(insert_typed_signature(&wire, &payer.pubkey(), bad.first().unwrap()).is_err());
    let elsewhere = entry_of(&payer, b"another message");
    assert!(insert_typed_signature(&wire, &payer.pubkey(), elsewhere.first().unwrap()).is_err());
    assert!(insert_typed_signature(&wire, &device.pubkey(), entry).is_err());
    // A tampered wire: a signature that was valid no longer is.
    let mut changed = with_payer.clone();
    // The last byte of the message: the amount the second transfer moves.
    changed[message.len() - 1] ^= 1;
    let view = parse_wire(&changed).unwrap();
    assert_eq!(
        (view.slot_valid(0), view.slot_valid(1)),
        (false, false),
        "{:?}",
        view.static_keys
    );

    // A v1 wire has no place for it, and takes an Ed25519 one as before.
    let v1 = compile_v1(
        device.pubkey(),
        vec![transfer(device.pubkey(), pk(2), 5)],
        None,
        Some(blockhash(1)),
    )
    .unwrap()
    .wire;
    assert!(insert_typed_signature(&v1, &device.pubkey(), entry).is_err());
    let message = parse_wire(&v1).unwrap().message;
    let signature = device.try_sign_message(&message).unwrap();
    assert_eq!(
        insert_typed_signature(&v1, &device.pubkey(), TypedSignature::from(&signature)).unwrap(),
        insert_signature(&v1, &device.pubkey(), &signature.into()).unwrap()
    );
}

#[test]
fn every_signature_of_a_v2_transaction_is_handed_to_another_device() {
    use crate::transport::protocol::{decode_object, encode_object, QrObject, Signed};
    use crate::transport::{signature_objects, signed_by};
    use crate::wallets::relay::{accept_signature, SignatureUse};

    let payer = ml_dsa(1);
    let other = ed25519(2);
    let wire = two_signers(payer.pubkey(), other.pubkey(), &directory(&[&payer])).wire;
    assert!(signature_objects(&decoded(&wire)).is_empty());
    let signed = apply_local_signatures(&wire, &[&payer as &dyn WalletSigner, &other]).unwrap();
    let objects = signature_objects(&decoded(&signed));
    assert_eq!(
        objects.iter().map(|one| one.pubkey).collect::<Vec<_>>(),
        [payer.pubkey(), other.pubkey()]
    );
    // The Ed25519 signer's goes as it does for v1: its 64 bytes.
    let Signed::Transaction { signature, .. } = objects[1].signed else {
        panic!("a transaction signature");
    };
    assert_eq!(
        parse_wire(&signed).unwrap().ed25519_signature(1),
        Some(signature)
    );
    // The ML-DSA-44 signer's goes as its whole entry, as the wire holds it.
    let Signed::TypedTransaction { entry } = &objects[0].signed else {
        panic!("a typed entry");
    };
    assert_eq!(entry.len(), 3_734);
    assert_eq!(entry[0], 1);
    let view = parse_wire(&signed).unwrap();
    assert_eq!(view.typed_entry(0).as_ref(), Some(entry));
    assert_eq!(view.typed_entry(1), None);
    assert_eq!(signed_by(&objects[0].signed), Some(payer.pubkey()));

    // Each crosses as a QR object and goes back into the unsigned copy, in
    // either order, and the two make the transaction the signer made.
    let crossed: Vec<Signed> = objects
        .iter()
        .map(|one| {
            let object = QrObject::Signature(one.signed.clone());
            let QrObject::Signature(signed) =
                decode_object(&encode_object(&object).unwrap()).unwrap()
            else {
                panic!("a signature");
            };
            signed
        })
        .collect();
    let (with_typed, used) = accept_signature(&wire, &crossed[0]).unwrap();
    assert_eq!(used, SignatureUse::Transaction);
    let view = parse_wire(&with_typed).unwrap();
    assert!(view.slot_valid(0) && !view.slot_valid(1));
    let (both, _) = accept_signature(&with_typed, &crossed[1]).unwrap();
    assert_eq!(both, signed);
    let (ed_first, _) = accept_signature(&wire, &crossed[1]).unwrap();
    assert_eq!(accept_signature(&ed_first, &crossed[0]).unwrap().0, signed);
    assert!(all_valid(&both));
}

#[test]
fn a_typed_signature_from_another_device_is_refused_unless_it_verifies_for_its_signer() {
    use crate::transport::protocol::Signed;
    use crate::wallets::relay::accept_signature;

    let payer = ml_dsa(1);
    let other = ed25519(2);
    let wire = two_signers(payer.pubkey(), other.pubkey(), &directory(&[&payer])).wire;
    let message = parse_wire(&wire).unwrap().message;
    let good = entry_of(&payer, &message).as_bytes().to_vec();
    let typed = |entry: Vec<u8>| Signed::TypedTransaction { entry };
    let refused = |entry: Vec<u8>| {
        accept_signature(&wire, &typed(entry))
            .unwrap_err()
            .to_string()
    };
    assert!(accept_signature(&wire, &typed(good.clone())).is_ok());

    // A changed signature byte: it does not verify.
    let mut tampered = good.clone();
    let at = tampered.len() - 100;
    tampered[at] ^= 1;
    let why = refused(tampered);
    assert!(why.contains("does not verify"), "{why}");
    // Made over another message: the same.
    let why = refused(entry_of(&payer, b"another message").as_bytes().to_vec());
    assert!(why.contains("does not verify"), "{why}");
    // A key that does not sign this transaction.
    let stranger = ml_dsa(5);
    let why = refused(entry_of(&stranger, &message).as_bytes().to_vec());
    assert!(why.contains("does not sign this transaction"), "{why}");
    assert!(why.contains(&stranger.pubkey().to_string()), "{why}");
    // The signer's key at another bump is another address, which does not
    // sign it: neither when it signed at that bump, nor when the bump of
    // its good entry is changed on the way.
    let lower = (0..payer.bump())
        .rev()
        .find(|bump| ml_dsa(1).with_bump(*bump).is_ok())
        .unwrap();
    let moved = ml_dsa(1).with_bump(lower).unwrap();
    let why = refused(entry_of(&moved, &message).as_bytes().to_vec());
    assert!(why.contains("does not sign this transaction"), "{why}");
    let mut rebumped = good.clone();
    rebumped[1] = lower;
    let why = refused(rebumped);
    assert!(why.contains("does not sign this transaction"), "{why}");
    // A bump whose address is on the curve names no signer at all.
    let on_curve = (0..=u8::MAX)
        .find(|bump| {
            solana_typed_signature::derive_address(
                SignatureScheme::MlDsa44,
                *bump,
                payer.public_key(),
            )
            .is_none()
        })
        .unwrap();
    let mut no_address = good.clone();
    no_address[1] = on_curve;
    let why = refused(no_address);
    assert!(why.contains("names no address"), "{why}");
    // Bytes that are no entry: an unknown scheme, cut short, too long, and
    // an Ed25519 entry, which names no key.
    let mut unknown = good.clone();
    unknown[0] = 9;
    assert!(refused(unknown).contains("cannot be read"));
    assert!(refused(good[..good.len() - 1].to_vec()).contains("cannot be read"));
    let mut longer = good.clone();
    longer.push(0);
    assert!(refused(longer).contains("more bytes"));
    let mut ed_entry = vec![0];
    ed_entry.extend([3; 64]);
    assert!(refused(ed_entry).contains("names no address"));

    // A v1 transaction has no place for it.
    let v1 = compile_v1(
        other.pubkey(),
        vec![transfer(other.pubkey(), pk(2), 5)],
        None,
        Some(blockhash(1)),
    )
    .unwrap()
    .wire;
    let why = accept_signature(&v1, &typed(good)).unwrap_err().to_string();
    assert!(why.contains("only a v2 transaction holds"), "{why}");
}

#[test]
fn a_v2_transaction_of_any_size_up_to_its_limit_crosses_by_qr() {
    use crate::transport::protocol::{
        decode_object, encode_frames, encode_object, QrObject, DEFAULT_CHUNK,
    };
    let payer = ml_dsa(1);
    let typed = directory(&[&payer]);
    let codes = |wire: &[u8]| {
        let payload = encode_object(&QrObject::Transaction(wire.to_vec())).unwrap();
        assert_eq!(
            decode_object(&payload).unwrap(),
            QrObject::Transaction(wire.to_vec())
        );
        encode_frames(&payload, DEFAULT_CHUNK).unwrap().len()
    };
    // Some 6,500 bytes unsigned, its ML-DSA-44 entry laid out, then signed:
    // the same length.
    let unsigned = compile_typed(payer.pubkey(), vec![padded(payer.pubkey(), 2_700)], &typed).wire;
    assert!(
        (6_400..=6_600).contains(&unsigned.len()),
        "{}",
        unsigned.len()
    );
    let signed = apply_local_signatures(&unsigned, &[&payer as &dyn WalletSigner]).unwrap();
    assert_eq!(signed.len(), unsigned.len());
    assert_eq!(codes(&unsigned), 9);
    assert_eq!(codes(&signed), 9);
    // The largest a v2 transaction can be, signed.
    let room = solana_message::v2::MAX_TRANSACTION_SIZE - unsigned.len();
    let largest = compile_typed(
        payer.pubkey(),
        vec![padded(payer.pubkey(), 2_700 + room)],
        &typed,
    )
    .wire;
    let largest = apply_local_signatures(&largest, &[&payer as &dyn WalletSigner]).unwrap();
    assert_eq!(largest.len(), solana_message::v2::MAX_TRANSACTION_SIZE);
    assert_eq!(codes(&largest), 11);
    // A byte more is no object.
    let mut over = largest.clone();
    over.push(0);
    assert!(encode_object(&QrObject::Transaction(over)).is_err());
}

#[test]
fn a_rebuilt_v2_transaction_stays_v2_with_its_entries_emptied() {
    use crate::wallets::relay::{
        fit_compute_units, fit_loaded_accounts, with_blockhash, with_compute_unit_limit,
        with_heap_size,
    };
    let payer = ml_dsa(1);
    let other = ed25519(2);
    let typed = directory(&[&payer]);
    let unsigned = two_signers(payer.pubkey(), other.pubkey(), &typed).wire;
    let signed = apply_local_signatures(&unsigned, &[&payer as &dyn WalletSigner, &other]).unwrap();
    assert!(all_valid(&signed));
    let before = decoded(&signed);

    let kept = |wire: &[u8]| {
        let tx = decoded(wire);
        assert_eq!(tx.format, TxFormat::V2);
        // Same signers, same entries, and nothing signed.
        assert_eq!(tx.typed_signers(), before.typed_signers());
        assert_eq!(tx.signer_schemes(), before.signer_schemes());
        assert_eq!(
            tx.signers
                .iter()
                .map(|slot| slot.pubkey)
                .collect::<Vec<_>>(),
            vec![payer.pubkey(), other.pubkey()]
        );
        assert!(tx.signers.iter().all(|slot| !slot.filled));
        assert_eq!(tx.instructions, before.instructions);
        // It can be signed again.
        let again = apply_local_signatures(wire, &[&payer as &dyn WalletSigner, &other]).unwrap();
        assert!(all_valid(&again));
        tx
    };

    assert_eq!(
        kept(&with_blockhash(&signed, blockhash(7)).unwrap()).lifetime,
        blockhash(7)
    );
    assert_eq!(
        kept(&fit_compute_units(&signed, 10_000).unwrap())
            .budget
            .compute_unit_limit,
        Some(11_000)
    );
    assert!(kept(&fit_loaded_accounts(&signed, 5_000).unwrap())
        .budget
        .loaded_accounts_data_size_limit
        .is_some_and(|limit| limit < 10_000));
    assert_eq!(
        kept(&with_heap_size(&signed, 64 * 1024).unwrap())
            .budget
            .heap_size,
        Some(64 * 1024)
    );
    assert_eq!(
        kept(&with_compute_unit_limit(&signed, 123_456).unwrap())
            .budget
            .compute_unit_limit,
        Some(123_456)
    );
    // A change that changes nothing keeps the signatures, as for v1.
    let limit = before.budget.compute_unit_limit.unwrap();
    assert_eq!(with_compute_unit_limit(&signed, limit).unwrap(), signed);

    // A new blockhash through `renew`, which reads the wire itself.
    assert_eq!(
        kept(&renew(&signed, blockhash(8), &[]).unwrap()).lifetime,
        blockhash(8)
    );
    // An Ed25519 signer is swapped for another key. A typed signer is not.
    let fresh = ed25519(4);
    let swapped = renew(&signed, blockhash(8), &[(other.pubkey(), fresh.pubkey())]).unwrap();
    let tx = decoded(&swapped);
    assert_eq!(tx.format, TxFormat::V2);
    assert_eq!(tx.signers[1].pubkey, fresh.pubkey());
    assert_eq!(tx.typed_signers(), before.typed_signers());
    assert!(all_valid(
        &apply_local_signatures(&swapped, &[&payer as &dyn WalletSigner, &fresh]).unwrap()
    ));
    let refused = renew(&signed, blockhash(8), &[(payer.pubkey(), fresh.pubkey())]).unwrap_err();
    assert!(refused.to_string().contains("Ed25519"), "{refused}");

    // Onto a durable nonce: recompiled, with the advance first.
    let nonce = NonceSpec {
        account: pk(4),
        authority: other.pubkey(),
        hash: blockhash(9),
    };
    let moved = onto_nonce(&decoded(&unsigned), &nonce).unwrap();
    let tx = decoded(&moved);
    assert_eq!(tx.format, TxFormat::V2);
    assert!(tx.uses_durable_nonce);
    assert_eq!(tx.lifetime, blockhash(9));
    assert_eq!(tx.typed_signers(), before.typed_signers());
    assert_eq!(tx.instructions.len(), before.instructions.len() + 1);
    assert!(all_valid(
        &apply_local_signatures(&moved, &[&payer as &dyn WalletSigner, &other]).unwrap()
    ));

    // The v1 transaction of the same instructions goes through the same
    // changes and stays v1.
    let v1 = compile_v1(
        payer.pubkey(),
        vec![transfer(other.pubkey(), pk(2), 7)],
        None,
        Some(blockhash(1)),
    )
    .unwrap()
    .wire;
    for rebuilt in [
        with_blockhash(&v1, blockhash(7)).unwrap(),
        renew(&v1, blockhash(8), &[]).unwrap(),
        onto_nonce(&decoded(&v1), &nonce).unwrap(),
    ] {
        assert_eq!(rebuilt[0], 0x81);
    }
}

#[test]
fn a_v2_transaction_of_ed25519_signers_alone_stays_v2_when_rebuilt() {
    let payer = ed25519(1);
    let v1 = compile_v1(
        payer.pubkey(),
        vec![transfer(payer.pubkey(), pk(2), 5)],
        None,
        Some(blockhash(1)),
    )
    .unwrap();
    // As a site may send one: v2, with no typed signer in it.
    let stay = TypedSigners::of_wire(
        &two_signers(
            ml_dsa(1).pubkey(),
            payer.pubkey(),
            &directory(&[&ml_dsa(1)]),
        )
        .wire,
    );
    let (wire, message) =
        unsigned_wire(crate::tx::builder::message_of(&v1.message).unwrap(), &stay);
    assert_eq!(wire.len(), message.len() + 65);
    let tx = decoded(&wire);
    assert_eq!(tx.format, TxFormat::V2);
    assert!(tx.typed_signers().is_empty());

    let rebuilt = crate::wallets::relay::with_blockhash(&wire, blockhash(5)).unwrap();
    assert_eq!(decoded(&rebuilt).format, TxFormat::V2);
    assert_eq!(
        decoded(&renew(&wire, blockhash(5), &[]).unwrap()).format,
        TxFormat::V2
    );
    let signed = apply_local_signatures(&rebuilt, &[&payer as &dyn WalletSigner]).unwrap();
    assert!(all_valid(&signed));
    // The same key's signature over the v1 message is not one over this.
    let over_v1 = apply_local_signatures(&v1.wire, &[&payer as &dyn WalletSigner]).unwrap();
    let v1_signature = parse_wire(&over_v1).unwrap().ed25519_signature(0).unwrap();
    assert!(insert_signature(&wire, &payer.pubkey(), &v1_signature).is_err());
}

fn legacy_wire(instructions: &[Instruction], payer: &Pubkey) -> Vec<u8> {
    let mut message = LegacyMessage::new(instructions, Some(payer));
    message.recent_blockhash = blockhash(1);
    let nsig = usize::from(message.header.num_required_signatures);
    wincode::serialize(&VersionedTransaction {
        signatures: TypedSignatures::unsigned(nsig),
        message: VersionedMessage::Legacy(message),
    })
    .unwrap()
}

#[test]
fn a_legacy_transaction_a_typed_signer_must_sign_is_rewritten_as_v2() {
    let payer = ml_dsa(1);
    let other = ed25519(2);
    let legacy = decoded(&legacy_wire(
        &[
            transfer(payer.pubkey(), pk(2), 5),
            transfer(other.pubkey(), pk(2), 7),
        ],
        &payer.pubkey(),
    ));
    assert_eq!(legacy.format, TxFormat::Legacy);
    let known = [payer.pubkey(), other.pubkey()];

    // With no directory it is the v1 rewrite, which that key cannot sign.
    let v1 = to_v1(&legacy, &known).unwrap();
    assert_eq!(v1.wire[0], 0x81);

    let typed = directory(&[&payer]);
    let v2 = to_v1_for_signers(&legacy, &known, Limits::Runtime, &[], &typed).unwrap();
    assert_eq!(v2.from, TxFormat::Legacy);
    let tx = decoded(&v2.wire);
    assert_eq!(tx.format, TxFormat::V2);
    assert_eq!(tx.message[1..], decoded(&v1.wire).message[1..]);
    assert_eq!(
        tx.typed_signers().get(&payer.pubkey()),
        typed.get(&payer.pubkey())
    );
    assert!(all_valid(
        &apply_local_signatures(&v2.wire, &[&payer as &dyn WalletSigner, &other]).unwrap()
    ));
    // With a directory that names none of its signers: v1, the same bytes.
    assert_eq!(
        to_v1_for_signers(
            &legacy,
            &known,
            Limits::Runtime,
            &[],
            &directory(&[&ml_dsa(8)])
        )
        .unwrap(),
        v1
    );

    // A v2 transaction is not rewritten, as a v1 one is not.
    let refused = to_v1(&tx, &known).unwrap_err();
    assert!(refused.to_string().contains("already v2"), "{refused}");
    let refused = to_v1(&decoded(&v1.wire), &known).unwrap_err();
    assert!(refused.to_string().contains("already v1"), "{refused}");
}

#[test]
fn each_format_is_refused_one_byte_past_its_own_limit() {
    let payer = ml_dsa(1);
    let typed = directory(&[&payer]);
    let build = |len: usize, typed: &TypedSigners| {
        compile_for_signers(
            payer.pubkey(),
            vec![padded(payer.pubkey(), len)],
            None,
            Some(blockhash(1)),
            ComputeBudgetSpec::default(),
            typed,
        )
    };
    let empty = build(0, &typed).unwrap().wire.len();
    let room = 8_192 - empty;
    let exact = build(room, &typed).unwrap();
    assert_eq!(exact.wire.len(), 8_192);
    // The payer's entry leaves 4,458 bytes for the message.
    assert_eq!(exact.message.len(), 4_458);
    let tx = decoded(&exact.wire);
    assert!(!tx.too_large());
    assert!(all_valid(
        &apply_local_signatures(&exact.wire, &[&payer as &dyn WalletSigner]).unwrap()
    ));
    assert_eq!(
        build(room + 1, &typed),
        Err(BuildError::TooLargeV2 { len: 8_193 })
    );
    let error = BuildError::TooLargeV2 { len: 8_193 };
    assert_eq!(error.too_large(), Some((8_193, 8_192)));
    assert!(error.to_string().contains("v2") && error.to_string().contains("8192"));

    // v1, with the same key's address as an ordinary signer: 4,096.
    let none = TypedSigners::new();
    let empty = build(0, &none).unwrap().wire.len();
    assert_eq!(build(4_096 - empty, &none).unwrap().wire.len(), 4_096);
    let over = build(4_096 - empty + 1, &none).unwrap_err();
    assert_eq!(over, BuildError::TooLarge { len: 4_097 });
    assert_eq!(over.too_large(), Some((4_097, 4_096)));
    assert_eq!(BuildError::BlockhashOffline.too_large(), None);

    // A v2 wire past its limit is still read, and says so.
    let message = crate::tx::builder::message_of(&exact.message).unwrap();
    let mut longer = message.clone();
    longer.instructions[0].data.push(7);
    let (wire, _) = unsigned_wire(longer, &typed);
    assert_eq!(wire.len(), 8_193);
    let tx = decoded(&wire);
    assert_eq!(tx.format, TxFormat::V2);
    assert!(tx.too_large());
    let note = tx.too_large_note(false).unwrap();
    assert!(
        note.contains("8,193 bytes") && note.contains("a v2 transaction holds at most 8,192"),
        "{note}"
    );
    // Nothing offers to make a v2 transaction a v1 one.
    assert!(!note.contains("v1"), "{note}");
    assert!(tx.too_large_note(true).unwrap().contains("Ask the site"));
    // The SDK reads it all the same: the limit is a validator's, which the
    // SDK names (`solana_message::v2::MAX_TRANSACTION_SIZE`) and leaves to
    // validators, so the builder and the review hold transactions to it.
    assert!(wincode::deserialize_exact::<VersionedTransaction>(&wire).is_ok());
    assert_eq!(solana_message::v2::MAX_TRANSACTION_SIZE, 8_192);
}

#[test]
fn a_v2_message_is_not_signed_as_a_site_s_message() {
    const ORIGIN: &str = "https://example.org";
    let payer = ml_dsa(1);
    let built = two_signers(payer.pubkey(), ed25519(2).pubkey(), &directory(&[&payer]));
    for bytes in [
        &built.message[..],
        &built.wire[..],
        // With anything after it, too.
        &[&built.message[..], &[1, 2, 3]].concat(),
    ] {
        assert_eq!(
            check_message(bytes, ORIGIN),
            Err(SiteMessageError::Transaction)
        );
    }
    // A text that happens to start with the byte is not one.
    assert!(!built.message.is_ascii());
}

#[test]
fn a_v2_wire_that_is_cut_or_names_an_unknown_scheme_does_not_read() {
    let payer = ml_dsa(1);
    let wire = two_signers(payer.pubkey(), ed25519(2).pubkey(), &directory(&[&payer])).wire;
    let message_len = parse_wire(&wire).unwrap().message.len();
    assert!(parse_wire(&wire[..wire.len() - 1]).is_err());
    assert!(parse_wire(&wire[..message_len]).is_err());
    assert!(parse_wire(&[&wire[..], &[0]].concat()).is_err());
    let mut unknown = wire.clone();
    unknown[message_len] = 0x7f;
    let refused = parse_wire(&unknown).unwrap_err();
    assert!(refused.to_string().contains("scheme"), "{refused}");
    // The Ed25519 entry's scheme byte changed for ML-DSA-44's: too short.
    let mut other = wire.clone();
    other[message_len + 3_734] = 0x01;
    assert!(parse_wire(&other).is_err());
    assert!(decode_transaction(&unknown, &LookupTables::new()).is_err());
}

/// A transfer out of `authority`'s programmatic signer, relayed and paid
/// for by the typed signer `hot`: a v2 transaction that carries an
/// authorization.
fn relayed_by_typed(hot: &MlDsa44Signer, authority: &KeypairSigner) -> Vec<u8> {
    use crate::wallets::programmatic::{programmatic_signer_address, SignerNonce};
    let address = programmatic_signer_address(&authority.pubkey());
    let built = compile_typed(
        hot.pubkey(),
        vec![transfer(address, pk(2), 5)],
        &directory(&[hot]),
    );
    assert_eq!(built.wire[0], 0x82);
    crate::wallets::relay::wrap_for_programmatic(
        &decode_v1_like_transaction(&built.wire).unwrap(),
        &[authority.pubkey()],
        SignerNonce {
            account: pk(9),
            authority: address,
            value: blockhash(3),
        },
        hot.pubkey(),
        blockhash(1),
    )
    .unwrap()
}

#[test]
fn a_press_of_sign_signs_a_v2_transaction_with_each_key_s_own_scheme() {
    use crate::review::{keys_asked_for, sign_locally, signing_status, SignerState};
    let payer = ml_dsa(1);
    let other = ed25519(2);
    let wire = two_signers(payer.pubkey(), other.pubkey(), &directory(&[&payer])).wire;
    assert_eq!(
        keys_asked_for(&wire).unwrap(),
        vec![payer.pubkey(), other.pubkey()]
    );
    let status = signing_status(&decoded(&wire), &[payer.pubkey()]);
    assert_eq!(
        status
            .lines
            .iter()
            .map(|line| line.state)
            .collect::<Vec<_>>(),
        vec![SignerState::Local, SignerState::Missing]
    );

    let first = sign_locally(&wire, &[&payer as &dyn WalletSigner]).unwrap();
    assert_eq!((first.authorizations, first.signatures), (0, 1));
    assert!(!all_valid(&first.wire));
    // Nothing more for this key.
    assert!(sign_locally(&first.wire, &[&payer as &dyn WalletSigner]).is_err());
    let both = sign_locally(&first.wire, &[&other as &dyn WalletSigner]).unwrap();
    assert_eq!((both.authorizations, both.signatures), (0, 1));
    assert!(all_valid(&both.wire));
    assert!(signing_status(&decoded(&both.wire), &[]).complete());

    // Both keys at one press.
    let at_once = sign_locally(&wire, &[&payer as &dyn WalletSigner, &other]).unwrap();
    assert_eq!(at_once.signatures, 2);
    assert!(all_valid(&at_once.wire));
}

#[test]
fn a_v2_transaction_s_authorization_is_signed_before_its_typed_fee_payer_signs() {
    use crate::review::{keys_asked_for, sign_locally, signing_status};
    use crate::wallets::relay::{authority_slots, fit_compute_units};
    let hot = ml_dsa(1);
    let authority = ed25519(2);
    let wire = relayed_by_typed(&hot, &authority);
    let tx = decoded(&wire);
    assert_eq!(tx.format, TxFormat::V2);
    // Only the typed signer signs the transaction now, and its entry is in.
    assert_eq!(
        tx.signers
            .iter()
            .map(|slot| slot.pubkey)
            .collect::<Vec<_>>(),
        vec![hot.pubkey()]
    );
    assert_eq!(tx.signer_schemes(), vec![SignatureScheme::MlDsa44]);
    assert_eq!(authority_slots(&tx).len(), 1);
    assert_eq!(
        keys_asked_for(&wire).unwrap(),
        vec![hot.pubkey(), authority.pubkey()]
    );
    let local = [hot.pubkey(), authority.pubkey()];
    assert_eq!(signing_status(&tx, &local).total(), 2);

    // The first press signs the Ed25519 authorization, into the `Execute`'s
    // data, and stops: the message changed, and the wire is still v2.
    let signers: [&dyn WalletSigner; 2] = [&hot, &authority];
    let first = sign_locally(&wire, &signers).unwrap();
    assert_eq!((first.authorizations, first.signatures), (1, 0));
    assert!(first.transaction_next);
    let tx = decoded(&first.wire);
    assert_eq!(tx.format, TxFormat::V2);
    assert!(authority_slots(&tx).iter().all(|slot| slot.signed));
    assert_eq!(tx.typed_signers(), decoded(&wire).typed_signers());
    assert!(!tx.signers[0].filled);

    // Fitted to a simulation, as Sign does between the two presses.
    let fitted = fit_compute_units(&first.wire, 90_000).unwrap();
    assert_eq!(decoded(&fitted).format, TxFormat::V2);
    assert!(authority_slots(&decoded(&fitted))
        .iter()
        .all(|slot| slot.signed));

    // The second signs the transaction, with the ML-DSA-44 key.
    let second = sign_locally(&fitted, &signers).unwrap();
    assert_eq!((second.authorizations, second.signatures), (0, 1));
    assert!(all_valid(&second.wire));
    assert!(signing_status(&decoded(&second.wire), &local).complete());

    // A typed signer that signed too early is voided by the authorization,
    // as an Ed25519 one is.
    let early = apply_local_signatures(&wire, &[&hot as &dyn WalletSigner]).unwrap();
    assert!(decoded(&early).signers[0].valid);
    let after = sign_locally(&early, &[&authority as &dyn WalletSigner]).unwrap();
    assert_eq!((after.authorizations, after.dropped), (1, 1));
    assert!(!decoded(&after.wire).signers[0].filled);
    assert_eq!(decoded(&after.wire).format, TxFormat::V2);

    // An ML-DSA-44 key cannot be the authority of an `Execute`: it makes no
    // Ed25519 signature, and a press with it alone signs nothing there.
    let only_hot = sign_locally(&wire, &[&hot as &dyn WalletSigner]);
    assert!(only_hot.is_err(), "{only_hot:?}");
}
