//! v2 transactions (SIMD-0759) as the SDK makes and reads them, held to the
//! bytes Airlock pinned before it used the SDK's: transactions written out
//! by hand from the proposal's text, the wire of an Ed25519 transaction
//! pinned by its hash, a transaction made by OpenSSL and Python, and
//! signatures checked by a second ML-DSA-44 implementation (`solana-ml-dsa`,
//! the Vector verifier program's) and a third (fips204, Airlock's signer).
//!
//! What the SDK does differently from Airlock's earlier crate is tested
//! here too, and said where it is.

use fips204::ml_dsa_44;
use fips204::traits::{KeyGen, SerDes, Signer as _, Verifier as _};
use sha2::{Digest, Sha256};
use solana_hash::Hash;
use solana_instruction::{AccountMeta, Instruction};
use solana_keypair::Keypair;
use solana_message::compiled_instruction::CompiledInstruction;
use solana_message::v1::{self, TransactionConfig};
use solana_message::{MessageHeader, VersionedMessage};
use solana_ml_dsa_keypair::MlDsa44Keypair;
use solana_pubkey::Pubkey;
use solana_signer::Signer;
use solana_transaction::versioned::VersionedTransaction;
use solana_typed_signature::{
    derive_address, find_address, SignatureScheme, TypedSignature, TypedSignatures, TypedSigner,
};

use crate::keys::signer::{MlDsa44Signer, WalletSigner};
use crate::typed_tx::read_v2;

// ---------------------------------------------------------------------------
// Helpers, none of which use the code under test.

const ED25519_ENTRY: usize = 65;
const ML_DSA_44_ENTRY: usize = 3734;

fn sha256(parts: &[&[u8]]) -> [u8; 32] {
    Sha256::digest(parts.concat()).into()
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|byte| format!("{byte:02x}")).collect()
}

/// The typed signer address as the proposal writes it out:
/// `sha256("typed-signer" || scheme || sha256(public_key) || bump ||
/// system_program::ID || "ProgramDerivedAddress")`, and `None` when that is a
/// point of the curve.
fn independent_address(scheme: u8, public_key: &[u8], bump: u8) -> Option<Pubkey> {
    let address = Pubkey::new_from_array(sha256(&[
        b"typed-signer",
        &[scheme],
        &sha256(&[public_key]),
        &[bump],
        &[0u8; 32], // the System Program's address is 32 zero bytes
        b"ProgramDerivedAddress",
    ]));
    (!address.is_on_curve()).then_some(address)
}

/// ML-DSA.Verify with the signer's address as the context, by
/// `solana-ml-dsa`: the verifier the Vector ML-DSA-44 program links, which
/// shares no code with RustCrypto's ml-dsa (the SDK's) or fips204 (Airlock's
/// signer). The address is the one the public key and bump on the wire give,
/// worked out here by hand.
fn independent_ml_dsa_verify(
    bump: u8,
    public_key: &[u8],
    message: &[u8],
    signature: &[u8],
) -> bool {
    use solana_ml_dsa::ml_dsa_44::{Signature, VerifyingKey};
    let Some(address) = independent_address(1, public_key, bump) else {
        return false;
    };
    let key = VerifyingKey::<false>::from_bytes(public_key.try_into().unwrap());
    let signature = Signature::from_bytes(signature.try_into().unwrap());
    key.verify_with_context(message, address.as_ref(), &signature)
        .is_ok()
}

/// A v2 message written out field by field, as SIMD-0385 lays a message out
/// and SIMD-0759 prefixes it: the golden message's configuration, a priority
/// fee, a compute unit limit and a heap size.
fn hand_message(
    header: [u8; 3],
    addresses: &[[u8; 32]],
    instruction: (u8, Vec<u8>, Vec<u8>),
) -> Vec<u8> {
    let mut out = vec![0x82]; // VersionByte: 130
    out.extend_from_slice(&header); // LegacyHeader
    out.extend_from_slice(&0b1_0111u32.to_le_bytes()); // TransactionConfigMask
    out.extend_from_slice(&BLOCKHASH); // LifetimeSpecifier
    out.push(1); // NumInstructions
    out.push(addresses.len() as u8); // NumAddresses
    for address in addresses {
        out.extend_from_slice(address); // Addresses
    }
    out.extend_from_slice(&0x0102_0304_0506_0708u64.to_le_bytes()); // ConfigValues
    out.extend_from_slice(&0x0A0B_0C0Du32.to_le_bytes());
    out.extend_from_slice(&(64u32 * 1024).to_le_bytes());
    let (program, accounts, data) = instruction;
    out.push(program); // InstructionHeaders
    out.push(accounts.len() as u8);
    out.extend_from_slice(&(data.len() as u16).to_le_bytes());
    out.extend_from_slice(&accounts); // InstructionPayloads
    out.extend_from_slice(&data);
    out
}

fn ed25519(seed: u8) -> Keypair {
    Keypair::new_from_array([seed; 32])
}

/// The SDK's ML-DSA-44 key of the seed `[seed; 32]`, by the derivation the
/// proposal recommends, as Airlock's earlier crate made it.
fn ml_dsa(seed: u8) -> MlDsa44Keypair {
    MlDsa44Keypair::from_seed(&[seed; 32])
}

const BLOCKHASH: [u8; 32] = [0xAB; 32];
const DESTINATION: [u8; 32] = [0xD0; 32];
const PROGRAM: [u8; 32] = [0xB0; 32];
const DATA: [u8; 5] = [0xDE, 0xAD, 0xBE, 0xEF, 0x01];

/// The message every golden test signs, compiled by the SDK, and the same
/// message written out by hand.
///
/// `payer` pays and is a writable signer, `second` (if any) is a readonly
/// signer, then a writable destination and the program: one address in each
/// of the four groups, so their order is not a matter of sorting.
fn golden_message(payer: Pubkey, second: Option<Pubkey>) -> (VersionedMessage, Vec<u8>) {
    let mut accounts = vec![
        AccountMeta::new(payer, true),
        AccountMeta::new(Pubkey::new_from_array(DESTINATION), false),
    ];
    if let Some(second) = second {
        accounts.push(AccountMeta::new_readonly(second, true));
    }
    let instruction = Instruction::new_with_bytes(Pubkey::new_from_array(PROGRAM), &DATA, accounts);
    let config = TransactionConfig::empty()
        .with_priority_fee(0x0102_0304_0506_0708)
        .with_compute_unit_limit(0x0A0B_0C0D)
        .with_heap_size(64 * 1024);
    let message = v1::Message::try_compile_with_config(
        &payer,
        &[instruction],
        Hash::new_from_array(BLOCKHASH),
        config,
    )
    .unwrap();

    let by_hand = match second {
        None => hand_message(
            [1, 0, 1],
            &[payer.to_bytes(), DESTINATION, PROGRAM],
            (2, vec![0, 1], DATA.to_vec()),
        ),
        Some(second) => hand_message(
            [2, 1, 1],
            &[payer.to_bytes(), second.to_bytes(), DESTINATION, PROGRAM],
            (3, vec![0, 2, 1], DATA.to_vec()),
        ),
    };
    (VersionedMessage::V2(message), by_hand)
}

/// A message with one signer, `payer`, and one instruction of `data_len`
/// bytes of data: 111 bytes and the data.
fn sized_message(payer: Pubkey, data_len: usize) -> VersionedMessage {
    VersionedMessage::V2(v1::Message::new(
        MessageHeader {
            num_required_signatures: 1,
            num_readonly_signed_accounts: 0,
            num_readonly_unsigned_accounts: 1,
        },
        TransactionConfig::empty(),
        Hash::new_from_array(BLOCKHASH),
        vec![payer, Pubkey::new_from_array(PROGRAM)],
        vec![CompiledInstruction {
            program_id_index: 1,
            accounts: vec![0],
            data: vec![0x5A; data_len],
        }],
    ))
}

fn serialize(transaction: &VersionedTransaction) -> Vec<u8> {
    wincode::serialize(transaction).unwrap()
}

fn deserialize(wire: &[u8]) -> Result<VersionedTransaction, wincode::ReadError> {
    wincode::deserialize_exact(wire)
}

fn verifies(transaction: &VersionedTransaction) -> bool {
    transaction.verify_and_hash_message().is_ok()
}

/// An ML-DSA-44 entry of these parts.
fn ml_dsa_entry(bump: u8, public_key: &[u8], signature: &[u8]) -> TypedSignatures {
    let mut entry = TypedSignatures::new();
    entry
        .push_parts(SignatureScheme::MlDsa44, bump, public_key, signature)
        .unwrap();
    entry
}

// ---------------------------------------------------------------------------
// Addresses

/// Same seeds, same hash and same canonical bump as the earlier crate: an
/// address Airlock gave a key before is the address the SDK gives it.
#[test]
fn the_sdk_s_address_is_the_hash_the_proposal_writes_out() {
    for seed in [1u8, 2, 3] {
        let key = ml_dsa(seed);
        let public_key = key.public_key();
        let mut canonical = None;
        for bump in (0..=255u8).rev() {
            let derived = derive_address(SignatureScheme::MlDsa44, bump, public_key);
            let expected = independent_address(0x01, public_key, bump);
            assert_eq!(derived, expected, "bump {bump}");
            if let Some(expected) = expected {
                canonical.get_or_insert((expected, bump));
            }
        }
        // The canonical bump is the largest that is off the curve.
        let canonical = canonical.unwrap();
        assert_eq!(
            find_address(SignatureScheme::MlDsa44, public_key),
            Some(canonical)
        );
        assert_eq!((key.address(), key.bump()), canonical);
        // Airlock's fips204 signer of the same seed is at the same place.
        let ours = MlDsa44Signer::from_seed(&[seed; 32]).unwrap();
        assert_eq!((ours.pubkey(), ours.bump()), canonical);
    }
    // Ed25519 has none, and a key of the wrong length has none.
    assert_eq!(find_address(SignatureScheme::Ed25519, &[]), None);
    assert_eq!(
        derive_address(SignatureScheme::MlDsa44, 255, &[0; 32]),
        None
    );
}

// ---------------------------------------------------------------------------
// Golden transactions

#[test]
fn golden_one_ed25519_signer() {
    let payer = ed25519(1);
    let (message, by_hand) = golden_message(payer.pubkey(), None);
    assert_eq!(by_hand.len(), 165);
    assert_eq!(message.serialize(), by_hand);

    let transaction = VersionedTransaction::try_new_typed(message, &[&payer]).unwrap();
    // Ed25519 signatures are deterministic, so the whole wire is known.
    let mut expected = by_hand.clone();
    expected.push(0x00); // scheme
    expected.extend_from_slice(payer.sign_message(&by_hand).as_ref()); // signature
    let wire = serialize(&transaction);
    assert_eq!(wire, expected);
    assert_eq!(wire.len(), 165 + ED25519_ENTRY);
    assert!(verifies(&transaction));
    assert!(transaction.is_signed());
    assert_eq!(deserialize(&wire).unwrap(), transaction);

    // Pinned by the earlier crate, so that a change to any byte of the
    // format is noticed: the SDK writes the same bytes.
    assert_eq!(
        hex(&sha256(&[&wire])),
        "0366c5d0d49cd6def503a1a2b74ae7672229ac82326ab9f957800a6d7508b180"
    );
}

#[test]
fn golden_one_ml_dsa_44_fee_payer() {
    let payer = ml_dsa(1);
    let (message, by_hand) = golden_message(payer.address(), None);
    assert_eq!(message.serialize(), by_hand);

    let transaction = VersionedTransaction::try_new_typed(message, &[&payer]).unwrap();
    let wire = serialize(&transaction);
    assert_eq!(wire.len(), 165 + ML_DSA_44_ENTRY);

    // ML-DSA signing is randomized: the signature is taken from the wire and
    // must verify, by two other implementations, over the hand-made message.
    let signature = &wire[wire.len() - 2420..];
    assert!(independent_ml_dsa_verify(
        payer.bump(),
        payer.public_key(),
        &by_hand,
        signature
    ));
    let fips204_key = ml_dsa_44::PublicKey::try_from_bytes(*payer.public_key()).unwrap();
    assert!(fips204_key.verify(
        &by_hand,
        signature.try_into().unwrap(),
        payer.address().as_ref()
    ));

    let mut expected = by_hand.clone();
    expected.push(0x01); // scheme
    expected.push(payer.bump()); // bump
    expected.extend_from_slice(payer.public_key()); // public_key
    expected.extend_from_slice(signature); // signature
    assert_eq!(wire, expected);
    assert!(verifies(&transaction));
    assert_eq!(deserialize(&wire).unwrap(), transaction);
}

#[test]
fn golden_ml_dsa_44_fee_payer_and_ed25519_second_signer() {
    let payer = ml_dsa(1);
    let second = ed25519(2);
    let (message, by_hand) = golden_message(payer.address(), Some(second.pubkey()));
    assert_eq!(by_hand.len(), 198);
    assert_eq!(message.serialize(), by_hand);

    // The signers are given out of order: entries follow the addresses.
    let transaction = VersionedTransaction::try_new_typed(message, &[&second, &payer]).unwrap();
    let wire = serialize(&transaction);
    assert_eq!(wire.len(), 198 + ML_DSA_44_ENTRY + ED25519_ENTRY);

    let signature = &wire[198 + 1314..198 + 3734];
    assert!(independent_ml_dsa_verify(
        payer.bump(),
        payer.public_key(),
        &by_hand,
        signature
    ));

    let mut expected = by_hand.clone();
    expected.push(0x01);
    expected.push(payer.bump());
    expected.extend_from_slice(payer.public_key());
    expected.extend_from_slice(signature);
    expected.push(0x00);
    expected.extend_from_slice(second.sign_message(&by_hand).as_ref());
    assert_eq!(wire, expected);
    assert!(verifies(&transaction));
    assert_eq!(deserialize(&wire).unwrap(), transaction);
}

#[test]
fn golden_ed25519_fee_payer_and_ml_dsa_44_second_signer() {
    let payer = ed25519(1);
    let second = ml_dsa(2);
    let (message, by_hand) = golden_message(payer.pubkey(), Some(second.address()));
    assert_eq!(message.serialize(), by_hand);

    let transaction = VersionedTransaction::try_new_typed(message, &[&second, &payer]).unwrap();
    let wire = serialize(&transaction);
    assert_eq!(wire.len(), 198 + ED25519_ENTRY + ML_DSA_44_ENTRY);

    let signature = &wire[wire.len() - 2420..];
    assert!(independent_ml_dsa_verify(
        second.bump(),
        second.public_key(),
        &by_hand,
        signature
    ));

    let mut expected = by_hand.clone();
    expected.push(0x00);
    expected.extend_from_slice(payer.sign_message(&by_hand).as_ref());
    expected.push(0x01);
    expected.push(second.bump());
    expected.extend_from_slice(second.public_key());
    expected.extend_from_slice(signature);
    assert_eq!(wire, expected);
    assert!(verifies(&transaction));
    assert_eq!(deserialize(&wire).unwrap(), transaction);
}

/// A transaction made outside the SDK and Airlock: the key and the signature
/// are OpenSSL's, and the address and every byte around them were written by
/// `tests/fixtures/v2/make-openssl-golden.py`. A fourth implementation of
/// ML-DSA-44, and another hand at the format.
#[test]
fn golden_transaction_made_by_openssl_and_python() {
    let wire = include_bytes!("../tests/fixtures/v2/openssl-ml-dsa-44.bin");
    assert_eq!(wire.len(), 165 + ML_DSA_44_ENTRY);

    // The fee payer is the key of the seed 00 01 .. 1f, by the proposal's
    // derivation, at its canonical bump: the SDK's own test vector.
    let seed: [u8; 32] = core::array::from_fn(|i| i as u8);
    let payer = MlDsa44Keypair::from_seed(&seed);
    assert_eq!(
        payer.address().to_string(),
        "ANs5WiVVQwFjf89gEkMyDbSHCfKm2UznpRjMCkhfaRGz"
    );
    let (message, by_hand) = golden_message(payer.address(), None);
    assert_eq!(wire[..165], by_hand);
    assert_eq!(wire[165], 0x01);
    assert_eq!(wire[166], payer.bump());
    assert_eq!(wire[167..167 + 1312], payer.public_key()[..]);

    let transaction = deserialize(wire).unwrap();
    assert_eq!(transaction.message, message);
    assert!(transaction.sanitize().is_ok());
    assert!(verifies(&transaction));
    assert_eq!(serialize(&transaction), wire);
    assert_eq!(
        transaction.message.static_account_keys()[0],
        payer.address()
    );

    // Airlock's reader lays it out where the bytes are.
    let read = read_v2(wire).unwrap();
    assert_eq!(read.message, by_hand);
    let entry = &read.entries[0];
    assert_eq!((entry.bump.start, entry.public_key.start), (166, 167));
    assert!(independent_ml_dsa_verify(
        wire[entry.bump.start],
        &wire[entry.public_key.clone()],
        &by_hand,
        &wire[entry.signature.clone()]
    ));
    let decoded = crate::tx::decode::decode_transaction(wire, &Default::default()).unwrap();
    assert!(decoded.fully_signed());

    // The same bytes with Airlock's own signature in place of OpenSSL's.
    let ours = MlDsa44Signer::from_seed(&seed).unwrap();
    let mut unsigned = VersionedTransaction::new_unsigned(message);
    unsigned.signatures = TypedSignatures::new();
    WalletSigner::description(&ours).push_unsigned(&mut unsigned.signatures);
    let unsigned_wire = serialize(&unsigned);
    assert_eq!(unsigned_wire[..167 + 1312], wire[..167 + 1312]);
    let signed = crate::tx::signatures::apply_local_signatures(
        &unsigned_wire,
        &[&ours as &dyn WalletSigner],
    )
    .unwrap();
    assert!(verifies(&deserialize(&signed).unwrap()));
    assert_eq!(deserialize(&signed).unwrap().txid(), transaction.txid());

    // OpenSSL's signature is over the message as it is: one bit off fails.
    let mut changed = wire.to_vec();
    changed[100] ^= 1;
    assert!(!verifies(&deserialize(&changed).unwrap()));
}

// ---------------------------------------------------------------------------
// What is signed and verified

/// What Airlock's fips204 signer makes, the SDK takes, and a second
/// implementation too; one bit off, and neither does.
#[test]
fn airlock_s_ml_dsa_signatures_verify_by_the_sdk_and_by_another_implementation() {
    for seed in [1u8, 2, 3] {
        let key = MlDsa44Signer::from_seed(&[seed; 32]).unwrap();
        let (message, by_hand) = golden_message(key.pubkey(), None);
        let mut signatures = TypedSignatures::new();
        WalletSigner::try_sign_typed(&key, &by_hand, &mut signatures).unwrap();
        let entry = signatures.first().unwrap();
        assert!(independent_ml_dsa_verify(
            key.bump(),
            key.public_key(),
            &by_hand,
            entry.signature()
        ));
        assert!(entry.verify(&key.pubkey(), &by_hand));
        let transaction = VersionedTransaction {
            signatures: signatures.clone(),
            message,
        };
        assert!(verifies(&transaction));
        // And it signs as any of the SDK's typed signers does.
        let by_sdk =
            VersionedTransaction::try_new_typed(transaction.message.clone(), &[&key]).unwrap();
        assert!(verifies(&by_sdk));

        for index in [0, 31, 1000, 2419] {
            let mut signature = entry.signature().to_vec();
            signature[index] ^= 0x10;
            assert!(!independent_ml_dsa_verify(
                key.bump(),
                key.public_key(),
                &by_hand,
                &signature
            ));
            let bad = ml_dsa_entry(key.bump(), key.public_key(), &signature);
            assert!(!bad.first().unwrap().verify(&key.pubkey(), &by_hand));
        }
    }
}

/// ML-DSA-44 in the SDK is pure ML-DSA.Sign over the message itself, with
/// the 32 bytes of the signer's address as the context string: an empty
/// context, another's address, or a pre-hash does not verify.
#[test]
fn ml_dsa_verification_is_pure_with_the_address_as_the_context() {
    let key = ml_dsa(1);
    let (_, message) = golden_message(key.address(), None);
    let xi = sha256(&[b"solana-ml-dsa-44-key-derive-v1", &[1; 32]]);
    let (_, private_key) = ml_dsa_44::KG::keygen_from_seed(&xi);
    let verifies = |signature: [u8; 2420]| {
        ml_dsa_entry(key.bump(), key.public_key(), &signature)
            .first()
            .unwrap()
            .verify(&key.address(), &message)
    };
    let address = key.address();
    let context: &[u8] = address.as_ref();
    assert!(verifies(private_key.try_sign(&message, context).unwrap()));
    assert!(!verifies(private_key.try_sign(&message, &[]).unwrap()));
    assert!(!verifies(
        private_key.try_sign(&message, b"solana").unwrap()
    ));
    let other = ml_dsa(2).address();
    assert!(!verifies(
        private_key.try_sign(&message, other.as_ref()).unwrap()
    ));
    let pre_hashed = private_key
        .try_hash_sign(&sha256(&[&message]), context, &fips204::pre_hash::SHA2_256)
        .unwrap();
    assert!(!verifies(pre_hashed));
    assert!(!verifies(
        private_key.try_sign(&sha256(&[&message]), context).unwrap()
    ));
}

/// A bump other than the canonical one that is off the curve verifies, for
/// the address it gives: the SDK's verifier, like the earlier crate's, takes
/// any. A bump on the curve gives no address.
#[test]
fn a_valid_bump_that_is_not_canonical_verifies() {
    let key = MlDsa44Signer::from_seed(&[1; 32]).unwrap();
    let canonical = key.bump();
    let public_key = *key.public_key();
    let other_bump = (0..canonical)
        .rev()
        .find(|bump| independent_address(1, &public_key, *bump).is_some())
        .unwrap();
    let on_curve_bump = (0..=255u8)
        .find(|bump| independent_address(1, &public_key, *bump).is_none())
        .unwrap();
    assert_eq!(
        derive_address(SignatureScheme::MlDsa44, on_curve_bump, &public_key),
        None
    );

    let moved = key.with_bump(other_bump).unwrap();
    let (message, _) = golden_message(moved.pubkey(), None);
    let transaction = VersionedTransaction::try_new_typed(message, &[&moved]).unwrap();
    assert!(verifies(&transaction));
    assert_eq!(transaction.signatures.first().unwrap().bump(), other_bump);

    // Each address takes its own bump only.
    let (_, message) = golden_message(moved.pubkey(), None);
    let signature = moved.sign(&message).unwrap();
    let at_canonical = ml_dsa_entry(canonical, &public_key, &signature);
    assert!(!at_canonical
        .first()
        .unwrap()
        .verify(&moved.pubkey(), &message));
}

/// A signature over the v1 message of the same body is no v2 signature: the
/// version byte is signed.
#[test]
fn the_version_byte_is_signed() {
    let payer = ed25519(1);
    let (message, by_hand) = golden_message(payer.pubkey(), None);
    let VersionedMessage::V2(body) = message.clone() else {
        unreachable!()
    };
    let v1 = VersionedTransaction::try_new(VersionedMessage::V1(body), &[&payer]).unwrap();
    let relabelled = VersionedTransaction {
        signatures: v1.signatures.clone(),
        message,
    };
    assert!(!verifies(&relabelled));
    assert_eq!(serialize(&v1)[1..by_hand.len()], by_hand[1..]);
}

// ---------------------------------------------------------------------------
// What a reader refuses, and what the SDK no longer does

#[test]
fn unknown_schemes_short_entries_and_trailing_bytes_are_refused() {
    let payer = ml_dsa(1);
    let second = ed25519(2);
    let (message, by_hand) = golden_message(payer.address(), Some(second.pubkey()));
    let wire =
        serialize(&VersionedTransaction::try_new_typed(message, &[&payer, &second]).unwrap());

    let mut unknown = wire.clone();
    unknown[by_hand.len()] = 0x02;
    assert!(deserialize(&unknown).is_err());
    assert!(deserialize(&wire[..wire.len() - 1]).is_err());
    let mut longer = wire.clone();
    longer.push(0);
    assert!(deserialize(&longer).is_err());
    assert!(read_v2(&longer).is_err());
    // A configuration mask v1 does not know is refused by v1's reader.
    let mut mask = wire.clone();
    mask[4] |= 0b10_0000;
    assert!(deserialize(&mask).is_err());
}

/// The earlier crate refused a v2 transaction longer than 8,192 bytes when it
/// read one. The SDK reads it and leaves the limit to validators
/// (`solana_message::v2::MAX_TRANSACTION_SIZE` says so), so Airlock holds
/// transactions to it itself: the builder refuses to make one
/// (`BuildError::TooLargeV2`) and the review says one is too large
/// (`DecodedTx::too_large`).
#[test]
fn the_sdk_reads_a_transaction_longer_than_8192_bytes() {
    let payer = ed25519(1);
    let exact = VersionedTransaction::try_new_typed(
        sized_message(payer.pubkey(), 8192 - 111 - 65),
        &[&payer],
    )
    .unwrap();
    assert_eq!(serialize(&exact).len(), 8192);
    let over = VersionedTransaction::try_new_typed(
        sized_message(payer.pubkey(), 8192 - 111 - 65 + 1),
        &[&payer],
    )
    .unwrap();
    let wire = serialize(&over);
    assert_eq!(wire.len(), 8193);
    assert!(over.sanitize().is_ok());
    assert!(verifies(&deserialize(&wire).unwrap()));
    let decoded = crate::tx::decode::decode_transaction(&wire, &Default::default()).unwrap();
    assert!(decoded.too_large());

    // ML-DSA-44: the fee payer's entry leaves 4,458 bytes for the message.
    let payer = ml_dsa(1);
    let exact =
        VersionedTransaction::try_new_typed(sized_message(payer.address(), 4458 - 111), &[&payer])
            .unwrap();
    assert_eq!(serialize(&exact).len(), 8192);
    // Two ML-DSA-44 signers fit, with 724 bytes of message; three do not.
    let entries = |count: usize| count * SignatureScheme::MlDsa44.prefixed_len();
    assert_eq!(solana_message::v2::MAX_TRANSACTION_SIZE - entries(2), 724);
    assert!(entries(3) > solana_message::v2::MAX_TRANSACTION_SIZE);
}

/// The number of entries is the number of required signatures, and every
/// signer is a static address: the SDK sanitizes both as the earlier crate
/// did.
#[test]
fn entries_follow_the_required_signatures() {
    let payer = ed25519(1);
    let (message, _) = golden_message(payer.pubkey(), None);
    let mut transaction = VersionedTransaction::try_new_typed(message, &[&payer]).unwrap();
    transaction.signatures.push_ed25519(&Default::default());
    assert_eq!(format!("{:?}", transaction.sanitize()), "Err(InvalidValue)");
    transaction.signatures.truncate(0);
    assert_eq!(
        format!("{:?}", transaction.sanitize()),
        "Err(IndexOutOfBounds)"
    );
}

/// The earlier crate held an entry whose signature bytes are all zero as not
/// signed, of any scheme. The SDK's `is_signed` asks that of Ed25519 entries
/// alone: an ML-DSA-44 entry of zeros, as Airlock lays one out before its key
/// signs, counts as signed there. Airlock reads its slots instead (`filled`
/// and `valid`), and the SDK's verifier refuses such an entry.
#[test]
fn the_sdk_s_is_signed_counts_an_unsigned_ml_dsa_entry() {
    let payer = ml_dsa(1);
    let (message, _) = golden_message(payer.address(), None);
    let mut signatures = TypedSignatures::new();
    signatures
        .push_parts(
            SignatureScheme::MlDsa44,
            payer.bump(),
            payer.public_key(),
            &[0; 2420],
        )
        .unwrap();
    let unsigned = VersionedTransaction {
        signatures,
        message,
    };
    assert!(unsigned.is_signed());
    assert!(!verifies(&unsigned));
    let decoded =
        crate::tx::decode::decode_transaction(&serialize(&unsigned), &Default::default()).unwrap();
    assert!(!decoded.signers[0].filled && !decoded.signers[0].valid);
}

/// A transaction's id: the earlier crate's guess was `sha256(message)`; the
/// SDK's is BLAKE3 of `"solana-tx-message-v1" || message`, its message hash,
/// the same for v2 as for every other version. Airlock names a v2
/// transaction by the SDK's.
#[test]
fn the_id_is_the_sdk_s_message_hash() {
    let payer = ml_dsa(1);
    let (message, by_hand) = golden_message(payer.address(), None);
    let transaction = VersionedTransaction::try_new_typed(message, &[&payer]).unwrap();
    assert_eq!(
        transaction.txid(),
        VersionedMessage::txid_raw_message(&by_hand)
    );
    assert_eq!(
        crate::ids::TxId::of_v2_message(&by_hand).message_hash(),
        Some(transaction.txid())
    );
    assert_ne!(transaction.txid().to_bytes(), sha256(&[&by_hand]));
    // Signed again, by a hedged signer: another wire, the same id.
    let again =
        VersionedTransaction::try_new_typed(transaction.message.clone(), &[&payer]).unwrap();
    assert_ne!(again, transaction);
    assert_eq!(again.txid(), transaction.txid());
    // Where an index keyed by signatures keeps it.
    let key = transaction.index_key().unwrap();
    assert_eq!(
        solana_transaction::txid::from_index_key(&key),
        Some(transaction.txid())
    );
}

/// What Airlock lays out before anyone signs is what the SDK makes once
/// everyone has: signing fills each entry in place.
#[test]
fn an_unsigned_wire_has_its_final_length() {
    let payer = MlDsa44Signer::from_seed(&[1; 32]).unwrap();
    let second = ed25519(2);
    let (message, _) = golden_message(payer.pubkey(), Some(second.pubkey()));
    let mut signers = crate::keys::typed::TypedSigners::new();
    signers.insert(WalletSigner::description(&payer)).unwrap();
    let VersionedMessage::V2(body) = message.clone() else {
        unreachable!()
    };
    let (unsigned, _) = crate::tx::builder::unsigned_wire(body, &signers);
    let signed = VersionedTransaction::try_new_typed(
        message,
        &[&payer as &dyn TypedSigner, &second as &dyn TypedSigner],
    )
    .unwrap();
    assert_eq!(unsigned.len(), serialize(&signed).len());
    let read = deserialize(&unsigned).unwrap();
    let entry: TypedSignature = read.signatures.first().unwrap();
    assert_eq!(
        (entry.scheme(), entry.bump(), entry.public_key()),
        (
            SignatureScheme::MlDsa44,
            payer.bump(),
            &payer.public_key()[..]
        )
    );
}
