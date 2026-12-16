//! Nothing runs SIMD-0759 yet, so these tests are the only check of this
//! crate. They assemble transactions by hand, byte by byte from the
//! proposal's text, and compare; they verify ML-DSA signatures with a
//! second implementation; and they try what a validator must refuse.

use curve25519_dalek::edwards::CompressedEdwardsY;
use fips204::ml_dsa_44;
use fips204::traits::{KeyGen, SerDes, Signer as _};
use sha2::{Digest, Sha256};
use solana_address::Address;
use solana_hash::Hash;
use solana_instruction::{AccountMeta, Instruction};
use solana_keypair::Keypair;
use solana_message::compiled_instruction::CompiledInstruction;
use solana_message::{v1, MessageHeader, VersionedMessage};
use solana_sanitize::SanitizeError;
use solana_sdk_ids::system_program;
use solana_signature::Signature;
use solana_signer::{Signer, SignerError};
use solana_transaction::versioned::VersionedTransaction;

use crate::v2::{Message, MessageError, TransactionConfig, MAX_TRANSACTION_SIZE, V2_PREFIX};
use crate::*;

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

fn on_curve(bytes: &[u8; 32]) -> bool {
    CompressedEdwardsY(*bytes).decompress().is_some()
}

/// The typed signer address as the proposal writes it out:
/// `sha256("typed-signer" || scheme || sha256(public_key) || bump ||
/// system_program::ID || "ProgramDerivedAddress")`, and `None` when that is a
/// point of the curve.
fn independent_address(scheme: u8, public_key: &[u8], bump: u8) -> Option<[u8; 32]> {
    let address = sha256(&[
        b"typed-signer",
        &[scheme],
        &sha256(&[public_key]),
        &[bump],
        &[0u8; 32], // the System Program's address is 32 zero bytes
        b"ProgramDerivedAddress",
    ]);
    (!on_curve(&address)).then_some(address)
}

/// ML-DSA.Verify with an empty context, by `solana-ml-dsa`: the verifier the
/// Vector ML-DSA-44 program links, which shares no code with `fips204`.
fn independent_ml_dsa_verify(public_key: &[u8], message: &[u8], signature: &[u8]) -> bool {
    use solana_ml_dsa::ml_dsa_44::{Signature, VerifyingKey};
    let key = VerifyingKey::<false>::from_bytes(public_key.try_into().unwrap());
    let signature = Signature::from_bytes(signature.try_into().unwrap());
    key.verify(message, &signature).is_ok()
}

#[derive(Clone, Default)]
struct HandConfig {
    priority_fee: Option<u64>,
    compute_unit_limit: Option<u32>,
    loaded_accounts_data_size_limit: Option<u32>,
    heap_size: Option<u32>,
}

impl HandConfig {
    fn config(&self) -> TransactionConfig {
        let mut config = TransactionConfig::empty();
        config.priority_fee = self.priority_fee;
        config.compute_unit_limit = self.compute_unit_limit;
        config.loaded_accounts_data_size_limit = self.loaded_accounts_data_size_limit;
        config.heap_size = self.heap_size;
        config
    }
}

/// A v2 message written out field by field, as SIMD-0385 lays a message out
/// and SIMD-0759 prefixes it.
fn hand_message(
    header: [u8; 3],
    config: &HandConfig,
    blockhash: [u8; 32],
    addresses: &[[u8; 32]],
    instructions: &[(u8, Vec<u8>, Vec<u8>)],
) -> Vec<u8> {
    let mut out = vec![0x82]; // VersionByte: 130
    out.extend_from_slice(&header); // LegacyHeader
    let mut mask = 0u32; // TransactionConfigMask
    if config.priority_fee.is_some() {
        mask |= 0b11;
    }
    if config.compute_unit_limit.is_some() {
        mask |= 0b100;
    }
    if config.loaded_accounts_data_size_limit.is_some() {
        mask |= 0b1000;
    }
    if config.heap_size.is_some() {
        mask |= 0b1_0000;
    }
    out.extend_from_slice(&mask.to_le_bytes());
    out.extend_from_slice(&blockhash); // LifetimeSpecifier
    out.push(instructions.len() as u8); // NumInstructions
    out.push(addresses.len() as u8); // NumAddresses
    for address in addresses {
        out.extend_from_slice(address); // Addresses
    }
    if let Some(value) = config.priority_fee {
        out.extend_from_slice(&value.to_le_bytes()); // ConfigValues
    }
    if let Some(value) = config.compute_unit_limit {
        out.extend_from_slice(&value.to_le_bytes());
    }
    if let Some(value) = config.loaded_accounts_data_size_limit {
        out.extend_from_slice(&value.to_le_bytes());
    }
    if let Some(value) = config.heap_size {
        out.extend_from_slice(&value.to_le_bytes());
    }
    for (program, accounts, data) in instructions {
        out.push(*program); // InstructionHeaders
        out.push(accounts.len() as u8);
        out.extend_from_slice(&(data.len() as u16).to_le_bytes());
    }
    for (_, accounts, data) in instructions {
        out.extend_from_slice(accounts); // InstructionPayloads
        out.extend_from_slice(data);
    }
    out
}

fn ed25519(seed: u8) -> Keypair {
    Keypair::new_from_array([seed; 32])
}

fn ml_dsa(seed: u8) -> MlDsa44Keypair {
    MlDsa44Keypair::from_seed(&[seed; 32]).unwrap()
}

const BLOCKHASH: [u8; 32] = [0xAB; 32];
const DESTINATION: [u8; 32] = [0xD0; 32];
const PROGRAM: [u8; 32] = [0xB0; 32];
const DATA: [u8; 5] = [0xDE, 0xAD, 0xBE, 0xEF, 0x01];

fn golden_config() -> HandConfig {
    HandConfig {
        priority_fee: Some(0x0102_0304_0506_0708),
        compute_unit_limit: Some(0x0A0B_0C0D),
        loaded_accounts_data_size_limit: None,
        heap_size: Some(64 * 1024),
    }
}

/// The message every golden test signs, compiled as a caller would compile
/// it, and the same message written out by hand.
///
/// `payer` pays and is a writable signer, `second` (if any) is a readonly
/// signer, then a writable destination and the program: one address in each
/// of the four groups, so their order is not a matter of sorting.
fn golden_message(payer: Address, second: Option<Address>) -> (Message, Vec<u8>) {
    let mut accounts = vec![
        AccountMeta::new(payer, true),
        AccountMeta::new(Address::new_from_array(DESTINATION), false),
    ];
    if let Some(second) = second {
        accounts.push(AccountMeta::new_readonly(second, true));
    }
    let instruction =
        Instruction::new_with_bytes(Address::new_from_array(PROGRAM), &DATA, accounts);
    let message = Message::try_compile_with_config(
        &payer,
        &[instruction],
        Hash::new_from_array(BLOCKHASH),
        golden_config().config(),
    )
    .unwrap();

    let by_hand = match second {
        None => hand_message(
            [1, 0, 1],
            &golden_config(),
            BLOCKHASH,
            &[payer.to_bytes(), DESTINATION, PROGRAM],
            &[(2, vec![0, 1], DATA.to_vec())],
        ),
        Some(second) => hand_message(
            [2, 1, 1],
            &golden_config(),
            BLOCKHASH,
            &[payer.to_bytes(), second.to_bytes(), DESTINATION, PROGRAM],
            &[(3, vec![0, 2, 1], DATA.to_vec())],
        ),
    };
    (message, by_hand)
}

/// A message with one signer, `payer`, and one instruction of `data_len`
/// bytes of data: 111 bytes and the data.
fn sized_message(payer: Address, data_len: usize) -> Message {
    Message::new(
        MessageHeader {
            num_required_signatures: 1,
            num_readonly_signed_accounts: 0,
            num_readonly_unsigned_accounts: 1,
        },
        TransactionConfig::empty(),
        Hash::new_from_array(BLOCKHASH),
        vec![payer, Address::new_from_array(PROGRAM)],
        vec![CompiledInstruction {
            program_id_index: 1,
            accounts: vec![0],
            data: vec![0x5A; data_len],
        }],
    )
}

fn ml_dsa_entry(signature: &TypedSignature) -> &MlDsa44Signature {
    match signature {
        TypedSignature::MlDsa44(entry) => entry,
        other => panic!("not an ML-DSA-44 entry: {other:?}"),
    }
}

/// A bump of `public_key` that gives a point of the curve, and the largest
/// bump below the canonical one that does not.
fn other_bumps(public_key: &[u8], canonical: u8) -> (u8, u8) {
    let on = (0..=255u8)
        .find(|bump| independent_address(1, public_key, *bump).is_none())
        .expect("about half of all bumps are on the curve");
    let off = (0..canonical)
        .rev()
        .find(|bump| independent_address(1, public_key, *bump).is_some())
        .expect("about half of all bumps are off the curve");
    (on, off)
}

// ---------------------------------------------------------------------------
// Signature schemes

#[test]
fn scheme_table_is_the_proposals() {
    let ed = SignatureScheme::Ed25519;
    assert_eq!(
        (
            ed.id(),
            ed.bump_len(),
            ed.public_key_len(),
            ed.signature_len()
        ),
        (0x00, 0, 0, 64)
    );
    assert_eq!(ed.entry_len(), 65);
    assert!(!ed.has_typed_signer_address());

    let ml = SignatureScheme::MlDsa44;
    assert_eq!(
        (
            ml.id(),
            ml.bump_len(),
            ml.public_key_len(),
            ml.signature_len()
        ),
        (0x01, 1, 1312, 2420)
    );
    assert_eq!(ml.entry_len(), 3734);
    assert!(ml.has_typed_signer_address());

    // The lengths are those of the FIPS 204 implementation.
    assert_eq!(ml_dsa_44::PK_LEN, ML_DSA_44_PUBLIC_KEY_LEN);
    assert_eq!(ml_dsa_44::SIG_LEN, ML_DSA_44_SIGNATURE_LEN);
    assert_eq!(ml_dsa_44::SK_LEN, ML_DSA_44_PRIVATE_KEY_LEN);
}

#[test]
fn only_the_two_scheme_bytes_are_known() {
    for id in 0..=255u8 {
        match id {
            0 => assert_eq!(SignatureScheme::try_from(id), Ok(SignatureScheme::Ed25519)),
            1 => assert_eq!(SignatureScheme::try_from(id), Ok(SignatureScheme::MlDsa44)),
            _ => assert_eq!(SignatureScheme::try_from(id), Err(Error::UnknownScheme(id))),
        }
    }
    for scheme in SignatureScheme::ALL {
        assert_eq!(SignatureScheme::try_from(u8::from(scheme)), Ok(scheme));
    }
}

// ---------------------------------------------------------------------------
// Typed signer addresses

#[test]
fn address_is_the_hash_the_proposal_writes_out() {
    for seed in [1u8, 2, 3] {
        let key = ml_dsa(seed);
        let public_key = key.public_key();
        let mut canonical = None;
        let (mut on, mut off) = (0, 0);
        for bump in (0..=255u8).rev() {
            let created = create_typed_signer_address(SignatureScheme::MlDsa44, public_key, bump);
            match independent_address(0x01, public_key, bump) {
                Some(expected) => {
                    off += 1;
                    assert_eq!(
                        created,
                        Ok(Address::new_from_array(expected)),
                        "bump {bump}"
                    );
                    canonical.get_or_insert((expected, bump));
                }
                None => {
                    on += 1;
                    assert_eq!(created, Err(Error::InvalidBump), "bump {bump}");
                }
            }
        }
        // Roughly half of all bumps land on the curve.
        assert!(on > 64 && off > 64, "{on} on the curve, {off} off it");

        // The canonical bump is the largest that is off the curve.
        let (address, bump) = canonical.unwrap();
        let address = Address::new_from_array(address);
        assert_eq!(
            find_typed_signer_address(SignatureScheme::MlDsa44, public_key),
            Ok((address, bump))
        );
        assert_eq!((key.address(), key.bump()), (address, bump));
        assert!(!address.is_on_curve());

        // It is what the SDK's own functions give for the proposal's seeds.
        let key_hash = sha256(&[public_key]);
        assert_eq!(
            Address::find_program_address(
                &[b"typed-signer", &[0x01], &key_hash],
                &system_program::ID
            ),
            (address, bump)
        );
        assert_eq!(
            Address::create_program_address(
                &[b"typed-signer", &[0x01], &key_hash, &[bump]],
                &system_program::ID
            ),
            Ok(address)
        );
    }
}

#[test]
fn address_commits_to_the_scheme_the_key_and_the_bump() {
    let key = ml_dsa(1);
    let public_key = key.public_key();
    let address = independent_address(1, public_key, key.bump()).unwrap();
    // Another scheme byte, key or bump is another address.
    for scheme in [0u8, 2, 255] {
        for bump in 0..=255u8 {
            assert_ne!(independent_address(scheme, public_key, bump), Some(address));
        }
    }
    let mut other_key = *public_key;
    other_key[1311] ^= 1;
    for bump in 0..=255u8 {
        assert_ne!(independent_address(1, &other_key, bump), Some(address));
        if bump != key.bump() {
            assert_ne!(independent_address(1, public_key, bump), Some(address));
        }
    }
    assert_eq!(system_program::ID.to_bytes(), [0u8; 32]);
}

#[test]
fn address_refuses_ed25519_and_keys_of_the_wrong_length() {
    assert_eq!(
        find_typed_signer_address(SignatureScheme::Ed25519, &[]),
        Err(Error::NoTypedSignerAddress)
    );
    assert_eq!(
        create_typed_signer_address(SignatureScheme::Ed25519, &[7; 32], 255),
        Err(Error::NoTypedSignerAddress)
    );
    for len in [0, 32, 1311, 1313] {
        assert_eq!(
            find_typed_signer_address(SignatureScheme::MlDsa44, &vec![1; len]),
            Err(Error::InvalidLength("public key"))
        );
        assert_eq!(
            create_typed_signer_address(SignatureScheme::MlDsa44, &vec![1; len], 255),
            Err(Error::InvalidLength("public key"))
        );
    }
}

// ---------------------------------------------------------------------------
// Typed signature entries

#[test]
fn entries_are_scheme_bump_key_signature() {
    let signature: [u8; 64] = core::array::from_fn(|i| i as u8 + 1);
    let entry = TypedSignature::Ed25519(Signature::from(signature));
    let mut expected = vec![0x00];
    expected.extend_from_slice(&signature);
    assert_eq!(entry.to_bytes(), expected);
    assert_eq!(entry.encoded_len(), 65);
    assert_eq!(
        TypedSignature::read_from(&expected),
        Ok((entry.clone(), 65))
    );
    assert_eq!((entry.bump(), entry.public_key()), (None, &[][..]));
    assert_eq!(entry.typed_signer_address(), None);

    let public_key: [u8; 1312] = core::array::from_fn(|i| (i % 251) as u8);
    let signature: [u8; 2420] = core::array::from_fn(|i| (i % 241) as u8 ^ 0x80);
    let entry = TypedSignature::new_ml_dsa_44(0xFE, public_key, signature);
    let mut expected = vec![0x01, 0xFE];
    expected.extend_from_slice(&public_key);
    expected.extend_from_slice(&signature);
    assert_eq!(expected.len(), 3734);
    assert_eq!(entry.to_bytes(), expected);
    assert_eq!(entry.encoded_len(), 3734);
    assert_eq!(
        TypedSignature::read_from(&expected),
        Ok((entry.clone(), 3734))
    );
    assert_eq!(entry.bump(), Some(0xFE));
    assert_eq!(entry.public_key(), public_key);
    assert_eq!(entry.signature(), signature);

    // What follows an entry is left for the next one.
    expected.extend_from_slice(&[0x00; 65]);
    assert_eq!(TypedSignature::read_from(&expected), Ok((entry, 3734)));
}

#[test]
fn entries_cut_short_or_of_unknown_scheme_do_not_read() {
    let ed = TypedSignature::Ed25519(Signature::from([9; 64])).to_bytes();
    for len in 0..ed.len() {
        assert_eq!(
            TypedSignature::read_from(&ed[..len]),
            Err(Error::SignaturesTruncated(0)),
            "{len} bytes"
        );
    }
    let ml = TypedSignature::new_ml_dsa_44(1, [2; 1312], [3; 2420]).to_bytes();
    for len in [0, 1, 2, 3, 1313, 1314, 1315, 3733] {
        assert_eq!(
            TypedSignature::read_from(&ml[..len]),
            Err(Error::SignaturesTruncated(0)),
            "{len} bytes"
        );
    }
    for scheme in 2..=255u8 {
        let mut bytes = ml.clone();
        bytes[0] = scheme;
        assert_eq!(
            TypedSignature::read_from(&bytes),
            Err(Error::UnknownScheme(scheme))
        );
    }
    // An Ed25519 entry's bytes are not an ML-DSA-44 entry, and the reverse
    // reads the first 65 bytes only.
    let mut as_ml = ed.clone();
    as_ml[0] = 1;
    assert_eq!(
        TypedSignature::read_from(&as_ml),
        Err(Error::SignaturesTruncated(0))
    );

    assert_eq!(
        TypedSignature::from_parts(SignatureScheme::Ed25519, &[1], &[], &[0; 64]),
        Err(Error::InvalidLength("bump"))
    );
    assert_eq!(
        TypedSignature::from_parts(SignatureScheme::Ed25519, &[], &[0; 32], &[0; 64]),
        Err(Error::InvalidLength("public key"))
    );
    assert_eq!(
        TypedSignature::from_parts(SignatureScheme::MlDsa44, &[1], &[0; 1312], &[0; 64]),
        Err(Error::InvalidLength("signature"))
    );
    assert_eq!(
        TypedSignature::from_parts(SignatureScheme::MlDsa44, &[], &[0; 1312], &[0; 2420]),
        Err(Error::InvalidLength("bump"))
    );
}

#[test]
fn an_unsigned_entry_is_whole_but_for_zero_signature_bytes() {
    assert_eq!(TypedSignature::default().to_bytes(), vec![0u8; 65]);
    assert!(!TypedSignature::default().is_signed());

    let key = ml_dsa(1);
    let unsigned = key.description().unsigned_signature();
    assert!(!unsigned.is_signed());
    let bytes = unsigned.to_bytes();
    assert_eq!(bytes.len(), 3734);
    assert_eq!(bytes[0], 0x01);
    assert_eq!(bytes[1], key.bump());
    assert_eq!(&bytes[2..1314], key.public_key());
    assert_eq!(&bytes[1314..], &[0u8; 2420]);
    assert_eq!(unsigned.typed_signer_address(), Some(Ok(key.address())));

    let signed = key.try_sign_typed_message(b"message").unwrap();
    assert!(signed.is_signed());
    assert_eq!(signed.to_unsigned(), unsigned);
    assert_eq!(
        SignerDescription::ml_dsa_44(key.public_key()),
        Ok(key.description())
    );
}

// ---------------------------------------------------------------------------
// The message

#[test]
fn message_is_v1s_behind_the_version_byte_130() {
    assert_eq!(V2_PREFIX, 130);
    assert_eq!(V2_PREFIX, 0x82);
    assert_eq!(MAX_TRANSACTION_SIZE, 8192);

    let payer = ed25519(1).pubkey();
    let (message, by_hand) = golden_message(payer, None);
    let bytes = message.serialize();
    assert_eq!(bytes, by_hand);
    assert_eq!(bytes[0], 0x82);
    assert_eq!(bytes.len(), message.serialized_size());
    assert_eq!(bytes.len(), message.size() + 1);

    // The body is v1's, byte for byte. v1's own serialization differs in the
    // first byte alone, and is reached only by naming the v1 message.
    let v1_bytes = message.as_v1().serialize();
    assert_eq!(v1_bytes[0], 0x81);
    assert_eq!(v1_bytes[1..], bytes[1..]);
    let v1_message: &v1::Message = &message;
    assert_eq!(v1_message.serialize(), v1_bytes);
    assert_eq!(Message::from(message.clone().into_v1()), message);

    // Compiling is v1's.
    let instruction = Instruction::new_with_bytes(
        Address::new_from_array(PROGRAM),
        &DATA,
        vec![
            AccountMeta::new(payer, true),
            AccountMeta::new(Address::new_from_array(DESTINATION), false),
        ],
    );
    let compiled_v1 = v1::Message::try_compile_with_config(
        &payer,
        std::slice::from_ref(&instruction),
        Hash::new_from_array(BLOCKHASH),
        golden_config().config(),
    )
    .unwrap();
    assert_eq!(*message.as_v1(), compiled_v1);
    assert_eq!(message.validate(), Ok(()));
    assert_eq!(message.fee_payer(), Some(&payer));

    let plain =
        Message::try_compile(&payer, &[instruction], Hash::new_from_array(BLOCKHASH)).unwrap();
    assert_eq!(plain.config, TransactionConfig::empty());
    assert_eq!(plain.account_keys, message.account_keys);
}

#[test]
fn message_reads_back_from_exactly_its_own_bytes() {
    let (message, by_hand) = golden_message(ed25519(1).pubkey(), Some(ml_dsa(2).address()));
    assert_eq!(Message::deserialize(&by_hand), Ok(message.clone()));

    let mut longer = by_hand.clone();
    longer.push(0);
    assert_eq!(Message::deserialize(&longer), Err(Error::TrailingBytes(1)));

    for len in 0..by_hand.len() {
        assert!(
            Message::deserialize(&by_hand[..len]).is_err(),
            "{len} bytes"
        );
    }
    assert_eq!(Message::deserialize(&[]), Err(Error::InvalidVersion(None)));

    // A v1 message, a v0 message and a legacy message are not v2 messages.
    for first in [0x81u8, 0x80, 0x01, 0x83, 0x02] {
        let mut other = by_hand.clone();
        other[0] = first;
        assert_eq!(
            Message::deserialize(&other),
            Err(Error::InvalidVersion(Some(first)))
        );
    }
    assert_eq!(
        Message::deserialize(&message.as_v1().serialize()),
        Err(Error::InvalidVersion(Some(0x81)))
    );
}

/// Messages of many shapes, written by hand and by the serializer, and read
/// by both of the crate's readers: v1's parser and the view's scan.
#[test]
fn messages_of_every_shape_match_their_hand_assembly() {
    let payer = ed25519(1);
    let mut state = 0x2545_F491_4F6C_DD1Du64;
    let mut next = move |below: u64| {
        state ^= state << 13;
        state ^= state >> 7;
        state ^= state << 17;
        state % below
    };
    for case in 0..200u32 {
        let config = HandConfig {
            priority_fee: (case & 1 != 0).then(|| next(u64::MAX)),
            compute_unit_limit: (case & 2 != 0).then(|| next(1 << 32) as u32),
            loaded_accounts_data_size_limit: (case & 4 != 0).then(|| next(1 << 32) as u32),
            heap_size: (case & 8 != 0).then(|| (32 + next(225) as u32) * 1024),
        };
        let extra_addresses = 1 + next(12) as usize;
        let mut addresses = vec![payer.pubkey().to_bytes()];
        for index in 0..extra_addresses {
            let mut address = [0u8; 32];
            address[0] = case as u8;
            address[1] = (case >> 8) as u8;
            address[2] = index as u8 + 1;
            address[31] = next(256) as u8;
            addresses.push(address);
        }
        let readonly_unsigned = next(extra_addresses as u64 + 1) as u8;
        let instructions: Vec<(u8, Vec<u8>, Vec<u8>)> = (0..next(6))
            .map(|_| {
                let program = 1 + next(extra_addresses as u64) as u8;
                let accounts = (0..next(9))
                    .map(|_| next(addresses.len() as u64) as u8)
                    .collect();
                let data = (0..next(300)).map(|_| next(256) as u8).collect();
                (program, accounts, data)
            })
            .collect();
        let blockhash: [u8; 32] = core::array::from_fn(|_| next(256) as u8);

        let by_hand = hand_message(
            [1, 0, readonly_unsigned],
            &config,
            blockhash,
            &addresses,
            &instructions,
        );
        let message = Message::new(
            MessageHeader {
                num_required_signatures: 1,
                num_readonly_signed_accounts: 0,
                num_readonly_unsigned_accounts: readonly_unsigned,
            },
            config.config(),
            Hash::new_from_array(blockhash),
            addresses
                .iter()
                .copied()
                .map(Address::new_from_array)
                .collect(),
            instructions
                .iter()
                .cloned()
                .map(|(program_id_index, accounts, data)| CompiledInstruction {
                    program_id_index,
                    accounts,
                    data,
                })
                .collect(),
        );
        assert_eq!(message.validate(), Ok(()), "case {case}");
        assert_eq!(message.serialize(), by_hand, "case {case}");
        assert_eq!(
            Message::deserialize(&by_hand),
            Ok(message.clone()),
            "case {case}"
        );

        let transaction = Transaction::try_new(message, &[&payer]).unwrap();
        let wire = transaction.serialize();
        let mut expected = by_hand.clone();
        expected.push(0x00);
        expected.extend_from_slice(payer.sign_message(&by_hand).as_ref());
        assert_eq!(wire, expected, "case {case}");

        let view = TransactionView::try_new(&wire).unwrap();
        assert_eq!(view.message_data(), by_hand, "case {case}");
        assert_eq!(view.num_addresses(), addresses.len());
        assert_eq!(
            Transaction::deserialize(&wire),
            Ok(transaction),
            "case {case}"
        );
    }
}

#[test]
fn message_rules_are_v1s() {
    let payer = ed25519(1);
    let sanitize = |change: &dyn Fn(&mut Message)| {
        let mut message = sized_message(payer.pubkey(), 4);
        change(&mut message);
        let validated = message.validate();
        let transaction = Transaction {
            signatures: vec![
                TypedSignature::default();
                usize::from(message.header.num_required_signatures)
            ],
            message,
        };
        (validated, transaction.sanitize())
    };
    let index = Err(SanitizeError::IndexOutOfBounds);
    let value = Err(SanitizeError::InvalidValue);

    assert_eq!(sanitize(&|_| {}), (Ok(()), Ok(())));
    // More than 12 signatures.
    assert_eq!(
        sanitize(&|message| {
            message.header.num_required_signatures = 13;
            message.account_keys = (1..=14u8)
                .map(|i| Address::new_from_array([i; 32]))
                .collect();
        }),
        (Err(MessageError::TooManySignatures), index.clone())
    );
    // More signers than addresses.
    assert_eq!(
        sanitize(&|message| message.header.num_required_signatures = 3),
        (
            Err(MessageError::NotEnoughAddressesForSignatures),
            index.clone()
        )
    );
    // No writable signer to pay the fee.
    assert_eq!(
        sanitize(&|message| message.header.num_readonly_signed_accounts = 1),
        (Err(MessageError::ZeroSigners), value.clone())
    );
    // The same address twice.
    assert_eq!(
        sanitize(&|message| message.account_keys[1] = message.account_keys[0]),
        (Err(MessageError::DuplicateAddresses), value.clone())
    );
    // More than 64 addresses.
    assert_eq!(
        sanitize(&|message| {
            message.account_keys = (0..65u8)
                .map(|i| Address::new_from_array([i; 32]))
                .collect();
        }),
        (Err(MessageError::TooManyAddresses), index.clone())
    );
    // More than 64 instructions.
    assert_eq!(
        sanitize(&|message| {
            let instruction = message.instructions[0].clone();
            message.instructions = vec![instruction; 65];
        }),
        (Err(MessageError::TooManyInstructions), index.clone())
    );
    // A heap size that is not a multiple of 1024, or out of bounds.
    for heap_size in [32 * 1024 + 1, 16 * 1024, 512 * 1024] {
        assert_eq!(
            sanitize(&|message| message.config.heap_size = Some(heap_size)),
            (Err(MessageError::InvalidHeapSize), value.clone())
        );
    }
    // The fee payer as a program, and indexes past the addresses.
    assert_eq!(
        sanitize(&|message| message.instructions[0].program_id_index = 0),
        (
            Err(MessageError::InvalidInstructionAccountIndex),
            index.clone()
        )
    );
    assert_eq!(
        sanitize(&|message| message.instructions[0].program_id_index = 2),
        (
            Err(MessageError::InvalidInstructionAccountIndex),
            index.clone()
        )
    );
    assert_eq!(
        sanitize(&|message| message.instructions[0].accounts = vec![0, 2]),
        (
            Err(MessageError::InvalidInstructionAccountIndex),
            index.clone()
        )
    );
}

// ---------------------------------------------------------------------------
// Golden transactions

#[test]
fn golden_one_ed25519_signer() {
    let payer = ed25519(1);
    let (message, by_hand) = golden_message(payer.pubkey(), None);
    assert_eq!(by_hand.len(), 165);

    let transaction = Transaction::try_new(message, &[&payer]).unwrap();
    // Ed25519 signatures are deterministic, so the whole wire is known.
    let mut expected = by_hand.clone();
    expected.push(0x00); // scheme
    expected.extend_from_slice(payer.sign_message(&by_hand).as_ref()); // signature
    let wire = transaction.serialize();
    assert_eq!(wire, expected);
    assert_eq!(wire.len(), 165 + ED25519_ENTRY);
    assert_eq!(wire.len(), transaction.size());

    assert_eq!(transaction.message_data(), by_hand);
    assert_eq!(transaction.sanitize(), Ok(()));
    assert_eq!(transaction.verify_with_results(), vec![true]);
    assert!(transaction.verify());
    assert!(transaction.is_signed());
    assert_eq!(Transaction::deserialize(&wire), Ok(transaction));

    // Pinned, so that a change to any byte of the format is noticed.
    assert_eq!(
        hex(&sha256(&[&wire])),
        "0366c5d0d49cd6def503a1a2b74ae7672229ac82326ab9f957800a6d7508b180"
    );
}

#[test]
fn golden_one_ml_dsa_44_fee_payer() {
    let payer = ml_dsa(1);
    let (message, by_hand) = golden_message(payer.address(), None);
    assert_eq!(by_hand.len(), 165);

    let transaction = Transaction::try_new(message, &[&payer]).unwrap();
    let wire = transaction.serialize();
    assert_eq!(wire.len(), 165 + ML_DSA_44_ENTRY);
    assert_eq!(wire.len(), transaction.size());

    // ML-DSA signing is randomized: the signature is taken from the wire and
    // must verify, by another implementation, over the hand-made message.
    let signature = &wire[wire.len() - 2420..];
    assert!(independent_ml_dsa_verify(
        payer.public_key(),
        &by_hand,
        signature
    ));

    let mut expected = by_hand.clone();
    expected.push(0x01); // scheme
    expected.push(payer.bump()); // bump
    expected.extend_from_slice(payer.public_key()); // public_key
    expected.extend_from_slice(signature); // signature
    assert_eq!(wire, expected);

    assert_eq!(transaction.message_data(), by_hand);
    assert_eq!(transaction.sanitize(), Ok(()));
    assert_eq!(transaction.verify_with_results(), vec![true]);
    assert_eq!(Transaction::deserialize(&wire), Ok(transaction));
}

#[test]
fn golden_ml_dsa_44_fee_payer_and_ed25519_second_signer() {
    let payer = ml_dsa(1);
    let second = ed25519(2);
    let (message, by_hand) = golden_message(payer.address(), Some(second.pubkey()));
    assert_eq!(by_hand.len(), 198);

    // The signers are given out of order: entries follow the addresses.
    let transaction = Transaction::try_new(message, &[&second, &payer]).unwrap();
    let wire = transaction.serialize();
    assert_eq!(wire.len(), 198 + ML_DSA_44_ENTRY + ED25519_ENTRY);

    let signature = &wire[198 + 1314..198 + 3734];
    assert!(independent_ml_dsa_verify(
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

    assert_eq!(transaction.sanitize(), Ok(()));
    assert_eq!(transaction.verify_with_results(), vec![true, true]);
    assert_eq!(Transaction::deserialize(&wire), Ok(transaction));
}

#[test]
fn golden_ed25519_fee_payer_and_ml_dsa_44_second_signer() {
    let payer = ed25519(1);
    let second = ml_dsa(2);
    let (message, by_hand) = golden_message(payer.pubkey(), Some(second.address()));
    assert_eq!(by_hand.len(), 198);

    let transaction = Transaction::try_new(message, &[&second, &payer]).unwrap();
    let wire = transaction.serialize();
    assert_eq!(wire.len(), 198 + ED25519_ENTRY + ML_DSA_44_ENTRY);

    let signature = &wire[wire.len() - 2420..];
    assert!(independent_ml_dsa_verify(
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

    assert_eq!(transaction.sanitize(), Ok(()));
    assert_eq!(transaction.verify_with_results(), vec![true, true]);
    assert_eq!(Transaction::deserialize(&wire), Ok(transaction));
}

/// A transaction made outside this crate: the key and the signature are
/// OpenSSL's, and the address and every byte around them were written by
/// `fixtures/make-openssl-golden.py`. A third implementation of ML-DSA-44,
/// and a second hand at the format.
#[test]
fn golden_transaction_made_by_openssl_and_python() {
    let wire = include_bytes!("fixtures/openssl-ml-dsa-44.bin");
    assert_eq!(wire.len(), 165 + ML_DSA_44_ENTRY);

    // The fee payer is the key of the seed 00 01 .. 1f, by the proposal's
    // derivation, at its canonical bump.
    let seed: [u8; 32] = core::array::from_fn(|i| i as u8);
    let payer = MlDsa44Keypair::from_seed(&seed).unwrap();
    let (message, by_hand) = golden_message(payer.address(), None);
    assert_eq!(wire[..165], by_hand);
    assert_eq!(wire[165], 0x01);
    assert_eq!(wire[166], payer.bump());
    assert_eq!(wire[167..167 + 1312], payer.public_key()[..]);

    let transaction = Transaction::deserialize(wire).unwrap();
    assert_eq!(transaction.message, message);
    assert_eq!(transaction.sanitize(), Ok(()));
    assert_eq!(transaction.verify_with_results(), vec![true]);
    assert!(transaction.verify());
    assert_eq!(transaction.serialize(), wire);
    assert_eq!(transaction.signer_keys(), [payer.address()]);

    let view = TransactionView::try_new(wire).unwrap();
    assert_eq!(view.message_data(), by_hand);
    assert_eq!(view.verify_with_results(), vec![true]);
    assert!(independent_ml_dsa_verify(
        view.public_key(0).unwrap(),
        &by_hand,
        view.signature(0).unwrap()
    ));

    // The same bytes with this crate's own signature in place of OpenSSL's.
    let mut ours = Transaction::new_unsigned(message, &[payer.description()]).unwrap();
    assert_eq!(ours.serialize()[..167 + 1312], wire[..167 + 1312]);
    ours.try_partial_sign(&[&payer]).unwrap();
    assert!(ours.verify());
    assert_eq!(ours.id(), transaction.id());

    // OpenSSL's signature is over the message as it is: one bit off fails.
    let mut changed = wire.to_vec();
    changed[100] ^= 1;
    assert!(!Transaction::deserialize(&changed).unwrap().verify());
}

// ---------------------------------------------------------------------------
// What is signed

#[test]
fn signatures_sign_the_bytes_before_them_version_byte_included() {
    let payer = ml_dsa(1);
    let second = ed25519(2);
    let (message, by_hand) = golden_message(payer.address(), Some(second.pubkey()));
    let transaction = Transaction::try_new(message, &[&payer, &second]).unwrap();
    let wire = transaction.serialize();

    let view = TransactionView::try_new(&wire).unwrap();
    let signed = transaction.message_data();
    assert_eq!(signed[0], 0x82);
    assert_eq!(signed, by_hand);
    assert_eq!(view.message_len(), signed.len());
    assert_eq!(view.message_data(), signed);
    assert_eq!(wire[..signed.len()], signed);
    // The signed bytes end where the entries begin, and the entries end the
    // transaction.
    assert_eq!(view.entries()[0].offset, signed.len());
    assert_eq!(signed.len() + 3734 + 65, wire.len());

    // Each signature is over exactly those bytes.
    let ml = ml_dsa_entry(&transaction.signatures[0]);
    assert!(independent_ml_dsa_verify(
        &ml.public_key,
        &signed,
        &ml.signature
    ));
    let TypedSignature::Ed25519(ed) = &transaction.signatures[1] else {
        panic!("the second entry is Ed25519");
    };
    assert!(ed.verify(second.pubkey().as_ref(), &signed));
    // Not over the body without its version byte, nor over a hash of it.
    assert!(!independent_ml_dsa_verify(
        &ml.public_key,
        &signed[1..],
        &ml.signature
    ));
    assert!(!ed.verify(second.pubkey().as_ref(), &signed[1..]));
    assert!(!ed.verify(second.pubkey().as_ref(), &sha256(&[&signed])));
}

#[test]
fn a_v1_transaction_is_refused_and_its_signature_is_not_a_v2_signature() {
    let payer = ed25519(1);
    let (message, _) = golden_message(payer.pubkey(), None);

    let v1_transaction =
        VersionedTransaction::try_new(VersionedMessage::V1(message.as_v1().clone()), &[&payer])
            .unwrap();
    let v1_wire = wincode::serialize(&v1_transaction).unwrap();
    assert_eq!(v1_wire[0], 0x81);
    assert_eq!(
        Transaction::deserialize(&v1_wire),
        Err(Error::InvalidVersion(Some(0x81)))
    );
    assert_eq!(
        TransactionView::try_new(&v1_wire).unwrap_err(),
        Error::InvalidVersion(Some(0x81))
    );

    // The v1 signature is over the same fields behind 0x81. As a v2 entry it
    // does not verify, and neither does the v2 signature as a v1 one: the
    // version byte is signed.
    let v1_signature = v1_transaction.signatures[0];
    let v1_message_bytes = message.as_v1().serialize();
    assert!(v1_signature.verify(payer.pubkey().as_ref(), &v1_message_bytes));
    let forged = Transaction {
        signatures: vec![TypedSignature::Ed25519(v1_signature)],
        message: message.clone(),
    };
    assert_eq!(forged.sanitize(), Ok(()));
    assert_eq!(forged.verify_with_results(), vec![false]);
    assert!(!forged.verify());

    let v2_transaction = Transaction::try_new(message, &[&payer]).unwrap();
    let TypedSignature::Ed25519(v2_signature) = &v2_transaction.signatures[0] else {
        panic!("an Ed25519 entry");
    };
    assert_ne!(*v2_signature, v1_signature);
    assert!(!v2_signature.verify(payer.pubkey().as_ref(), &v1_message_bytes));

    // A v1 wire relabelled 0x82 has 64 bytes where a 65-byte entry belongs.
    let mut relabelled = v1_wire.clone();
    relabelled[0] = 0x82;
    assert!(Transaction::deserialize(&relabelled).is_err());
    // And a v2 wire relabelled 0x81 is no v2 transaction.
    let mut relabelled = v2_transaction.serialize();
    relabelled[0] = 0x81;
    assert_eq!(
        Transaction::deserialize(&relabelled),
        Err(Error::InvalidVersion(Some(0x81)))
    );
}

#[test]
fn legacy_and_v0_transactions_are_refused() {
    let payer = ed25519(1);
    let instruction = Instruction::new_with_bytes(
        Address::new_from_array(PROGRAM),
        &DATA,
        vec![AccountMeta::new(payer.pubkey(), true)],
    );
    let legacy = solana_message::Message::new_with_blockhash(
        std::slice::from_ref(&instruction),
        Some(&payer.pubkey()),
        &Hash::new_from_array(BLOCKHASH),
    );
    let v0 = solana_message::v0::Message::try_compile(
        &payer.pubkey(),
        &[instruction],
        &[],
        Hash::new_from_array(BLOCKHASH),
    )
    .unwrap();
    for message in [VersionedMessage::Legacy(legacy), VersionedMessage::V0(v0)] {
        let transaction = VersionedTransaction::try_new(message, &[&payer]).unwrap();
        let wire = wincode::serialize(&transaction).unwrap();
        // Both begin with the number of signatures.
        assert_eq!(
            Transaction::deserialize(&wire),
            Err(Error::InvalidVersion(Some(1)))
        );
        // Their messages alone, as they are signed, are not v2 messages.
        let message_bytes = transaction.message.serialize();
        assert!(matches!(
            Message::deserialize(&message_bytes),
            Err(Error::InvalidVersion(Some(first))) if first != 0x82
        ));
    }
    assert_eq!(
        Transaction::deserialize(&[]),
        Err(Error::InvalidVersion(None))
    );
}

// ---------------------------------------------------------------------------
// Sanitization

#[test]
fn unknown_schemes_fail() {
    let payer = ed25519(1);
    let second = ed25519(2);
    let (message, by_hand) = golden_message(payer.pubkey(), Some(second.pubkey()));
    let wire = Transaction::try_new(message, &[&payer, &second])
        .unwrap()
        .serialize();
    assert_eq!(wire.len(), by_hand.len() + 2 * 65);

    for scheme in 2..=255u8 {
        for entry in [0, 1] {
            let mut changed = wire.clone();
            changed[by_hand.len() + entry * 65] = scheme;
            assert_eq!(
                Transaction::deserialize(&changed),
                Err(Error::UnknownScheme(scheme))
            );
            assert_eq!(
                TransactionView::try_new(&changed).unwrap_err(),
                Error::UnknownScheme(scheme)
            );
        }
    }
    // A known scheme that the bytes are too short for.
    let mut changed = wire.clone();
    changed[by_hand.len()] = 0x01;
    assert_eq!(
        Transaction::deserialize(&changed),
        Err(Error::SignaturesTruncated(0))
    );
}

#[test]
fn entries_must_end_exactly_at_the_end_of_the_transaction() {
    let payer = ml_dsa(1);
    let second = ed25519(2);
    let (message, by_hand) = golden_message(payer.address(), Some(second.pubkey()));
    let transaction = Transaction::try_new(message, &[&payer, &second]).unwrap();
    let wire = transaction.serialize();
    let first = by_hand.len();
    let second_entry = first + 3734;

    // Too short: the transaction ends inside an entry, or before it.
    for (len, index) in [
        (wire.len() - 1, 1),
        (second_entry + 1, 1),
        (second_entry, 1),
        (second_entry - 1, 0),
        (first + 1314, 0),
        (first + 2, 0),
        (first + 1, 0),
        (first, 0),
    ] {
        assert_eq!(
            Transaction::deserialize(&wire[..len]),
            Err(Error::SignaturesTruncated(index)),
            "{len} bytes"
        );
        assert_eq!(
            TransactionView::try_new(&wire[..len]).unwrap_err(),
            Error::SignaturesTruncated(index),
            "{len} bytes"
        );
    }
    // Shorter still, the message itself is cut. No prefix of a transaction
    // is a transaction.
    for len in 0..first {
        assert!(
            Transaction::deserialize(&wire[..len]).is_err(),
            "{len} bytes"
        );
        assert!(
            TransactionView::try_new(&wire[..len]).is_err(),
            "{len} bytes"
        );
    }

    // Too long: one byte, or a whole entry more than the header counts.
    for extra in [1usize, 2, 64, 65, 66] {
        let mut longer = wire.clone();
        longer.extend(std::iter::repeat_n(0u8, extra));
        assert_eq!(
            Transaction::deserialize(&longer),
            Err(Error::TrailingBytes(extra))
        );
        assert_eq!(
            TransactionView::try_new(&longer).unwrap_err(),
            Error::TrailingBytes(extra)
        );
    }
}

#[test]
fn the_number_of_entries_is_the_number_of_required_signatures() {
    let payer = ed25519(1);
    let second = ed25519(2);
    let (message, _) = golden_message(payer.pubkey(), Some(second.pubkey()));
    let good = Transaction::try_new(message, &[&payer, &second]).unwrap();
    assert_eq!(good.sanitize(), Ok(()));

    // One entry too many.
    let mut more = good.clone();
    more.signatures.push(good.signatures[0].clone());
    assert_eq!(more.sanitize(), Err(SanitizeError::InvalidValue));
    assert_eq!(more.verify_with_results(), vec![true, true, false]);
    assert!(!more.verify());
    assert!(!more.is_signed());
    assert_eq!(
        Transaction::deserialize(&more.serialize()),
        Err(Error::TrailingBytes(65))
    );

    // One too few.
    let mut fewer = good.clone();
    fewer.signatures.pop();
    assert_eq!(fewer.sanitize(), Err(SanitizeError::IndexOutOfBounds));
    assert_eq!(fewer.verify_with_results(), vec![true, false]);
    assert!(!fewer.verify());
    assert!(!fewer.is_signed());
    assert_eq!(
        Transaction::deserialize(&fewer.serialize()),
        Err(Error::SignaturesTruncated(1))
    );

    // None at all.
    let mut none = good.clone();
    none.signatures.clear();
    assert_eq!(none.sanitize(), Err(SanitizeError::IndexOutOfBounds));
    assert_eq!(none.verify_with_results(), vec![false, false]);
    assert!(!none.verify());

    // A header that asks for more entries than the wire holds.
    let mut wire = good.serialize();
    wire[1] = 3;
    assert_eq!(
        Transaction::deserialize(&wire),
        Err(Error::SignaturesTruncated(2))
    );
    // Or for fewer.
    wire[1] = 1;
    assert_eq!(
        Transaction::deserialize(&wire),
        Err(Error::TrailingBytes(65))
    );
    // Or for more than there are addresses.
    wire[1] = 5;
    assert_eq!(
        Transaction::deserialize(&wire),
        Err(Error::Message(
            MessageError::NotEnoughAddressesForSignatures
        ))
    );
    // A transaction of no signers has no entry to verify and is not valid.
    assert!(!Transaction::default().verify());
    assert!(Transaction::default().sanitize().is_err());
}

#[test]
fn a_transaction_is_at_most_8192_bytes() {
    // Ed25519: 111 bytes of message around the data, and a 65-byte entry.
    let payer = ed25519(1);
    let exact =
        Transaction::try_new(sized_message(payer.pubkey(), 8192 - 111 - 65), &[&payer]).unwrap();
    let wire = exact.serialize();
    assert_eq!(wire.len(), 8192);
    assert_eq!(exact.size(), 8192);
    assert_eq!(exact.sanitize(), Ok(()));
    assert!(exact.verify());
    assert_eq!(Transaction::deserialize(&wire), Ok(exact));
    assert!(TransactionView::try_new(&wire).unwrap().verify_entry(0));

    let over = Transaction::try_new(
        sized_message(payer.pubkey(), 8192 - 111 - 65 + 1),
        &[&payer],
    )
    .unwrap();
    let wire = over.serialize();
    assert_eq!(wire.len(), 8193);
    assert_eq!(over.sanitize(), Err(SanitizeError::InvalidValue));
    assert_eq!(
        Transaction::deserialize(&wire),
        Err(Error::TransactionTooLarge(8193))
    );
    assert_eq!(
        TransactionView::try_new(&wire).unwrap_err(),
        Error::TransactionTooLarge(8193)
    );

    // ML-DSA-44: the fee payer's entry leaves 4,458 bytes for the message,
    // the proposal's "approximately 4.4 KB".
    let payer = ml_dsa(1);
    let exact =
        Transaction::try_new(sized_message(payer.address(), 4458 - 111), &[&payer]).unwrap();
    assert_eq!(exact.message_data().len(), 4458);
    let wire = exact.serialize();
    assert_eq!(wire.len(), 8192);
    assert_eq!(exact.sanitize(), Ok(()));
    assert!(exact.verify());
    assert_eq!(Transaction::deserialize(&wire), Ok(exact));

    let over =
        Transaction::try_new(sized_message(payer.address(), 4458 - 111 + 1), &[&payer]).unwrap();
    assert_eq!(over.serialize().len(), 8193);
    assert_eq!(over.sanitize(), Err(SanitizeError::InvalidValue));
    assert_eq!(
        Transaction::deserialize(&over.serialize()),
        Err(Error::TransactionTooLarge(8193))
    );

    // Two ML-DSA-44 signers fit, with 724 bytes of message; three do not.
    let entries = |count: usize| count * SignatureScheme::MlDsa44.entry_len();
    assert_eq!(MAX_TRANSACTION_SIZE - entries(2), 724);
    assert!(entries(3) > MAX_TRANSACTION_SIZE);
}

#[test]
fn a_transaction_too_large_to_send_is_still_laid_out_when_asked() {
    let payer = ed25519(1);
    let over = Transaction::try_new(
        sized_message(payer.pubkey(), 8192 - 111 - 65 + 1),
        &[&payer],
    )
    .unwrap();
    let wire = over.serialize();
    assert_eq!(wire.len(), 8193);
    assert!(TransactionView::try_new(&wire).is_err());

    let view = TransactionView::try_new_unbounded(&wire).unwrap();
    assert_eq!(view.message_data(), over.message_data());
    assert_eq!(view.entries().len(), 1);
    assert_eq!(view.entries()[0].scheme, SignatureScheme::Ed25519);
    assert_eq!(view.address(0), Some(payer.pubkey()));
    assert!(view.verify_entry(0));

    // Within the limit the two read the same, and every other refusal stays.
    let small = Transaction::try_new(sized_message(payer.pubkey(), 10), &[&payer])
        .unwrap()
        .serialize();
    assert_eq!(
        TransactionView::try_new_unbounded(&small),
        TransactionView::try_new(&small)
    );
    let mut v1 = small.clone();
    v1[0] = 0x81;
    assert_eq!(
        TransactionView::try_new_unbounded(&v1),
        Err(Error::InvalidVersion(Some(0x81)))
    );
    assert_eq!(
        TransactionView::try_new_unbounded(&small[..small.len() - 1]),
        Err(Error::SignaturesTruncated(0))
    );
}

#[test]
fn a_configuration_mask_v1_refuses_is_refused() {
    let payer = ed25519(1);
    let (message, _) = golden_message(payer.pubkey(), None);
    let wire = Transaction::try_new(message, &[&payer])
        .unwrap()
        .serialize();
    // The mask is the four bytes after the version byte and the header.
    assert_eq!(wire[4..8], [0x17, 0, 0, 0]);
    for mask in [0x01u32, 0x02, 0x20, 0x8000_0000, 0x37, 0x16] {
        let mut changed = wire.clone();
        changed[4..8].copy_from_slice(&mask.to_le_bytes());
        assert_eq!(
            TransactionView::try_new(&changed).unwrap_err(),
            Error::InvalidConfigMask,
            "mask {mask:#x}"
        );
        assert_eq!(
            Transaction::deserialize(&changed),
            Err(Error::InvalidConfigMask),
            "mask {mask:#x}"
        );
    }
}

/// Any one byte of a signed transaction changed: it no longer parses, or a
/// signature no longer verifies.
#[test]
fn every_byte_of_an_ed25519_transaction_is_bound() {
    let payer = ed25519(1);
    let second = ed25519(2);
    let (message, _) = golden_message(payer.pubkey(), Some(second.pubkey()));
    let wire = Transaction::try_new(message, &[&payer, &second])
        .unwrap()
        .serialize();
    for index in 0..wire.len() {
        for bit in [0x01u8, 0x80] {
            let mut changed = wire.clone();
            changed[index] ^= bit;
            let by_view = TransactionView::try_new(&changed)
                .map(|view| view.verify_with_results().iter().all(|ok| *ok))
                .unwrap_or(false);
            let by_transaction = Transaction::deserialize(&changed)
                .map(|transaction| transaction.sanitize().is_ok() && transaction.verify())
                .unwrap_or(false);
            assert!(
                !by_view,
                "byte {index} ^ {bit:#x} still verifies by the view"
            );
            assert!(!by_transaction, "byte {index} ^ {bit:#x} still verifies");
        }
    }
}

#[test]
fn bytes_of_an_ml_dsa_transaction_are_bound() {
    let payer = ml_dsa(1);
    let (message, by_hand) = golden_message(payer.address(), None);
    let wire = Transaction::try_new(message, &[&payer])
        .unwrap()
        .serialize();
    let first = by_hand.len();
    // The version byte, header, mask, blockhash, counts, the payer's address
    // and another, a config value, the instruction; then the entry's scheme,
    // bump, public key (both ends and the middle) and signature (the same).
    let positions = [
        0,
        1,
        3,
        4,
        8,
        39,
        40,
        41,
        42,
        73,
        74,
        138,
        150,
        first - 1,
        first,
        first + 1,
        first + 2,
        first + 700,
        first + 1313,
        first + 1314,
        first + 2500,
        wire.len() - 1,
    ];
    for index in positions {
        let mut changed = wire.clone();
        changed[index] ^= 0x04;
        let verifies = Transaction::deserialize(&changed)
            .map(|transaction| transaction.sanitize().is_ok() && transaction.verify())
            .unwrap_or(false);
        assert!(!verifies, "byte {index} changed and it still verifies");
    }
}

// ---------------------------------------------------------------------------
// Signature verification

/// A transaction of the golden message paid by `address`, with `entry` as
/// its only signature, and whether that verifies.
fn verifies_for(address: Address, entry: TypedSignature) -> bool {
    let (message, _) = golden_message(address, None);
    let transaction = Transaction {
        signatures: vec![entry],
        message,
    };
    let wire = transaction.serialize();
    let by_view = TransactionView::try_new(&wire).unwrap().verify_entry(0);
    let result = transaction.verify();
    assert_eq!(by_view, result, "the view and the transaction disagree");
    assert_eq!(transaction.verify_with_results(), vec![result]);
    result
}

fn golden_bytes(address: Address) -> Vec<u8> {
    golden_message(address, None).1
}

#[test]
fn ml_dsa_signatures_verify_by_both_implementations() {
    for seed in [1u8, 2, 3, 4] {
        let key = ml_dsa(seed);
        let message = golden_bytes(key.address());
        let entry = key.try_sign_typed_message(&message).unwrap();
        let ml = ml_dsa_entry(&entry);
        assert_eq!(ml.public_key, *key.public_key());
        assert_eq!(ml.bump, key.bump());
        assert!(independent_ml_dsa_verify(
            &ml.public_key,
            &message,
            &ml.signature
        ));
        assert!(entry.verify(&key.address(), &message));
        assert!(verifies_for(key.address(), entry.clone()));

        // Signing is hedged: another signature of the same message differs,
        // and verifies too.
        let again = key.try_sign_typed_message(&message).unwrap();
        assert_ne!(again, entry);
        assert!(verifies_for(key.address(), again));

        // A message, signature or key one bit off fails for both.
        let mut other_message = message.clone();
        other_message[50] ^= 1;
        assert!(!independent_ml_dsa_verify(
            &ml.public_key,
            &other_message,
            &ml.signature
        ));
        assert!(!entry.verify(&key.address(), &other_message));
        for index in [0, 31, 32, 1000, 2419] {
            let mut signature = ml.signature;
            signature[index] ^= 0x10;
            assert!(!independent_ml_dsa_verify(
                &ml.public_key,
                &message,
                &signature
            ));
            assert!(!verifies_for(
                key.address(),
                TypedSignature::new_ml_dsa_44(ml.bump, ml.public_key, signature)
            ));
        }
    }
}

#[test]
fn ml_dsa_verification_is_pure_with_an_empty_context() {
    let key = ml_dsa(1);
    let message = golden_bytes(key.address());
    let (_, private_key) = ml_dsa_44::KG::keygen_from_seed(&derive_ml_dsa_44_xi(&[1; 32]));
    let entry = |signature| TypedSignature::new_ml_dsa_44(key.bump(), *key.public_key(), signature);

    // Empty context: verifies.
    let pure = private_key.try_sign(&message, &[]).unwrap();
    assert!(verifies_for(key.address(), entry(pure)));
    // A context string, or the pre-hashed variant: does not.
    let with_context = private_key.try_sign(&message, b"solana").unwrap();
    assert!(!verifies_for(key.address(), entry(with_context)));
    let pre_hashed = private_key
        .try_hash_sign(&sha256(&[&message]), &[], &fips204::pre_hash::SHA2_256)
        .unwrap();
    assert!(!verifies_for(key.address(), entry(pre_hashed)));
    // The signature of a hash of the message does not.
    let of_hash = private_key.try_sign(&sha256(&[&message]), &[]).unwrap();
    assert!(!verifies_for(key.address(), entry(of_hash)));
}

#[test]
fn a_valid_bump_that_is_not_canonical_verifies() {
    let canonical = ml_dsa(1);
    let (on_curve_bump, other_bump) = other_bumps(canonical.public_key(), canonical.bump());
    let other_address = Address::new_from_array(
        independent_address(1, canonical.public_key(), other_bump).unwrap(),
    );
    assert_ne!(other_address, canonical.address());

    let other = ml_dsa(1).with_bump(other_bump).unwrap();
    assert_eq!((other.address(), other.bump()), (other_address, other_bump));
    assert_eq!(other.public_key(), canonical.public_key());

    // The same key at its other address, paying a whole transaction.
    let (message, by_hand) = golden_message(other_address, None);
    let transaction = Transaction::try_new(message, &[&other]).unwrap();
    assert!(transaction.verify());
    let read = Transaction::deserialize(&transaction.serialize()).unwrap();
    assert_eq!(read.sanitize(), Ok(()));
    assert!(read.verify());
    let entry = ml_dsa_entry(&read.signatures[0]);
    assert_eq!(entry.bump, other_bump);
    assert!(independent_ml_dsa_verify(
        &entry.public_key,
        &by_hand,
        &entry.signature
    ));

    // Each address takes its own bump only.
    let message = golden_bytes(other_address);
    let with_canonical = TypedSignature::new_ml_dsa_44(
        canonical.bump(),
        *canonical.public_key(),
        canonical.sign_message(&message).unwrap(),
    );
    assert!(!verifies_for(other_address, with_canonical));

    // A bump that lands on the curve is no address at all.
    assert_eq!(
        ml_dsa(1).with_bump(on_curve_bump).unwrap_err(),
        Error::InvalidBump
    );
    assert_eq!(
        SignerDescription::ml_dsa_44_with_bump(canonical.public_key(), on_curve_bump),
        Err(Error::InvalidBump)
    );
    assert_eq!(
        SignerDescription::ml_dsa_44_with_bump(canonical.public_key(), other_bump)
            .unwrap()
            .address(),
        Ok(other_address)
    );
}

#[test]
fn a_wrong_bump_fails() {
    let key = ml_dsa(1);
    let (on_curve_bump, other_bump) = other_bumps(key.public_key(), key.bump());
    let message = golden_bytes(key.address());
    let signature = key.sign_message(&message).unwrap();
    let entry = |bump| TypedSignature::new_ml_dsa_44(bump, *key.public_key(), signature);

    assert!(verifies_for(key.address(), entry(key.bump())));
    // Another valid bump: another address.
    assert!(!verifies_for(key.address(), entry(other_bump)));
    // A bump on the curve.
    assert!(!verifies_for(key.address(), entry(on_curve_bump)));
    assert_eq!(
        entry(on_curve_bump).typed_signer_address(),
        Some(Err(Error::InvalidBump))
    );
    // Every other bump.
    for bump in 0..=255u8 {
        if bump != key.bump() {
            assert!(!entry(bump).verify(&key.address(), &message), "bump {bump}");
        }
    }

    // Were an address on the curve accepted, this would verify: the on-curve
    // point the bad bump gives, named as the signer, with a valid signature.
    let on_curve_address = Address::new_from_array(sha256(&[
        b"typed-signer",
        &[1],
        &sha256(&[key.public_key()]),
        &[on_curve_bump],
        &[0u8; 32],
        b"ProgramDerivedAddress",
    ]));
    assert!(on_curve_address.is_on_curve());
    let message = golden_bytes(on_curve_address);
    let signature = key.sign_message(&message).unwrap();
    assert!(independent_ml_dsa_verify(
        key.public_key(),
        &message,
        &signature
    ));
    assert!(!verifies_for(
        on_curve_address,
        TypedSignature::new_ml_dsa_44(on_curve_bump, *key.public_key(), signature)
    ));
}

#[test]
fn a_wrong_public_key_fails() {
    let key = ml_dsa(1);
    let other = ml_dsa(2);
    let message = golden_bytes(key.address());
    let signature = key.sign_message(&message).unwrap();

    // The key one bit off: it derives another address.
    for index in [0, 31, 32, 700, 1311] {
        let mut public_key = *key.public_key();
        public_key[index] ^= 1;
        assert!(!verifies_for(
            key.address(),
            TypedSignature::new_ml_dsa_44(key.bump(), public_key, signature)
        ));
    }

    // Another signer's key, with that signer's own valid signature over this
    // very message, at its own bump and at this signer's.
    let theirs = other.sign_message(&message).unwrap();
    assert!(independent_ml_dsa_verify(
        other.public_key(),
        &message,
        &theirs
    ));
    for bump in [other.bump(), key.bump()] {
        assert!(!verifies_for(
            key.address(),
            TypedSignature::new_ml_dsa_44(bump, *other.public_key(), theirs)
        ));
    }
    // This signer's key with the other's signature.
    assert!(!verifies_for(
        key.address(),
        TypedSignature::new_ml_dsa_44(key.bump(), *key.public_key(), theirs)
    ));
}

#[test]
fn an_ed25519_entry_does_not_authorize_a_typed_signer_address() {
    let key = ml_dsa(1);
    let message = golden_bytes(key.address());
    assert!(!key.address().is_on_curve());

    // Any Ed25519 key's signature, and no signature.
    let ed = ed25519(3);
    assert!(!verifies_for(
        key.address(),
        TypedSignature::Ed25519(ed.sign_message(&message))
    ));
    assert!(!verifies_for(key.address(), TypedSignature::default()));
    assert!(!verifies_for(
        key.address(),
        TypedSignature::Ed25519(Signature::from([0xFF; 64]))
    ));

    // The first 64 bytes of the real ML-DSA signature.
    let signature = key.sign_message(&message).unwrap();
    let head: [u8; 64] = signature[..64].try_into().unwrap();
    assert!(!verifies_for(
        key.address(),
        TypedSignature::Ed25519(Signature::from(head))
    ));
}

#[test]
fn an_ml_dsa_entry_does_not_authorize_an_ed25519_address() {
    let ed = ed25519(1);
    let key = ml_dsa(1);
    let message = golden_bytes(ed.pubkey());
    let signature = key.sign_message(&message).unwrap();
    assert!(independent_ml_dsa_verify(
        key.public_key(),
        &message,
        &signature
    ));
    for bump in [key.bump(), 0, 255] {
        assert!(!verifies_for(
            ed.pubkey(),
            TypedSignature::new_ml_dsa_44(bump, *key.public_key(), signature)
        ));
    }
    // The Ed25519 key's own entry does.
    assert!(verifies_for(
        ed.pubkey(),
        TypedSignature::Ed25519(ed.sign_message(&message))
    ));
    // Another Ed25519 key's does not.
    assert!(!verifies_for(
        ed.pubkey(),
        TypedSignature::Ed25519(ed25519(2).sign_message(&message))
    ));
}

#[test]
fn a_signature_over_another_message_fails() {
    let payer = ml_dsa(1);
    let second = ed25519(2);
    let (message, _) = golden_message(payer.address(), Some(second.pubkey()));
    let signed = Transaction::try_new(message.clone(), &[&payer, &second]).unwrap();
    assert_eq!(signed.verify_with_results(), vec![true, true]);

    // The same entries on a message that differs in its blockhash, in its
    // data, or in its priority fee.
    let changes: [&dyn Fn(&mut Message); 3] = [
        &|message| message.lifetime_specifier = Hash::new_from_array([0xAC; 32]),
        &|message| message.instructions[0].data[4] ^= 1,
        &|message| message.config.priority_fee = Some(1),
    ];
    for change in changes {
        let mut other = signed.clone();
        change(&mut other.message);
        assert_eq!(other.sanitize(), Ok(()));
        assert_eq!(other.verify_with_results(), vec![false, false]);
        assert!(!other.verify());
    }
}

#[test]
fn swapped_entries_fail() {
    // Two signers of each scheme pairing: each entry verifies only at the
    // index of its own signer.
    let ml_a = ml_dsa(1);
    let ml_b = ml_dsa(2);
    let ed_a = ed25519(1);
    let ed_b = ed25519(2);
    let cases: [(&dyn TypedSigner, &dyn TypedSigner); 3] =
        [(&ml_a, &ed_a), (&ed_a, &ed_b), (&ml_a, &ml_b)];
    for (payer, second) in cases {
        if payer.scheme() == SignatureScheme::MlDsa44 && second.scheme() == SignatureScheme::MlDsa44
        {
            // Two ML-DSA-44 entries leave 724 bytes: the golden message fits.
            assert!(
                golden_message(payer.address(), Some(second.address()))
                    .1
                    .len()
                    <= 724
            );
        }
        let (message, _) = golden_message(payer.address(), Some(second.address()));
        let signed = Transaction::try_new(message, &[payer, second]).unwrap();
        assert_eq!(signed.sanitize(), Ok(()));
        assert_eq!(signed.verify_with_results(), vec![true, true]);

        let mut swapped = signed.clone();
        swapped.signatures.swap(0, 1);
        assert_eq!(swapped.verify_with_results(), vec![false, false]);
        let wire = swapped.serialize();
        assert_eq!(wire.len(), signed.serialize().len());
        let read = Transaction::deserialize(&wire).unwrap();
        assert_eq!(read.verify_with_results(), vec![false, false]);

        // One signer's entry twice.
        let mut doubled = signed.clone();
        doubled.signatures[1] = doubled.signatures[0].clone();
        assert_eq!(doubled.verify_with_results(), vec![true, false]);
        assert!(!doubled.verify());
    }
}

#[test]
fn fields_of_the_wrong_length_fail() {
    let key = ml_dsa(1);
    let message = golden_bytes(key.address());
    let signature = key.sign_message(&message).unwrap();
    let verify = |scheme, bump: &[u8], public_key: &[u8], signature: &[u8]| {
        verify_typed_signature(
            scheme,
            bump,
            public_key,
            signature,
            &key.address(),
            &message,
        )
    };
    let ml = SignatureScheme::MlDsa44;
    assert!(verify(ml, &[key.bump()], key.public_key(), &signature));
    assert!(!verify(ml, &[], key.public_key(), &signature));
    assert!(!verify(ml, &[key.bump(), 0], key.public_key(), &signature));
    assert!(!verify(
        ml,
        &[key.bump()],
        &key.public_key()[..1311],
        &signature
    ));
    assert!(!verify(
        ml,
        &[key.bump()],
        key.public_key(),
        &signature[..2419]
    ));
    assert!(!verify(
        SignatureScheme::Ed25519,
        &[key.bump()],
        key.public_key(),
        &signature
    ));

    let ed = ed25519(1);
    let message = golden_bytes(ed.pubkey());
    let signature = ed.sign_message(&message);
    let verify = |bump: &[u8], public_key: &[u8], signature: &[u8]| {
        verify_typed_signature(
            SignatureScheme::Ed25519,
            bump,
            public_key,
            signature,
            &ed.pubkey(),
            &message,
        )
    };
    assert!(verify(&[], &[], signature.as_ref()));
    assert!(!verify(&[0], &[], signature.as_ref()));
    assert!(!verify(&[], ed.pubkey().as_ref(), signature.as_ref()));
    assert!(!verify(&[], &[], &signature.as_ref()[..63]));
}

// ---------------------------------------------------------------------------
// Keys

#[test]
fn key_derivation_is_the_proposals() {
    let seed: [u8; 32] = core::array::from_fn(|i| i as u8);

    // xi = sha256("solana-ml-dsa-44-key-derive-v1" || seed)
    let mut preimage = b"solana-ml-dsa-44-key-derive-v1".to_vec();
    preimage.extend_from_slice(&seed);
    assert_eq!(preimage.len(), 30 + 32);
    let xi: [u8; 32] = Sha256::digest(&preimage).into();
    assert_eq!(*derive_ml_dsa_44_xi(&seed), xi);
    assert_eq!(
        hex(&xi),
        "47d2ad5170ff3f2347201aafaf3f0897a63a2732f30c950f515a9c5f60b128b2"
    );

    // (public_key, private_key) = ML-DSA.KeyGen_internal(xi)
    let (public_key, private_key) = ml_dsa_44::KG::keygen_from_seed(&xi);
    let public_key = public_key.into_bytes();
    let key = MlDsa44Keypair::from_seed(&seed).unwrap();
    assert_eq!(*key.public_key(), public_key);
    assert_eq!(
        *MlDsa44Keypair::from_xi(&xi).unwrap().public_key(),
        public_key
    );

    // Pinned. The same seed gives OpenSSL 3.5 this key, and the address and
    // bump are those `fixtures/make-openssl-golden.py` works out in Python.
    // A change here moves every wallet's address.
    assert_eq!(
        hex(&sha256(&[&public_key])),
        "7b23206e4dcccb0e31ebf5983ea3690ef755e204341c8e726e7f8ec177869ca7"
    );
    assert_eq!(
        hex(key.address().as_ref()),
        "8b5300a23aec96a0df6a53d89db6eafad19d072fea3fac64fc8a87281a1f4fc7"
    );
    assert_eq!(key.bump(), 253);

    // The seed is not xi itself, and the domain is part of it.
    assert_ne!(
        *MlDsa44Keypair::from_xi(&seed).unwrap().public_key(),
        public_key
    );
    assert_ne!(sha256(&[&seed]), xi);

    // What this key signs verifies under the key made the independent way,
    // and the reverse.
    let message = golden_bytes(key.address());
    let signature = key.sign_message(&message).unwrap();
    assert!(independent_ml_dsa_verify(&public_key, &message, &signature));
    let theirs = private_key.try_sign(&message, &[]).unwrap();
    assert!(verifies_for(
        key.address(),
        TypedSignature::new_ml_dsa_44(key.bump(), public_key, theirs)
    ));
}

#[test]
fn a_key_that_exists_already_is_imported_from_its_expanded_bytes() {
    // A key derived some other way, as Airlock's Vector wallets derive
    // theirs: KeyGen_internal over 32 bytes that are not this proposal's xi.
    let other_seed = [0x42u8; 32];
    let (public_key, private_key) = ml_dsa_44::KG::keygen_from_seed(&other_seed);
    let public_key = public_key.into_bytes();
    let expanded = private_key.clone().into_bytes();
    assert_eq!(expanded.len(), 2560);

    let imported = MlDsa44Keypair::from_expanded_bytes(&expanded, &public_key).unwrap();
    assert_eq!(*imported.public_key(), public_key);
    let (address, bump) = find_typed_signer_address(SignatureScheme::MlDsa44, &public_key).unwrap();
    assert_eq!((imported.address(), imported.bump()), (address, bump));
    assert_eq!(
        Address::new_from_array(independent_address(1, &public_key, bump).unwrap()),
        address
    );
    // It is the key the same 32 bytes make as xi, and not the key the
    // proposal's derivation makes of them.
    let from_xi = MlDsa44Keypair::from_xi(&other_seed).unwrap();
    assert_eq!(from_xi.public_key(), imported.public_key());
    assert_ne!(
        MlDsa44Keypair::from_seed(&other_seed).unwrap().public_key(),
        imported.public_key()
    );

    // Both sign a transaction that verifies, for each other's address too.
    let (message, by_hand) = golden_message(imported.address(), None);
    for signer in [&imported, &from_xi] {
        let transaction = Transaction::try_new(message.clone(), &[signer]).unwrap();
        assert!(transaction.verify());
        let entry = ml_dsa_entry(&transaction.signatures[0]);
        assert!(independent_ml_dsa_verify(
            &public_key,
            &by_hand,
            &entry.signature
        ));
    }

    // The public key must be the private key's.
    let other_public = *ml_dsa(1).public_key();
    assert_eq!(
        MlDsa44Keypair::from_expanded_bytes(&expanded, &other_public).unwrap_err(),
        Error::InvalidKey("the public key is not the private key's")
    );
    let mut flipped = public_key;
    flipped[100] ^= 1;
    assert!(MlDsa44Keypair::from_expanded_bytes(&expanded, &flipped).is_err());
    // And the private key bytes a private key.
    assert!(MlDsa44Keypair::from_expanded_bytes(&[0xFF; 2560], &public_key).is_err());
    let mut damaged = expanded;
    damaged[0] ^= 1; // rho, which the public key shares
    assert!(MlDsa44Keypair::from_expanded_bytes(&damaged, &public_key).is_err());
}

#[test]
fn debug_shows_no_key_material() {
    let seed = [0x11u8; 32];
    let key = MlDsa44Keypair::from_seed(&seed).unwrap();
    let shown = format!("{key:?}");
    assert!(shown.contains(&key.address().to_string()), "{shown}");
    assert!(shown.len() < 200, "{shown}");
    assert!(!shown.contains("private"), "{shown}");
    assert!(!shown.contains("17, 17, 17"), "{shown}");

    // An entry's debug form names its signer, not its kilobytes.
    let entry = key.try_sign_typed_message(b"message").unwrap();
    let shown = format!("{entry:?}");
    assert!(shown.contains(&key.address().to_string()), "{shown}");
    assert!(shown.len() < 200, "{shown}");
}

#[test]
fn every_sdk_signer_is_an_ed25519_typed_signer() {
    let keypair = ed25519(1);
    let message = b"the bytes of a message";
    assert_eq!(TypedSigner::scheme(&keypair), SignatureScheme::Ed25519);
    assert_eq!(TypedSigner::try_address(&keypair), Ok(keypair.pubkey()));
    assert_eq!(TypedSigner::address(&keypair), keypair.pubkey());
    assert_eq!(
        keypair.try_description(),
        Ok(SignerDescription::Ed25519(keypair.pubkey()))
    );
    assert_eq!(
        keypair.try_sign_typed_message(message),
        Ok(TypedSignature::Ed25519(keypair.sign_message(message)))
    );
    // Behind a `dyn Signer`, a reference or a box too.
    let boxed: Box<dyn Signer> = Box::new(ed25519(1));
    assert_eq!(boxed.try_address(), Ok(keypair.pubkey()));
    let typed: &dyn TypedSigner = &boxed;
    assert_eq!(
        typed.try_sign_typed_message(message),
        Ok(TypedSignature::Ed25519(keypair.sign_message(message)))
    );

    let ml = ml_dsa(1);
    let typed: &dyn TypedSigner = &ml;
    assert_eq!(typed.scheme(), SignatureScheme::MlDsa44);
    assert_eq!(typed.try_address(), Ok(ml.address()));
    assert_eq!(typed.address(), ml.address());
    assert_eq!(typed.try_description(), Ok(ml.description()));
}

/// Airlock's Vector wallets sign `b"vector:" || digest` (39 bytes) with the
/// same kind of key, and may hold the very key a typed signer uses. No such
/// message is a v2 message, and no v2 message is one of those.
#[test]
fn a_v2_message_is_never_a_vector_message() {
    // The smallest message v1's rules allow: one signer, no instruction.
    let smallest = Message::new(
        MessageHeader {
            num_required_signatures: 1,
            num_readonly_signed_accounts: 0,
            num_readonly_unsigned_accounts: 0,
        },
        TransactionConfig::empty(),
        Hash::default(),
        vec![Address::new_from_array([1; 32])],
        vec![],
    );
    assert_eq!(smallest.validate(), Ok(()));
    let bytes = smallest.serialize();
    // The version byte, 41 bytes of fixed header and one address.
    assert_eq!(bytes.len(), 1 + 41 + 32);
    assert!(bytes.len() > 39);
    assert_eq!(bytes[0], 0x82);
    // With no address at all it is 42 bytes, still longer, and not valid.
    let mut none = smallest.clone();
    none.account_keys.clear();
    assert_eq!(none.serialize().len(), 42);
    assert!(none.validate().is_err());

    let mut vector = b"vector:".to_vec();
    vector.extend_from_slice(&[0x82; 32]);
    assert_eq!(vector.len(), 39);
    assert_ne!(vector[0], 0x82);
    assert_eq!(vector[0], b'v');
    assert_eq!(
        Message::deserialize(&vector),
        Err(Error::InvalidVersion(Some(b'v')))
    );

    // So a signature a Vector wallet made is not a transaction's: here, the
    // key's signature over a Vector message, offered for a transaction.
    let key = ml_dsa(1);
    let signature = key.sign_message(&vector).unwrap();
    assert!(independent_ml_dsa_verify(
        key.public_key(),
        &vector,
        &signature
    ));
    assert!(!verifies_for(
        key.address(),
        TypedSignature::new_ml_dsa_44(key.bump(), *key.public_key(), signature)
    ));
}

// ---------------------------------------------------------------------------
// Signing in parts

#[test]
fn try_new_takes_exactly_the_required_signers() {
    let payer = ml_dsa(1);
    let second = ed25519(2);
    let stranger = ed25519(3);
    let other_ml = ml_dsa(4);
    let (message, _) = golden_message(payer.address(), Some(second.pubkey()));

    assert_eq!(
        Transaction::try_new(message.clone(), &[&payer]),
        Err(SignerError::NotEnoughSigners)
    );
    assert_eq!(
        Transaction::try_new(message.clone(), &[&payer, &second, &stranger]),
        Err(SignerError::TooManySigners)
    );
    assert_eq!(
        Transaction::try_new(message.clone(), &[&payer, &payer]),
        Err(SignerError::KeypairPubkeyMismatch)
    );
    assert_eq!(
        Transaction::try_new(message.clone(), &[&payer, &stranger]),
        Err(SignerError::KeypairPubkeyMismatch)
    );
    assert_eq!(
        Transaction::try_new(message.clone(), &[&other_ml, &second]),
        Err(SignerError::KeypairPubkeyMismatch)
    );
    // The same key at another bump is another signer.
    let (_, other_bump) = other_bumps(payer.public_key(), payer.bump());
    let moved = ml_dsa(1).with_bump(other_bump).unwrap();
    assert_eq!(
        Transaction::try_new(message.clone(), &[&moved, &second]),
        Err(SignerError::KeypairPubkeyMismatch)
    );

    let mut invalid = message.clone();
    invalid.header.num_required_signatures = 9;
    assert!(matches!(
        Transaction::try_new(invalid, &[&payer, &second]),
        Err(SignerError::InvalidInput(_))
    ));

    assert!(Transaction::try_new(message, &[&second, &payer])
        .unwrap()
        .verify());
}

#[test]
fn an_unsigned_transaction_has_its_final_length() {
    let payer = ml_dsa(1);
    let second = ed25519(2);
    let (message, by_hand) = golden_message(payer.address(), Some(second.pubkey()));
    let signed = Transaction::try_new(message.clone(), &[&payer, &second]).unwrap();
    let signed_wire = signed.serialize();

    let unsigned = Transaction::new_unsigned(message.clone(), &[payer.description()]).unwrap();
    assert!(!unsigned.is_signed());
    assert_eq!(unsigned.sanitize(), Ok(()));
    assert_eq!(unsigned.verify_with_results(), vec![false, false]);
    assert_eq!(unsigned.id(), signed.id());

    let wire = unsigned.serialize();
    assert_eq!(wire.len(), signed_wire.len());
    assert_eq!(wire.len(), by_hand.len() + 3734 + 65);

    // By hand: the message, then the ML-DSA-44 entry with its bump and key
    // and 2,420 zero bytes, then an Ed25519 entry of 64 zero bytes.
    let mut expected = by_hand.clone();
    expected.push(0x01);
    expected.push(payer.bump());
    expected.extend_from_slice(payer.public_key());
    expected.extend_from_slice(&[0u8; 2420]);
    expected.push(0x00);
    expected.extend_from_slice(&[0u8; 64]);
    assert_eq!(wire, expected);
    assert_eq!(Transaction::deserialize(&wire), Ok(unsigned.clone()));

    let view = TransactionView::try_new(&wire).unwrap();
    assert!(!view.is_signed(0) && !view.is_signed(1));
    assert!(!view.is_signed(2));
    assert_eq!(view.verify_with_results(), vec![false, false]);

    // An Ed25519 description may be given, and changes nothing.
    assert_eq!(
        Transaction::new_unsigned(
            message.clone(),
            &[
                SignerDescription::Ed25519(second.pubkey()),
                payer.try_description().unwrap()
            ]
        ),
        Ok(unsigned)
    );

    // The typed signer must be described: its entry's length depends on it,
    // and an Ed25519 entry could never be signed for its address.
    assert_eq!(
        Transaction::new_unsigned(message.clone(), &[]),
        Err(Error::MissingSignerDescription(payer.address()))
    );
    // A description of a key that does not sign is a mistake.
    let stranger = ml_dsa(3);
    assert_eq!(
        Transaction::new_unsigned(
            message.clone(),
            &[payer.description(), stranger.description()]
        ),
        Err(Error::SignerNotFound(stranger.address()))
    );
    assert_eq!(
        Transaction::new_unsigned(
            message,
            &[
                payer.description(),
                SignerDescription::Ed25519(ed25519(9).pubkey())
            ]
        ),
        Err(Error::SignerNotFound(ed25519(9).pubkey()))
    );

    // With Ed25519 signers alone nothing needs describing.
    let (message, by_hand) = golden_message(ed25519(1).pubkey(), Some(second.pubkey()));
    let unsigned = Transaction::new_unsigned(message, &[]).unwrap();
    let mut expected = by_hand;
    expected.extend_from_slice(&[0u8; 130]);
    assert_eq!(unsigned.serialize(), expected);
}

#[test]
fn signing_in_any_order_gives_the_same_transaction() {
    let payer = ml_dsa(1);
    let second = ed25519(2);
    let (message, by_hand) = golden_message(payer.address(), Some(second.pubkey()));
    let reference = Transaction::try_new(message.clone(), &[&payer, &second]).unwrap();
    let reference_wire = reference.serialize();
    let ml_signature = by_hand.len() + 1314..by_hand.len() + 3734;

    // Everything but the randomized ML-DSA signature is byte for byte what
    // `try_new` wrote, and that signature verifies.
    let same_as_reference = |wire: &[u8]| {
        assert_eq!(wire.len(), reference_wire.len());
        assert_eq!(
            wire[..ml_signature.start],
            reference_wire[..ml_signature.start]
        );
        assert_eq!(wire[ml_signature.end..], reference_wire[ml_signature.end..]);
        assert!(independent_ml_dsa_verify(
            payer.public_key(),
            &by_hand,
            &wire[ml_signature.clone()]
        ));
        let read = Transaction::deserialize(wire).unwrap();
        assert_eq!(read.sanitize(), Ok(()));
        assert_eq!(read.verify_with_results(), vec![true, true]);
        assert!(read.is_signed());
        assert_eq!(read.id(), reference.id());
    };
    same_as_reference(&reference_wire);

    let orders: [[&dyn TypedSigner; 2]; 2] = [[&payer, &second], [&second, &payer]];
    for order in orders {
        // On the transaction.
        let mut transaction =
            Transaction::new_unsigned(message.clone(), &[payer.description()]).unwrap();
        transaction.try_partial_sign(&[order[0]]).unwrap();
        assert!(!transaction.is_signed());
        assert!(!transaction.verify());
        let first_index = transaction.signer_index(&order[0].address()).unwrap();
        let mut expected = vec![false, false];
        expected[first_index] = true;
        assert_eq!(transaction.verify_with_results(), expected);
        transaction.try_partial_sign(&[order[1]]).unwrap();
        same_as_reference(&transaction.serialize());

        // On the bytes, in place.
        let mut wire = Transaction::new_unsigned(message.clone(), &[payer.description()])
            .unwrap()
            .serialize();
        let signed_bytes = TransactionView::try_new(&wire)
            .unwrap()
            .message_data()
            .to_vec();
        assert_eq!(signed_bytes, by_hand);
        for signer in order {
            let signature = signer.try_sign_typed_message(&signed_bytes).unwrap();
            write_signature(&mut wire, &signer.address(), &signature).unwrap();
            let view = TransactionView::try_new(&wire).unwrap();
            let index = view.signer_index(&signer.address()).unwrap();
            assert!(view.is_signed(index) && view.verify_entry(index));
        }
        same_as_reference(&wire);

        // With signatures that came back from elsewhere.
        let mut transaction =
            Transaction::new_unsigned(message.clone(), &[payer.description()]).unwrap();
        for signer in order {
            let signature = signer.try_sign_typed_message(&by_hand).unwrap();
            transaction
                .replace_signature(&signer.address(), signature)
                .unwrap();
        }
        same_as_reference(&transaction.serialize());
    }

    // Both at once, and signing again over a signed entry.
    let mut transaction = Transaction::new_unsigned(message, &[payer.description()]).unwrap();
    transaction.try_partial_sign(&[&second, &payer]).unwrap();
    same_as_reference(&transaction.serialize());
    transaction.try_partial_sign(&[&payer]).unwrap();
    same_as_reference(&transaction.serialize());
}

#[test]
fn a_signature_goes_only_into_its_own_signers_entry() {
    let payer = ml_dsa(1);
    let second = ed25519(2);
    let stranger = ed25519(3);
    let other_ml = ml_dsa(4);
    let (message, by_hand) = golden_message(payer.address(), Some(second.pubkey()));
    let unsigned = Transaction::new_unsigned(message, &[payer.description()]).unwrap();
    let unsigned_wire = unsigned.serialize();

    let ml_signature = payer.try_sign_typed_message(&by_hand).unwrap();
    let ed_signature = second.try_sign_typed_message(&by_hand).unwrap();
    let other_ml_signature = other_ml.try_sign_typed_message(&by_hand).unwrap();
    let (_, other_bump) = other_bumps(payer.public_key(), payer.bump());
    let moved_signature = ml_dsa(1)
        .with_bump(other_bump)
        .unwrap()
        .try_sign_typed_message(&by_hand)
        .unwrap();

    let refused: [(Address, &TypedSignature, Error); 7] = [
        // Not a signer of the transaction.
        (
            stranger.pubkey(),
            &ed_signature,
            Error::SignerNotFound(stranger.pubkey()),
        ),
        (
            other_ml.address(),
            &other_ml_signature,
            Error::SignerNotFound(other_ml.address()),
        ),
        // The other scheme's entry.
        (
            payer.address(),
            &ed_signature,
            Error::SignerMismatch(payer.address()),
        ),
        (
            second.pubkey(),
            &ml_signature,
            Error::SignerMismatch(second.pubkey()),
        ),
        // Another key's entry, and this key's at another bump.
        (
            payer.address(),
            &other_ml_signature,
            Error::SignerMismatch(payer.address()),
        ),
        (
            payer.address(),
            &moved_signature,
            Error::SignerMismatch(payer.address()),
        ),
        (
            second.pubkey(),
            &other_ml_signature,
            Error::SignerMismatch(second.pubkey()),
        ),
    ];
    for (address, signature, error) in refused {
        let mut wire = unsigned_wire.clone();
        assert_eq!(
            write_signature(&mut wire, &address, signature),
            Err(error.clone())
        );
        assert_eq!(wire, unsigned_wire, "a refused signature changed the bytes");

        let mut transaction = unsigned.clone();
        assert_eq!(
            transaction.replace_signature(&address, signature.clone()),
            Err(error)
        );
        assert_eq!(transaction, unsigned);
    }

    // A signer that does not sign this transaction signs none of it.
    let mut transaction = unsigned.clone();
    let attempts: [&[&dyn TypedSigner]; 3] =
        [&[&stranger], &[&second, &other_ml], &[&payer, &stranger]];
    for signers in attempts {
        assert_eq!(
            transaction.try_partial_sign(signers),
            Err(SignerError::KeypairPubkeyMismatch)
        );
        assert_eq!(transaction, unsigned);
    }
    // And a transaction without its entries is not signed in parts.
    let mut bare = unsigned.clone();
    bare.signatures.pop();
    assert!(matches!(
        bare.try_partial_sign(&[&payer]),
        Err(SignerError::InvalidInput(_))
    ));

    // Writing into bytes that are not a transaction fails as reading does.
    let mut short = unsigned_wire[..unsigned_wire.len() - 1].to_vec();
    assert_eq!(
        write_signature(&mut short, &second.pubkey(), &ed_signature),
        Err(Error::SignaturesTruncated(1))
    );

    assert_eq!(
        unsigned.signature_of(&payer.address()),
        Some(&unsigned.signatures[0])
    );
    assert_eq!(
        unsigned.signature_of(&second.pubkey()),
        Some(&unsigned.signatures[1])
    );
    assert_eq!(unsigned.signature_of(&stranger.pubkey()), None);
    assert_eq!(unsigned.signer_keys(), [payer.address(), second.pubkey()]);
}

// ---------------------------------------------------------------------------
// The bytes-level view

#[test]
fn the_view_finds_every_field_without_copying_it() {
    let payer = ed25519(1);
    let second = ml_dsa(2);
    let (message, by_hand) = golden_message(payer.pubkey(), Some(second.address()));
    let transaction = Transaction::try_new(message, &[&payer, &second]).unwrap();
    let wire = transaction.serialize();
    let view = TransactionView::try_new(&wire).unwrap();
    let m = by_hand.len();

    assert_eq!(view.wire(), wire);
    assert_eq!(view.message_len(), m);
    assert_eq!(view.num_addresses(), 4);
    assert_eq!(
        view.entries(),
        [
            SignatureEntry {
                offset: m,
                scheme: SignatureScheme::Ed25519,
                len: 65,
                bump: m + 1..m + 1,
                public_key: m + 1..m + 1,
                signature: m + 1..m + 65,
            },
            SignatureEntry {
                offset: m + 65,
                scheme: SignatureScheme::MlDsa44,
                len: 3734,
                bump: m + 66..m + 67,
                public_key: m + 67..m + 67 + 1312,
                signature: m + 67 + 1312..m + 65 + 3734,
            },
        ]
    );
    assert_eq!(view.entries()[1].range(), m + 65..wire.len());
    assert_eq!(view.entries()[1].signature.end, wire.len());

    // The accessors are slices of the wire itself.
    assert_eq!(view.bump(0), Some(&[][..]));
    assert_eq!(view.public_key(0), Some(&[][..]));
    assert_eq!(
        view.signature(0).unwrap(),
        payer.sign_message(&by_hand).as_ref()
    );
    assert_eq!(view.bump(1), Some(&[second.bump()][..]));
    assert_eq!(view.public_key(1).unwrap(), second.public_key());
    let public_key = view.public_key(1).unwrap();
    assert!(core::ptr::eq(public_key.as_ptr(), wire[m + 67..].as_ptr()));
    assert_eq!(view.signature(1).unwrap().len(), 2420);
    assert_eq!(
        (view.bump(2), view.public_key(2), view.signature(2)),
        (None, None, None)
    );

    assert_eq!(view.address(0), Some(payer.pubkey()));
    assert_eq!(view.address(1), Some(second.address()));
    assert_eq!(view.address(2), Some(Address::new_from_array(DESTINATION)));
    assert_eq!(view.address(3), Some(Address::new_from_array(PROGRAM)));
    assert_eq!(view.address(4), None);
    assert_eq!(view.signer_index(&payer.pubkey()), Some(0));
    assert_eq!(view.signer_index(&second.address()), Some(1));
    // An address of the message that does not sign has no entry.
    assert_eq!(
        view.signer_index(&Address::new_from_array(DESTINATION)),
        None
    );

    assert_eq!(view.verify_with_results(), vec![true, true]);
    assert!(!view.verify_entry(2));
    assert_eq!(view.id(), transaction.id());
}

// ---------------------------------------------------------------------------
// The transaction id

#[test]
fn the_provisional_id_is_the_hash_of_the_message() {
    let payer = ml_dsa(1);
    let (message, by_hand) = golden_message(payer.address(), None);
    let transaction = Transaction::try_new(message.clone(), &[&payer]).unwrap();
    let id = transaction.id();
    assert_eq!(id.to_bytes(), sha256(&[&by_hand]));
    assert_eq!(id, TransactionId::of_message(&by_hand));
    assert_eq!(id.as_bytes(), &sha256(&[&by_hand]));

    // 64 lowercase hexadecimal digits.
    let text = id.to_string();
    assert_eq!(text, hex(&sha256(&[&by_hand])));
    assert_eq!(text.len(), 64);
    assert!(text
        .bytes()
        .all(|c| c.is_ascii_digit() || (b'a'..=b'f').contains(&c)));
    assert_eq!(text.parse::<TransactionId>(), Ok(id));
    assert_eq!(text.to_uppercase().parse::<TransactionId>(), Ok(id));
    assert_eq!(format!("{id:?}"), format!("TransactionId({text})"));
    for bad in [
        "",
        "82",
        &text[1..],
        &format!("{text}0"),
        &format!("{}g", &text[1..]),
    ] {
        assert_eq!(
            bad.parse::<TransactionId>(),
            Err(Error::InvalidTransactionId)
        );
    }
    assert_eq!(
        "+f".repeat(32).parse::<TransactionId>(),
        Err(Error::InvalidTransactionId)
    );

    // It names the message, not a signature: the same before signing, and
    // for a second, different, valid signature of the same transaction.
    let unsigned = Transaction::new_unsigned(message.clone(), &[payer.description()]).unwrap();
    assert_eq!(unsigned.id(), id);
    let again = Transaction::try_new(message.clone(), &[&payer]).unwrap();
    assert_ne!(again.serialize(), transaction.serialize());
    assert!(again.verify() && transaction.verify());
    assert_eq!(again.id(), id);

    // Another message, another id. The same fields as a v1 message too.
    let mut other = message.clone();
    other.lifetime_specifier = Hash::new_from_array([0xAC; 32]);
    assert_ne!(
        Transaction::new_unsigned(other, &[payer.description()])
            .unwrap()
            .id(),
        id
    );
    assert_ne!(sha256(&[&message.as_v1().serialize()]), id.to_bytes());

    // Pinned for the golden Ed25519 transaction.
    let (message, _) = golden_message(ed25519(1).pubkey(), None);
    assert_eq!(
        Transaction::new_unsigned(message, &[])
            .unwrap()
            .id()
            .to_string(),
        "4bff38f3c4ff3d8b0b8df9e69e930112d1b86ba912dd7cc007a4014c4c1d17ff"
    );
}

// ---------------------------------------------------------------------------
// Durable nonces

#[test]
fn uses_durable_nonce_reads_the_first_instruction() {
    let payer = ml_dsa(1);
    let nonce = Address::new_from_array([0x4E; 32]);
    let advance = Instruction::new_with_bytes(
        system_program::ID,
        &[4, 0, 0, 0],
        vec![
            AccountMeta::new(nonce, false),
            AccountMeta::new_readonly(payer.address(), true),
        ],
    );
    let other = Instruction::new_with_bytes(
        Address::new_from_array(PROGRAM),
        &[4, 0, 0, 0],
        vec![AccountMeta::new(payer.address(), true)],
    );
    let transfer = Instruction::new_with_bytes(
        system_program::ID,
        &[2, 0, 0, 0, 1, 0, 0, 0, 0, 0, 0, 0],
        vec![
            AccountMeta::new(payer.address(), true),
            AccountMeta::new(nonce, false),
        ],
    );
    let uses = |instructions: &[Instruction]| {
        let message =
            Message::try_compile(&payer.address(), instructions, Hash::default()).unwrap();
        Transaction::new_unsigned(message, &[payer.description()])
            .unwrap()
            .uses_durable_nonce()
    };
    assert!(uses(&[advance.clone(), other.clone()]));
    assert!(uses(std::slice::from_ref(&advance)));
    assert!(!uses(&[other.clone(), advance]));
    assert!(!uses(&[other]));
    assert!(!uses(&[transfer]));
    assert!(!uses(&[]));
}
