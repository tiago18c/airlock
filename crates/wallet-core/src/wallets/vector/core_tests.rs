//! What `wallets/vector` writes out by hand, held to the program's client
//! crates: `vector-signer`, `vector-interface` and each scheme's SDK, at the
//! revisions our forks pin, under our program and verifier IDs.

use super::*;
use crate::fixtures::pk;
use crate::ids::SYSTEM_PROGRAM_ID;
use crate::keys::{KeypairSigner, WalletSigner};
use solana_instruction::Instruction;

#[test]
fn the_program_and_verifiers_are_our_deployment() {
    assert_eq!(
        PROGRAM_ID.to_string(),
        "DbtwJUKgyCDmYds6k1137Pq28hX9g12LtfCWLkDHAzib"
    );
    let deployed = [
        (
            SchemeId::Ed25519,
            "HDNyTFV8Z7UKeyDiYbPGtcZu6GcpnXyhVvgDJ3tdvnEM",
        ),
        (
            SchemeId::Falcon512,
            "BaBGKiGZxNxfSfeRTFHyYWh15m11bqEj4Dj6eRhhFqfU",
        ),
        (
            SchemeId::MlDsa44,
            "6LoEpAAt7gL7o3QznFTBeCSAhMLWWhUShPsfvy1QjhFh",
        ),
        (
            SchemeId::Xmss,
            "8g1iFffdk1rijdWT6dCTbnAdzB3FSc3bzeLAiUKcTrEp",
        ),
        (
            SchemeId::Mayo2,
            "FcSXVKRrNtx9VNKjUrk8JtFxLQGwqSnTFT74KTiEUAPq",
        ),
    ];
    assert_eq!(deployed.len(), SchemeId::ALL.len());
    for (scheme, verifier) in deployed {
        assert_eq!(scheme.verifier().to_string(), verifier, "{scheme:?}");
        assert_eq!(SchemeId::from_verifier(&scheme.verifier()), Some(scheme));
    }
    // The program, and the Winternitz verifier the app dropped, are none of
    // its schemes.
    let winternitz = Pubkey::from_str_const("4eXpvxRmPvGYrnMaLTvtr5jX4YNNTeqgMGqjwtBqwZvc");
    for dropped in [winternitz, PROGRAM_ID] {
        assert_eq!(SchemeId::from_verifier(&dropped), None);
    }
}

#[test]
fn the_layout_is_the_crates() {
    assert_eq!(HEADER_LEN, vector_signer::VectorAccount::HEADER_LEN);
    assert_eq!(HEADER_LEN, vector_interface::IDENTITY);
    assert_eq!(VECTOR_SEED, vector_signer::VECTOR_SEED);
    assert_eq!(
        PASSTHROUGH_DISCRIMINATOR,
        vector_signer::VectorInstruction::Passthrough as u8
    );
    assert_eq!(
        INITIALIZE_DISCRIMINATOR,
        vector_signer::VectorInstruction::Initialize as u8
    );
    assert_eq!(ADVANCE_DISCRIMINATOR, 0);
    assert_eq!(CLOSE_DISCRIMINATOR, 4);
    assert_eq!(MAX_PASSTHROUGH_SIGNERS, 16);
    assert_eq!(
        signed_message(&[3; 32]),
        vector_signer::signed(&[3; 32]),
        "what a key signs"
    );
    // An advance that never expires carries the slot the program reads as
    // none.
    let built = advance(
        &PENDING_MESSAGE,
        NEVER_EXPIRES,
        &[AdvanceEntry {
            scheme: SchemeId::Ed25519,
            account: crate::wallets::vector::address(
                &crate::wallets::vector::PROGRAM_ID,
                SchemeId::Ed25519,
                &[7; 32],
            )
            .unwrap(),
            next_key: &[],
            signature: &[0; 64],
        }],
    )
    .unwrap();
    assert_eq!(advance_valid_until(&built[1].data), Some(NEVER_EXPIRES));
}

#[test]
fn every_scheme_has_the_lengths_of_its_sdk() {
    let sdk = [
        (
            SchemeId::Ed25519,
            vector_ed25519::IDENTITY_LEN,
            vector_ed25519::IDENTITY_LEN,
            vector_ed25519::SIGNATURE_LEN,
        ),
        (
            SchemeId::Falcon512,
            vector_falcon512::PUBLIC_KEY_LEN,
            vector_falcon512::IDENTITY_LEN,
            vector_falcon512::SIGNATURE_LEN,
        ),
        (
            SchemeId::MlDsa44,
            vector_mldsa44::PUBLIC_KEY_LEN,
            vector_mldsa44::IDENTITY_LEN,
            vector_mldsa44::SIGNATURE_LEN,
        ),
        (
            SchemeId::Xmss,
            vector_xmss::PUBLIC_KEY_LEN,
            vector_xmss::IDENTITY_LEN,
            vector_xmss::SIGNATURE_LEN,
        ),
    ];
    for (scheme, key, identity, signature) in sdk {
        assert_eq!(scheme.key_len(), key, "{scheme:?}");
        assert_eq!(scheme.identity_len(), identity, "{scheme:?}");
        assert_eq!(scheme.signature_len(), signature, "{scheme:?}");
    }
}

/// The SDK's signer of `key` under `scheme`, which never signs: what the
/// crates say of its address and its `Initialize`s.
fn sdk_signer(scheme: SchemeId, key: &[u8]) -> vector_signer::VectorSigner<'static> {
    match scheme {
        SchemeId::Ed25519 => {
            vector_ed25519::signer(key.try_into().unwrap(), |_| Err("not here".into()))
        }
        SchemeId::Falcon512 => {
            vector_falcon512::signer(key.try_into().unwrap(), |_| Err("not here".into())).unwrap()
        }
        SchemeId::MlDsa44 => {
            vector_mldsa44::signer(key.try_into().unwrap(), |_| Err("not here".into()))
        }
        SchemeId::Xmss => vector_xmss::signer(
            key.try_into().unwrap(),
            &vector_xmss::identity(key.try_into().unwrap(), 1),
            |_| Err("not here".into()),
        ),
        SchemeId::Mayo2 => {
            vector_mayo2::signer(key.try_into().unwrap(), |_| Err("not here".into()))
        }
    }
}

fn key_of(scheme: SchemeId, falcon: &[u8]) -> Vec<u8> {
    match scheme {
        SchemeId::Falcon512 => falcon.to_vec(),
        SchemeId::Ed25519 => KeypairSigner::from_seed(&[7; 32])
            .unwrap()
            .pubkey()
            .to_bytes()
            .to_vec(),
        SchemeId::MlDsa44 | SchemeId::Xmss | SchemeId::Mayo2 => vec![7; scheme.key_len()],
    }
}

#[test]
fn every_address_is_the_one_the_sdk_signer_has() {
    let (falcon, _) = new_falcon512_authority();
    for scheme in SchemeId::ALL {
        let key = key_of(scheme, &falcon);
        let initial = initial_key(scheme, &key).unwrap();
        assert_eq!(initial.len(), scheme.initial_key_len(), "{scheme:?}");
        let signer = sdk_signer(scheme, &key);
        let account = address(&PROGRAM_ID, scheme, &key).unwrap();
        assert_eq!(account, signer.address(), "{scheme:?}");
        assert_eq!(
            account,
            vector_signer::find_vector_pda(&scheme.verifier(), &initial).0
        );
        assert_eq!(system_pda(&account), signer.system_address(), "{scheme:?}");
        assert_eq!(
            wallet_address(&PROGRAM_ID, scheme, &key).unwrap(),
            signer.system_address()
        );
    }
}

#[test]
fn the_initializes_are_the_sdks_in_count_and_bytes() {
    let (falcon, _) = new_falcon512_authority();
    let payer = pk(1);
    let counts: Vec<usize> = SchemeId::ALL
        .iter()
        .map(|scheme| scheme.initialize_count())
        .collect();
    assert_eq!(counts, [1, 1, 3, 1, 13]);
    for scheme in SchemeId::ALL {
        let key = key_of(scheme, &falcon);
        let ours = initialize(&payer, scheme, &key).unwrap();
        let theirs = sdk_signer(scheme, &key).initialize(&payer);
        assert_eq!(theirs.len(), scheme.initialize_count(), "{scheme:?}");
        assert_eq!(
            ours.iter().map(Vec::len).collect::<Vec<_>>(),
            scheme.initialize_transactions(None),
            "{scheme:?}"
        );
        assert_eq!(
            scheme.initialize_transactions(None).iter().sum::<usize>(),
            scheme.initialize_count()
        );
        assert_eq!(ours.concat(), theirs, "{scheme:?}");
        assert_eq!(theirs[0].accounts[2].pubkey, SYSTEM_PROGRAM_ID);
    }
}

#[test]
fn an_ml_dsa_identity_is_its_key_and_what_the_verifier_expands_it_to() {
    let key = vec![7; SchemeId::MlDsa44.key_len()];
    let identity = stored_identity(SchemeId::MlDsa44, &key).unwrap();
    assert_eq!(identity.len(), vector_mldsa44::IDENTITY_LEN);
    assert_eq!(&identity[..key.len()], key.as_slice());
    // Every other scheme stores what it is created with.
    let (falcon, _) = new_falcon512_authority();
    for scheme in [SchemeId::Ed25519, SchemeId::Falcon512, SchemeId::Xmss] {
        let key = key_of(scheme, &falcon);
        assert_eq!(
            stored_identity(scheme, &key).unwrap(),
            initial_key(scheme, &key).unwrap()
        );
    }
}

/// One signer of an advance: its scheme, its key, the nonce it signs over
/// and the next key its `Verify` names.
type Signer = (SchemeId, Vec<u8>, [u8; 32], Vec<u8>);

/// What the client crate's `prepare` builds for `signers`, each a scheme, a
/// key, a nonce and a next key, running `inner` as their system PDAs and
/// paid by `fee_payer`: the instructions with zero signatures, and the
/// message.
fn prepared_by_the_sdk(
    signers: &[Signer],
    fee_payer: &Pubkey,
    inner: &[Instruction],
    valid_until: Option<u64>,
) -> (Vec<Instruction>, [u8; 32]) {
    let mut sdk: Vec<_> = signers
        .iter()
        .map(|(scheme, key, _, next_key)| {
            let signer = sdk_signer(*scheme, key);
            if next_key.is_empty() {
                signer
            } else {
                signer.with_next_key(next_key)
            }
        })
        .collect();
    let approvals: Vec<_> = sdk
        .iter_mut()
        .zip(signers)
        .map(|(signer, (_, _, nonce, _))| signer.at(*nonce))
        .collect();
    let prepared = vector_signer::prepare(
        &approvals,
        fee_payer,
        inner,
        &vector_signer::Options {
            valid_until,
            ..vector_signer::Options::default()
        },
    )
    .unwrap();
    let message = prepared.message;
    let zeros: Vec<Vec<u8>> = signers
        .iter()
        .map(|(scheme, ..)| vec![0; scheme.signature_len()])
        .collect();
    (prepared.finish(&zeros).unwrap(), message)
}

#[test]
fn an_advance_and_its_passthrough_are_the_sdks_and_so_is_their_message() {
    let (falcon, _) = new_falcon512_authority();
    let fee_payer = pk(40);
    let signers: Vec<Signer> = SchemeId::ALL
        .iter()
        .enumerate()
        .map(|(at, &scheme)| {
            let key = key_of(scheme, &falcon);
            let next_key = if scheme.is_stateful() {
                xmss_next_key(&key, 1).unwrap()
            } else {
                vec![]
            };
            (scheme, key, [at as u8 + 1; 32], next_key)
        })
        .collect();
    // Each wallet sends a lamport from its address.
    let inner: Vec<Instruction> = signers
        .iter()
        .map(|(scheme, key, ..)| {
            let from = wallet_address(&PROGRAM_ID, *scheme, key).unwrap();
            solana_system_interface::instruction::transfer(&from, &pk(41), 1)
        })
        .collect();
    for valid_until in [Some(77), None] {
        let (theirs, message) = prepared_by_the_sdk(&signers, &fee_payer, &inner, valid_until);
        let zeros: Vec<Vec<u8>> = signers
            .iter()
            .map(|(scheme, ..)| vec![0; scheme.signature_len()])
            .collect();
        let entries: Vec<AdvanceEntry> = signers
            .iter()
            .zip(&zeros)
            .map(|((scheme, key, _, next_key), signature)| AdvanceEntry {
                scheme: *scheme,
                account: address(&PROGRAM_ID, *scheme, key).unwrap(),
                next_key,
                signature,
            })
            .collect();
        let mut ours = advance(&message, valid_until.unwrap_or(NEVER_EXPIRES), &entries).unwrap();
        let accounts: Vec<Pubkey> = signers
            .iter()
            .map(|(scheme, key, ..)| address(&PROGRAM_ID, *scheme, key).unwrap())
            .collect();
        ours.push(multi_passthrough(&accounts, &inner).unwrap());
        assert_eq!(ours, theirs);
        let nonces: Vec<[u8; 32]> = signers.iter().map(|(_, _, nonce, _)| *nonce).collect();
        assert_eq!(
            advance_message(&ours, &fee_payer, &nonces).unwrap(),
            message
        );
    }
}

#[test]
fn a_close_and_a_withdraw_are_the_sdks_run_as_the_account() {
    let key = key_of(SchemeId::Ed25519, &[]);
    let account = address(&PROGRAM_ID, SchemeId::Ed25519, &key).unwrap();
    let receiver = pk(5);
    assert_eq!(
        withdraw(SchemeId::Ed25519, &key, &receiver, 9).unwrap(),
        vector_signer::create_withdraw_instruction(&account, &receiver, 9)
    );
    let close_it = close(&account, &receiver);
    assert_eq!(
        close_it,
        vector_signer::create_close_instruction(&account, &receiver)
    );
    // Run as the account, as the client crate runs it.
    let nonce = [3; 32];
    let signers = [(SchemeId::Ed25519, key.clone(), nonce, vec![])];
    let (theirs, message) =
        prepared_by_the_sdk(&signers, &pk(6), std::slice::from_ref(&close_it), None);
    let mut ours = advance(
        &message,
        NEVER_EXPIRES,
        &[AdvanceEntry {
            scheme: SchemeId::Ed25519,
            account: crate::wallets::vector::address(
                &crate::wallets::vector::PROGRAM_ID,
                SchemeId::Ed25519,
                &key,
            )
            .unwrap(),
            next_key: &[],
            signature: &[0; 64],
        }],
    )
    .unwrap();
    ours.push(account_passthrough(account, &[close_it]).unwrap());
    assert_eq!(ours, theirs);
}
