//! The schemes' sizes and addresses, an account read back, a `Passthrough`
//! read back, and every key this app makes signing what its verifier checks.
//! The addresses pinned here are this build's, under our program and
//! verifier IDs; `digest_tests` holds them to the fork's published vectors
//! and `core_tests` to its client crate.

use super::*;
use crate::chain::RawAccount;
use crate::fixtures::pk;
use crate::keys::{KeypairSigner, WalletSigner};
use solana_instruction::{AccountMeta, Instruction};

const SYSVAR: Pubkey = solana_sdk_ids::sysvar::instructions::ID;

fn key_of(scheme: SchemeId) -> Vec<u8> {
    vec![7; scheme.key_len()]
}

/// A complete account of `scheme`, as `Initialize` leaves it.
fn account(scheme: SchemeId, identity: &[u8]) -> RawAccount {
    let mut data = vec![0u8; scheme.account_len()];
    data[..32].copy_from_slice(&[5; 32]);
    data[32..64].copy_from_slice(&seed(scheme, identity));
    data[64..96].copy_from_slice(scheme.verifier().as_ref());
    data[96..104].copy_from_slice(&42u64.to_le_bytes());
    data[104] = 254;
    data[105] = 253;
    data[HEADER_LEN..].copy_from_slice(identity);
    RawAccount {
        lamports: 1,
        data,
        owner: PROGRAM_ID,
        executable: false,
        rent_epoch: 0,
    }
}

#[test]
fn every_scheme_has_the_sizes_its_verifier_gives_it() {
    // (scheme, key, identity, signature, Verify data, account)
    let reference = [
        (SchemeId::Ed25519, 32, 32, 64, 65, 144),
        (SchemeId::Falcon512, 897, 1024, 666, 667, 1136),
        (SchemeId::MlDsa44, 1312, 20_544, 2420, 2421, 20_656),
        (SchemeId::Winternitz, 41, 41, 849, 891, 153),
        (SchemeId::Xmss, 41, 45, 1037, 1083, 157),
    ];
    assert_eq!(reference.len(), SchemeId::ALL.len());
    for (scheme, key, identity, signature, verify, account) in reference {
        assert_eq!(scheme.key_len(), key, "{scheme:?}");
        assert_eq!(scheme.identity_len(), identity, "{scheme:?}");
        assert_eq!(scheme.signature_len(), signature, "{scheme:?}");
        assert_eq!(scheme.verify_len(), verify, "{scheme:?}");
        assert_eq!(scheme.account_len(), account, "{scheme:?}");
        assert_eq!(
            scheme.next_key_len(),
            if scheme.is_stateful() { identity } else { 0 }
        );
    }
    // The signatures of the fork's vectors are as long.
    let fixture = super::digest_tests::Fixture::load();
    for (scheme, _, signer) in fixture.known() {
        assert_eq!(
            super::digest_tests::Fixture::hex(&signer["signature"]).len(),
            scheme.signature_len(),
            "{scheme:?}"
        );
    }
}

#[test]
fn an_address_is_this_builds_under_our_program_and_verifiers() {
    // Printed by this code at the pinned revision (the same as the crate's
    // `find_vector_pda`, which `core_tests` checks). A change here is a
    // change of every account's address.
    let reference = [
        (
            SchemeId::Ed25519,
            "3ZXyENeiShx6q9Lfv8rn5hqywKhfV7JdgasmmEpcGXKE",
        ),
        (
            SchemeId::MlDsa44,
            "8bxknj1c2bvC8Lxc743jx4RDNvr5WhKYEnYcU3hcvRv3",
        ),
        (
            SchemeId::Winternitz,
            "9bwjVeZUXQbEF42ywb7hg9jwmpSy6D18G6S7HGwJQjrD",
        ),
        (
            SchemeId::Xmss,
            "BSADqmnzzk7QNHMGMYcKAfxeYHrykvXghA13Fi9xHYBB",
        ),
    ];
    for (scheme, at) in reference {
        assert_eq!(
            address(&PROGRAM_ID, scheme, &key_of(scheme))
                .unwrap()
                .to_string(),
            at,
            "{scheme:?}"
        );
    }
}

#[test]
fn an_address_belongs_to_one_key_one_verifier_and_one_program() {
    let key = [7u8; 41];
    let here = address(&PROGRAM_ID, SchemeId::Winternitz, &key).unwrap();
    assert_ne!(
        here,
        address(&PROGRAM_ID, SchemeId::Winternitz, &[8; 41]).unwrap()
    );
    // The same bytes under another verifier.
    assert_ne!(here, address(&PROGRAM_ID, SchemeId::Xmss, &key).unwrap());
    assert_ne!(here, address(&pk(1), SchemeId::Winternitz, &key).unwrap());
    // A key of the wrong length is refused, not hashed into some address.
    assert_eq!(
        address(&PROGRAM_ID, SchemeId::Ed25519, &key),
        Err(VectorError::KeyLength {
            scheme: "Ed25519",
            expected: 32,
            found: 41
        })
    );
    // An XMSS account is named by its first key at leaf 0.
    assert_eq!(
        address(&PROGRAM_ID, SchemeId::Xmss, &key).unwrap(),
        address_of_identity(
            &PROGRAM_ID,
            SchemeId::Xmss,
            &xmss_next_key(&key, 0).unwrap()
        )
        .unwrap()
    );
}

#[test]
fn an_account_is_read_for_its_nonce_its_key_and_its_next_leaf() {
    let (falcon, _) = new_falcon512_authority();
    for scheme in SchemeId::ALL {
        let key = match scheme {
            SchemeId::Falcon512 => falcon.clone(),
            _ => key_of(scheme),
        };
        let identity = identity(scheme, &key).unwrap();
        let read = VectorAccount::parse(&PROGRAM_ID, &account(scheme, &identity)).unwrap();
        assert_eq!(read.scheme, scheme);
        assert_eq!(read.nonce, [5; 32]);
        assert_eq!(read.created, 42);
        assert_eq!((read.bump, read.system_bump), (254, 253));
        assert_eq!(read.identity(), identity.as_slice());
        assert!(read.created_with(&key), "{scheme:?}");
        assert!(!read.created_with(&[9; 32]), "{scheme:?}");
        assert!(read.holds(&key), "{scheme:?}");
        match scheme {
            SchemeId::Falcon512 | SchemeId::MlDsa44 => assert_eq!(read.current_key(), None),
            SchemeId::Ed25519 | SchemeId::Winternitz | SchemeId::Xmss => {
                assert_eq!(read.current_key(), Some(key.as_slice()), "{scheme:?}")
            }
        }
        assert_eq!(read.next_leaf(), (scheme == SchemeId::Xmss).then_some(0));
    }

    // XMSS: the key that signs now is not the one that named the account,
    // and the chain says which leaf may sign next.
    let first = key_of(SchemeId::Xmss);
    let mut moved = account(SchemeId::Xmss, &identity(SchemeId::Xmss, &first).unwrap());
    moved.data[HEADER_LEN..].copy_from_slice(&xmss_next_key(&[4; 41], 200).unwrap());
    let read = VectorAccount::parse(&PROGRAM_ID, &moved).unwrap();
    assert!(read.created_with(&first));
    assert!(!read.holds(&first));
    assert!(read.holds(&[4; 41]));
    assert_eq!(read.current_key(), Some([4u8; 41].as_slice()));
    assert_eq!(read.next_leaf(), Some(200));
}

#[test]
fn an_account_that_is_not_a_complete_vector_account_is_refused_with_the_reason() {
    let good = account(SchemeId::Ed25519, &[7; 32]);
    let parse = |account: &RawAccount| VectorAccount::parse(&PROGRAM_ID, account).unwrap_err();

    let mut foreign = good.clone();
    foreign.owner = pk(3);
    assert_eq!(
        parse(&foreign),
        VectorError::ForeignOwner {
            owner: pk(3),
            program: PROGRAM_ID
        }
    );
    let mut short = good.clone();
    short.data.truncate(HEADER_LEN - 1);
    assert_eq!(parse(&short), VectorError::Truncated);
    // A nonce account of the program is 72 bytes.
    short.data.truncate(72);
    assert_eq!(parse(&short), VectorError::Truncated);
    // An account anyone assigned to the program has zeroed data, and one
    // whose Initialize has not finished names no verifier either.
    let mut zeroed = good.clone();
    zeroed.data.fill(0);
    assert_eq!(parse(&zeroed), VectorError::Unfinished);
    let mut unfinished = account(SchemeId::MlDsa44, &vec![1; 20_544]);
    unfinished.data[64..96].fill(0);
    unfinished.data.truncate(10_240);
    assert_eq!(parse(&unfinished), VectorError::Unfinished);
    // A verifier this build does not know: the fork's secp256k1.
    let mut unknown = good.clone();
    unknown.data[64..96].copy_from_slice(vector_core::SECP256K1.as_ref());
    assert_eq!(
        parse(&unknown),
        VectorError::UnknownVerifier(vector_core::SECP256K1)
    );
    let mut winternitz = good.clone();
    winternitz.data[64..96].copy_from_slice(SchemeId::Winternitz.verifier().as_ref());
    assert_eq!(
        parse(&winternitz),
        VectorError::Incomplete {
            scheme: "Winternitz",
            expected: SchemeId::Winternitz.account_len(),
            found: good.data.len()
        }
    );
}

fn meta(pubkey: Pubkey, is_signer: bool, is_writable: bool) -> AccountMeta {
    AccountMeta {
        pubkey,
        is_signer,
        is_writable,
    }
}

fn hex(text: &str) -> Vec<u8> {
    hex::decode(text).unwrap()
}

/// Two instructions run as the Ed25519 account of `[7; 32]`: one it signs
/// and pays from, one it co-signs with another key.
fn reference_passthrough() -> (Pubkey, Instruction) {
    let vector = address(&PROGRAM_ID, SchemeId::Ed25519, &[7; 32]).unwrap();
    let instruction = Instruction {
        program_id: PROGRAM_ID,
        accounts: vec![
            meta(SYSVAR, false, false),
            meta(vector, false, false),
            meta(pk(9), false, false),
            meta(vector, false, true),
            meta(pk(2), false, true),
            meta(pk(8), false, false),
            meta(pk(3), true, false),
            meta(vector, false, false),
        ],
        // One signer, as itself; two instructions.
        data: hex("01010002020300010203020000"),
    };
    (vector, instruction)
}

#[test]
fn a_passthrough_is_read_back_into_what_it_runs() {
    let (vector, instruction) = reference_passthrough();
    let runs = vec![
        Instruction {
            program_id: pk(9),
            accounts: vec![meta(vector, true, true), meta(pk(2), false, true)],
            data: vec![1, 2, 3],
        },
        Instruction {
            program_id: pk(8),
            accounts: vec![meta(pk(3), true, false), meta(vector, true, false)],
            data: vec![],
        },
    ];
    let verifier = SchemeId::Ed25519.verifier();
    let crate_built = vector_core::create_passthrough_instruction(
        &[vector_core::PassthroughSigner::vector(&verifier, &[7; 32])],
        &runs,
    );
    assert_eq!(crate_built, instruction);

    let read = parse_passthrough(&instruction).unwrap();
    assert_eq!(
        read.signers,
        vec![PassthroughSigner {
            account: vector,
            system: false
        }]
    );
    // The account signs wherever it appears, as the program makes it. The
    // other signer and each writable flag are as the instruction has them.
    assert_eq!(read.instructions, runs);
}

#[test]
fn a_passthrough_reads_the_same_whatever_the_scheme_of_its_account() {
    let runs = vec![Instruction {
        program_id: pk(9),
        accounts: vec![meta(pk(2), false, true)],
        data: vec![5],
    }];
    for scheme in [
        SchemeId::Ed25519,
        SchemeId::MlDsa44,
        SchemeId::Winternitz,
        SchemeId::Xmss,
    ] {
        let key = vec![7; scheme.key_len()];
        let built = passthrough(scheme, &key, &runs).unwrap();
        // It signs as the account's system PDA: flag 1.
        assert_eq!(built.data, hex("0101010101010005"), "{scheme:?}");
        assert_eq!(parse_passthrough(&built).unwrap().instructions, runs);
    }
}

#[test]
fn a_passthrough_that_would_not_run_is_not_read() {
    let (_, good) = reference_passthrough();
    let read = |change: &dyn Fn(&mut Instruction)| {
        let mut instruction = good.clone();
        change(&mut instruction);
        parse_passthrough(&instruction).unwrap_err()
    };
    let malformed = VectorError::MalformedPassthrough;

    assert_eq!(read(&|ix| ix.data[0] = 0), VectorError::NotPassthrough);
    assert_eq!(read(&|ix| ix.data.clear()), VectorError::NotPassthrough);
    assert_eq!(
        read(&|ix| ix.accounts.clear()),
        malformed("it lists no accounts")
    );
    assert_eq!(
        read(&|ix| ix.data[1] = 0),
        malformed("it names no account to run as")
    );
    assert_eq!(
        read(&|ix| ix.data[2] = 2),
        malformed("a signer is neither the account nor its system PDA")
    );
    assert_eq!(read(&|ix| ix.data.truncate(8)), malformed("it ends early"));
    assert_eq!(
        read(&|ix| ix.data.push(0)),
        malformed("bytes follow its last instruction")
    );
    assert_eq!(
        read(&|ix| ix.accounts.push(meta(pk(4), false, false))),
        malformed("it lists accounts no instruction uses")
    );
    assert_eq!(
        read(&|ix| {
            ix.accounts.pop();
        }),
        malformed("it lists fewer accounts than its instructions use")
    );
}

#[test]
fn every_key_this_app_makes_signs_what_its_verifier_checks() {
    let message = [0x5a; 32];
    for scheme in SchemeId::ALL {
        let (key, secret) = new_held_key(scheme);
        let identity = identity(scheme, &key).unwrap();
        let (signature, next_key) = match scheme {
            SchemeId::Ed25519 => {
                let signer = KeypairSigner::from_seed(&secret).unwrap();
                assert_eq!(signer.pubkey().to_bytes().to_vec(), key);
                let signer = VectorSigner::Ed25519(signer);
                (signer.sign(&message).unwrap(), vec![])
            }
            SchemeId::MlDsa44 => {
                use fips204::traits::SerDes;
                let secret =
                    fips204::ml_dsa_44::PrivateKey::try_from_bytes(secret.try_into().unwrap())
                        .unwrap();
                let signer = VectorSigner::MlDsa44(Box::new(secret));
                assert_eq!(signer.key(), key);
                (signer.sign(&message).unwrap(), vec![])
            }
            SchemeId::Falcon512 => {
                let secret = falcon_rust::falcon512::SecretKey::from_bytes(&secret).unwrap();
                let signer = VectorSigner::Falcon512(Box::new(secret));
                assert_eq!(signer.key(), key);
                (signer.sign(&message).unwrap(), vec![])
            }
            SchemeId::Winternitz => {
                let seed: [u8; 32] = secret.try_into().unwrap();
                let signer =
                    VectorSigner::Winternitz(Box::new(winternitz_from_seed(&seed).unwrap()));
                assert_eq!(signer.key(), key);
                let (next, _) = new_winternitz_authority();
                (signer.sign_leaf(0, &message).unwrap(), next)
            }
            SchemeId::Xmss => {
                let seed: [u8; 32] = secret.try_into().unwrap();
                let signer = VectorSigner::Xmss(Box::new(xmss_from_seed(&seed).unwrap()));
                assert_eq!(signer.key(), key);
                // Leaf 3 signs and the account keeps the key, at leaf 4.
                (
                    signer.sign_leaf(3, &message).unwrap(),
                    xmss_next_key(&key, 4).unwrap(),
                )
            }
        };
        verify(scheme, &identity, &message, &next_key, &signature)
            .unwrap_or_else(|error| panic!("{scheme:?}: {error}"));
        assert!(
            verify(scheme, &identity, &[0x5b; 32], &next_key, &signature).is_err(),
            "{scheme:?}"
        );
        if scheme == SchemeId::Xmss {
            // Another leaf after it is not one the verifier takes.
            let skipped = xmss_next_key(&key, 5).unwrap();
            assert_eq!(
                verify(scheme, &identity, &message, &skipped, &signature),
                Err(VectorError::BadNextKey { scheme: "XMSS" })
            );
        }
    }
}

#[test]
fn only_the_hash_based_schemes_and_falcon_depend_on_the_build() {
    for scheme in SchemeId::ALL {
        let expected = match scheme {
            SchemeId::Falcon512 | SchemeId::Winternitz | SchemeId::Xmss => {
                !cfg!(target_arch = "wasm32")
            }
            SchemeId::Ed25519 | SchemeId::MlDsa44 => true,
        };
        assert_eq!(signs_here(scheme), expected, "{}", scheme.label());
        assert!(scheme_offered(scheme), "{}", scheme.label());
    }
}

#[test]
fn a_key_is_shown_the_way_its_scheme_writes_it() {
    let ed25519 = pk(9);
    assert_eq!(
        SchemeId::Ed25519.show_key(&ed25519.to_bytes()),
        ed25519.to_string()
    );
    let long = key_of(SchemeId::MlDsa44);
    let shown = SchemeId::MlDsa44.show_key(&long);
    use sha2::Digest;
    let hash: [u8; 32] = sha2::Sha256::digest(&long).into();
    assert_eq!(SchemeId::key_hash(&long), hash);
    assert_eq!(shown, hex::encode(hash));
    assert_eq!(shown.len(), 64);
    // Hex, never base58: it must not read as an address.
    assert!(shown.parse::<Pubkey>().is_err());
    assert_eq!(
        SchemeId::MlDsa44.shown_key_is(),
        "SHA-256 of its public key"
    );
}

#[test]
fn an_expiry_is_an_hour_unless_a_hash_based_key_signs() {
    assert_eq!(
        valid_until(100, [SchemeId::Ed25519, SchemeId::MlDsa44]),
        100 + AUTHORIZATION_SLOTS
    );
    assert_eq!(
        valid_until(100, [SchemeId::Ed25519, SchemeId::Xmss]),
        NEVER_EXPIRES
    );
    assert_eq!(valid_until(u64::MAX - 1, [SchemeId::Falcon512]), u64::MAX);
}
