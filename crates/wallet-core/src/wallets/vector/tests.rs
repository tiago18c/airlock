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

/// A key an account of `scheme` can be made for, new each time for
/// Falcon-512, whose bytes have to prepare: `fill` for the others.
fn any_key(scheme: SchemeId, fill: u8) -> Vec<u8> {
    match scheme {
        SchemeId::Falcon512 => new_falcon512_authority().0,
        _ => vec![fill; scheme.key_len()],
    }
}

/// A complete account of `key` under `scheme`, as the `Initialize`s leave
/// it.
pub(super) fn account(scheme: SchemeId, key: &[u8]) -> RawAccount {
    let identity = stored_identity(scheme, key).unwrap();
    let initial = initial_key(scheme, key).unwrap();
    let mut data = vec![0u8; scheme.account_len()];
    data[..32].copy_from_slice(&[5; 32]);
    data[32..64].copy_from_slice(&seed(scheme, &initial));
    data[64..96].copy_from_slice(scheme.verifier().as_ref());
    data[96..104].copy_from_slice(&42u64.to_le_bytes());
    data[104] = 254;
    data[105] = 253;
    data[106..108].copy_from_slice(&(initial.len() as u16).to_le_bytes());
    data[108..110].copy_from_slice(&scheme.state_len().to_le_bytes());
    data[HEADER_LEN..].copy_from_slice(&identity);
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
    // (scheme, key, initial key, identity, signature, Verify data, account)
    let reference = [
        (SchemeId::Ed25519, 32, 32, 32, 64, 64, 144),
        (SchemeId::Falcon512, 897, 1024, 1024, 666, 666, 1136),
        (SchemeId::MlDsa44, 1312, 1312, 21_856, 2420, 2420, 21_968),
        (SchemeId::Xmss, 41, 45, 45, 1037, 1046, 157),
        (SchemeId::Mayo2, 2928, 2928, 122_640, 239, 239, 122_752),
    ];
    assert_eq!(reference.len(), SchemeId::ALL.len());
    for (scheme, key, initial, identity, signature, verify, account) in reference {
        assert_eq!(scheme.key_len(), key, "{scheme:?}");
        assert_eq!(scheme.initial_key_len(), initial, "{scheme:?}");
        assert_eq!(scheme.identity_len(), identity, "{scheme:?}");
        assert_eq!(scheme.signature_len(), signature, "{scheme:?}");
        assert_eq!(scheme.verify_len(), verify, "{scheme:?}");
        assert_eq!(scheme.account_len(), account, "{scheme:?}");
        assert_eq!(
            scheme.update_len(),
            if scheme.is_stateful() { 4 } else { 0 }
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
            "3HpJoRtkVcChKGnSgdUsaLQ155S5EAw4rYqyZ4shYmaS",
        ),
        (
            SchemeId::MlDsa44,
            "DuD5RN344mBsc65qZZ3nXMyWxWSMieFJ35F8utu867FH",
        ),
        (
            SchemeId::Xmss,
            "GVTZgFBs5mrDrXUbsQZ4xH3mWmGTTcCHRJ2rncGWYJC9",
        ),
        (
            SchemeId::Mayo2,
            "8BwUQkfunHCkDSS2fvMEaQj8whNvBeUzRWcp1Dpxgfst",
        ),
    ];
    let built: Vec<_> = reference
        .iter()
        .map(|(scheme, _)| {
            (
                *scheme,
                address(&PROGRAM_ID, *scheme, &key_of(*scheme))
                    .unwrap()
                    .to_string(),
            )
        })
        .collect();
    let reference: Vec<_> = reference
        .iter()
        .map(|(scheme, at)| (*scheme, at.to_string()))
        .collect();
    assert_eq!(built, reference);
}

#[test]
fn an_address_belongs_to_one_key_one_verifier_and_one_program() {
    let key = [7u8; 41];
    let here = address(&PROGRAM_ID, SchemeId::Xmss, &key).unwrap();
    assert_ne!(
        here,
        address(&PROGRAM_ID, SchemeId::Xmss, &[8; 41]).unwrap()
    );
    // The same identity under another verifier.
    let identity = xmss_next_key(&key, 0).unwrap();
    assert_ne!(
        seed(SchemeId::Xmss, &identity),
        seed(SchemeId::Ed25519, &identity)
    );
    assert_ne!(here, address(&pk(1), SchemeId::Xmss, &key).unwrap());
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
        address_of_initial_key(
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
        let identity = stored_identity(scheme, &key).unwrap();
        let read = VectorAccount::parse(&PROGRAM_ID, &account(scheme, &key)).unwrap();
        assert_eq!(read.scheme, scheme);
        assert_eq!(read.nonce, [5; 32]);
        assert_eq!(read.created, 42);
        assert_eq!((read.bump, read.system_bump), (254, 253));
        assert_eq!(read.identity(), Some(identity.as_slice()));
        assert!(read.created_with(&key), "{scheme:?}");
        assert!(!read.created_with(&[9; 32]), "{scheme:?}");
        assert!(read.holds(&key), "{scheme:?}");
        assert!(read.check_for(scheme, &key).is_ok(), "{scheme:?}");
        match scheme {
            SchemeId::Falcon512 => assert_eq!(read.current_key(), None),
            SchemeId::Ed25519 | SchemeId::MlDsa44 | SchemeId::Xmss | SchemeId::Mayo2 => {
                assert_eq!(read.current_key(), Some(key.as_slice()), "{scheme:?}")
            }
        }
        assert_eq!(read.next_leaf(), (scheme == SchemeId::Xmss).then_some(0));

        // Its head alone, as a page of wallets reads it, says the same but
        // for what a verifier added to the key.
        let whole = account(scheme, &key);
        let mut head = whole.clone();
        head.data.truncate(HEAD_LEN);
        let from_head = VectorAccount::parse_head(&PROGRAM_ID, &head, whole.data.len()).unwrap();
        assert_eq!(
            (from_head.nonce, from_head.seed, from_head.created),
            (read.nonce, read.seed, read.created),
            "{scheme:?}"
        );
        assert_eq!(from_head.current_key(), read.current_key(), "{scheme:?}");
        assert!(from_head.holds(&key), "{scheme:?}");
        assert!(from_head.check_for(scheme, &key).is_ok(), "{scheme:?}");
        let cut = matches!(scheme, SchemeId::MlDsa44 | SchemeId::Mayo2);
        assert_eq!(from_head.identity().is_none(), cut, "{scheme:?}");
        assert_eq!(
            WalletAccount::read_head(&PROGRAM_ID, Some((&head, whole.data.len())), scheme, &key),
            WalletAccount::Ready(from_head),
            "{scheme:?}"
        );
        // A length that is not the scheme's is no complete account.
        assert!(
            VectorAccount::parse_head(&PROGRAM_ID, &head, whole.data.len() + 1).is_err(),
            "{scheme:?}"
        );
    }

    // XMSS: the key that signs now is not the one that named the account,
    // and the chain says which leaf may sign next.
    let first = key_of(SchemeId::Xmss);
    let mut moved = account(SchemeId::Xmss, &first);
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
    // whose last Initialize has not landed has no nonce yet: an ML-DSA-44
    // account after its first, at 9,616 bytes.
    let mut zeroed = good.clone();
    zeroed.data.fill(0);
    assert_eq!(parse(&zeroed), VectorError::Unfinished);
    let mut unfinished = account(SchemeId::MlDsa44, &[1; 1312]);
    unfinished.data[..32].fill(0);
    unfinished.data.truncate(9_616);
    assert_eq!(parse(&unfinished), VectorError::Unfinished);
    // A key length no key of its scheme has, zero included.
    let mut bad_len = good.clone();
    bad_len.data[106..108].copy_from_slice(&33u16.to_le_bytes());
    assert_eq!(
        parse(&bad_len),
        VectorError::BadKeyLen {
            scheme: "Ed25519",
            found: 33
        }
    );
    let mut old = good.clone();
    old.data[106..108].fill(0);
    assert_eq!(
        parse(&old),
        VectorError::BadKeyLen {
            scheme: "Ed25519",
            found: 0
        }
    );
    // A state length other than its scheme's.
    let mut stateful = good.clone();
    stateful.data[108..110].copy_from_slice(&4u16.to_le_bytes());
    assert_eq!(
        parse(&stateful),
        VectorError::BadStateLen {
            scheme: "Ed25519",
            found: 4
        }
    );
    // One that a `Migrate` left holding a commitment to its next key.
    let mut committed = good.clone();
    committed.data[110] = 1;
    assert_eq!(parse(&committed), VectorError::Unfinished);
    // Every scheme's account holds its initial key's length, which is
    // read, and refused one byte more or less.
    for scheme in SchemeId::ALL {
        let held = account(scheme, &any_key(scheme, 7));
        let len = u16::from_le_bytes([held.data[106], held.data[107]]);
        assert_eq!(usize::from(len), scheme.initial_key_len(), "{scheme:?}");
        assert!(
            VectorAccount::parse(&PROGRAM_ID, &held).is_ok(),
            "{scheme:?}"
        );
        for wrong in [len - 1, len + 1] {
            let mut bad = held.clone();
            bad.data[106..108].copy_from_slice(&wrong.to_le_bytes());
            assert_eq!(
                parse(&bad),
                VectorError::BadKeyLen {
                    scheme: scheme.label(),
                    found: wrong.into()
                },
                "{scheme:?}"
            );
        }
    }
    // An ML-DSA-44 account the program made before it kept the key in it
    // is shorter than one now, and is not read.
    let mut before = account(SchemeId::MlDsa44, &[1; 1312]);
    before.data.truncate(HEADER_LEN + 20_544);
    before.data[106..108].fill(0);
    assert_eq!(
        parse(&before),
        VectorError::Incomplete {
            scheme: "ML-DSA-44",
            expected: SchemeId::MlDsa44.account_len(),
            found: HEADER_LEN + 20_544
        }
    );
    // A verifier this build does not know: the fork's Winternitz, which
    // the app dropped.
    let winternitz = Pubkey::from_str_const("4eXpvxRmPvGYrnMaLTvtr5jX4YNNTeqgMGqjwtBqwZvc");
    let mut unknown = good.clone();
    unknown.data[64..96].copy_from_slice(winternitz.as_ref());
    assert_eq!(parse(&unknown), VectorError::UnknownVerifier(winternitz));
    // Another scheme's verifier: its state is not the length this
    // account's header gives, nor is the account as long as one of it.
    let mut xmss = good.clone();
    xmss.data[64..96].copy_from_slice(SchemeId::Xmss.verifier().as_ref());
    assert_eq!(
        parse(&xmss),
        VectorError::BadStateLen {
            scheme: "XMSS",
            found: 0
        }
    );
    xmss.data[108..110].copy_from_slice(&SchemeId::Xmss.state_len().to_le_bytes());
    assert_eq!(
        parse(&xmss),
        VectorError::Incomplete {
            scheme: "XMSS",
            expected: SchemeId::Xmss.account_len(),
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
        // One signer, as itself; two instructions, each its accounts, the
        // indices of those that sign, and its data.
        data: hex("010100020201000300010203020200010000"),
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
    assert_eq!(
        account_passthrough(
            address(&PROGRAM_ID, SchemeId::Ed25519, &[7; 32]).unwrap(),
            &runs
        )
        .unwrap(),
        instruction
    );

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
    for scheme in [SchemeId::Ed25519, SchemeId::MlDsa44, SchemeId::Xmss] {
        let key = vec![7; scheme.key_len()];
        let built = passthrough(scheme, &key, &runs).unwrap();
        // It signs as the account's system PDA: flag 1.
        assert_eq!(built.data, hex("010101010100010005"), "{scheme:?}");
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
        let identity = stored_identity(scheme, &key).unwrap();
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
            SchemeId::Xmss => {
                let seed: [u8; 32] = secret.try_into().unwrap();
                let signer = VectorSigner::Xmss(Box::new(xmss_from_seed(&seed).unwrap()));
                assert_eq!(signer.key(), key);
                // Leaf 3 signs, and the lowest leaf moves to 4.
                (
                    signer.sign_leaf(3, &message).unwrap(),
                    xmss_update(4).to_vec(),
                )
            }
            SchemeId::Mayo2 => {
                let seed: [u8; 24] = secret.try_into().unwrap();
                let signer = VectorSigner::Mayo2(Box::new(mayo2::keypair_from_seed(&seed)));
                assert_eq!(signer.key(), key);
                (signer.sign(&message).unwrap(), vec![])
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
            let skipped = xmss_update(5);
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
            SchemeId::Falcon512 | SchemeId::Xmss => !cfg!(target_arch = "wasm32"),
            SchemeId::Ed25519 | SchemeId::MlDsa44 | SchemeId::Mayo2 => true,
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
    // A key with no address is shown by its hash.
    for scheme in [SchemeId::Falcon512, SchemeId::Xmss, SchemeId::Mayo2] {
        let long = key_of(scheme);
        let shown = scheme.show_key(&long);
        use sha2::Digest;
        let hash: [u8; 32] = sha2::Sha256::digest(&long).into();
        assert_eq!(SchemeId::key_hash(&long), hash);
        assert_eq!(shown, hex::encode(hash));
        assert_eq!(shown.len(), 64);
        // Hex, never base58: it must not read as an address.
        assert!(shown.parse::<Pubkey>().is_err());
        assert_eq!(scheme.shown_key_is(), "SHA-256 of its public key");
        assert_eq!(scheme.key_address(&long), None);
    }
    // An ML-DSA-44 key by the address it signs for itself (SIMD-0759),
    // which is its wallet's, and never by its hash.
    let long = key_of(SchemeId::MlDsa44);
    let shown = SchemeId::MlDsa44.show_key(&long);
    let (address, _) = solana_typed_signature::find_address(
        solana_typed_signature::SignatureScheme::MlDsa44,
        &long,
    )
    .unwrap();
    assert_eq!(shown, address.to_string());
    assert_eq!(SchemeId::MlDsa44.key_address(&long), Some(address));
    assert_ne!(shown, hex::encode(SchemeId::key_hash(&long)));
    assert_eq!(
        SchemeId::MlDsa44.shown_key_is(),
        "The address its key signs for itself"
    );
    // Bytes that are no key have no address, and fall back to the hash.
    assert_eq!(SchemeId::MlDsa44.key_address(&[1, 2, 3]), None);
    assert_eq!(
        SchemeId::MlDsa44.show_key(&[1, 2, 3]),
        hex::encode(SchemeId::key_hash(&[1, 2, 3]))
    );
    assert_eq!(SchemeId::Ed25519.key_address(&ed25519.to_bytes()), None);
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

#[test]
fn an_account_moved_to_another_scheme_or_key_is_not_signed_for() {
    let key = key_of(SchemeId::Ed25519);
    let good = account(SchemeId::Ed25519, &key);
    let read = |raw: &RawAccount| VectorAccount::parse(&PROGRAM_ID, raw).unwrap();
    assert_eq!(read(&good).check_for(SchemeId::Ed25519, &key), Ok(()));

    // `Migrate` to an XMSS key: the address and seed stay, the verifier,
    // key length and identity are the new key's.
    let mut migrated = account(SchemeId::Xmss, &key_of(SchemeId::Xmss));
    migrated.data[32..64].copy_from_slice(&good.data[32..64]);
    let moved = read(&migrated);
    assert_eq!(moved.scheme, SchemeId::Xmss);
    assert!(moved.created_by(SchemeId::Ed25519, &key));
    assert!(!moved.created_with(&key));
    assert_eq!(
        moved.check_for(SchemeId::Ed25519, &key),
        Err(VectorError::Migrated {
            was: "Ed25519",
            article: "an",
            now: "XMSS"
        })
    );
    // To another key of its own scheme: the same account, and a key this
    // wallet does not hold. An Ed25519 account takes another key only so.
    let mut rekeyed = good.clone();
    rekeyed.data[HEADER_LEN..].copy_from_slice(&[9; 32]);
    let rekeyed = read(&rekeyed);
    assert_eq!(
        rekeyed.check_for(SchemeId::Ed25519, &key),
        Err(VectorError::Migrated {
            was: "Ed25519",
            article: "an",
            now: "Ed25519"
        })
    );
    assert!(!rekeyed.holds(&key));
    assert!(rekeyed.holds(&[9; 32]));
    // The same for each scheme whose key never changes. An XMSS account
    // that holds another key rotated to it, and is still the wallet's.
    for scheme in SchemeId::ALL {
        let first = any_key(scheme, 7);
        let mut other = account(scheme, &any_key(scheme, 3));
        other.data[32..64].copy_from_slice(&account(scheme, &first).data[32..64]);
        let checked = read(&other).check_for(scheme, &first);
        if scheme.is_stateful() {
            assert_eq!(checked, Ok(()), "{scheme:?}");
        } else {
            assert_eq!(
                checked,
                Err(VectorError::Migrated {
                    was: scheme.label(),
                    article: scheme.article(),
                    now: scheme.label()
                }),
                "{scheme:?}"
            );
        }
    }
    // Another key's account altogether.
    assert_eq!(
        read(&good).check_for(SchemeId::Ed25519, &[8; 32]),
        Err(VectorError::OtherAccount)
    );
}

#[test]
fn an_account_whose_initialize_did_not_all_land_is_finished_by_the_same_key() {
    let key = vec![1; SchemeId::MlDsa44.key_len()];
    let mut partial = account(SchemeId::MlDsa44, &key);
    partial.data[..32].fill(0);
    partial.data.truncate(9_616);
    assert_eq!(
        VectorAccount::parse(&PROGRAM_ID, &partial),
        Err(VectorError::Unfinished)
    );
    assert!(VectorAccount::finishes_with(
        &PROGRAM_ID,
        &partial,
        SchemeId::MlDsa44,
        &key
    ));
    // Not by another key, nor under another scheme, nor once complete.
    assert!(!VectorAccount::finishes_with(
        &PROGRAM_ID,
        &partial,
        SchemeId::MlDsa44,
        &[2; 1312]
    ));
    let mut other_verifier = partial.clone();
    other_verifier.data[64..96].copy_from_slice(SchemeId::Xmss.verifier().as_ref());
    assert!(!VectorAccount::finishes_with(
        &PROGRAM_ID,
        &other_verifier,
        SchemeId::MlDsa44,
        &key
    ));
    assert!(!VectorAccount::finishes_with(
        &PROGRAM_ID,
        &account(SchemeId::MlDsa44, &key),
        SchemeId::MlDsa44,
        &key
    ));
    let mut foreign = partial.clone();
    foreign.owner = pk(3);
    assert!(!VectorAccount::finishes_with(
        &PROGRAM_ID,
        &foreign,
        SchemeId::MlDsa44,
        &key
    ));
}

/// What is at a wallet's address, as the app reads it before it creates,
/// finishes, signs for or closes the account. `Migrate` clears the nonce and
/// keeps the seed until the new identity is complete, so an account part way
/// through a move looks like one part way through its creation but for the
/// verifier or the key it holds.
#[test]
fn what_is_at_a_wallets_address_is_read_as_absent_unfinished_moved_or_ready() {
    let read = |raw: Option<&RawAccount>, scheme: SchemeId, key: &[u8]| {
        WalletAccount::read(&PROGRAM_ID, raw, scheme, key)
    };
    let ml = SchemeId::MlDsa44;
    let key = vec![1; ml.key_len()];
    let other_key = vec![2; ml.key_len()];
    let complete = account(ml, &key);

    // Nothing, or SOL sent to the address first: Initialize creates it.
    assert_eq!(read(None, ml, &key), WalletAccount::Absent);
    let funded = RawAccount {
        lamports: 5_000_000,
        data: Vec::new(),
        owner: crate::ids::SYSTEM_PROGRAM_ID,
        executable: false,
        rent_epoch: 0,
    };
    assert_eq!(read(Some(&funded), ml, &key), WalletAccount::Absent);
    // The System program's with data, or another program's: nothing
    // Initialize can make into the account.
    let mut with_data = funded.clone();
    with_data.data = vec![0; 8];
    assert!(matches!(
        read(Some(&with_data), ml, &key),
        WalletAccount::Unusable(VectorError::ForeignOwner { .. })
    ));

    // Complete and the wallet's.
    assert_eq!(
        read(Some(&complete), ml, &key),
        WalletAccount::Ready(VectorAccount::parse(&PROGRAM_ID, &complete).unwrap())
    );

    // Created after its first Initialize, and not finished: the same key
    // finishes it.
    let mut partial = complete.clone();
    partial.data[..32].fill(0);
    partial.data.truncate(9_616);
    assert_eq!(
        read(Some(&partial), ml, &key),
        WalletAccount::Unfinished { len: 9_616 }
    );
    assert!(VectorAccount::finishes_with(
        &PROGRAM_ID,
        &partial,
        ml,
        &key
    ));

    // Part way through a move to another ML-DSA-44 key: the nonce cleared,
    // the seed this wallet's, the verifier its own, and the new key where
    // the first one was. Finishing it would finish someone's move.
    let mut moving = partial.clone();
    moving.data[HEADER_LEN..HEADER_LEN + ml.key_len()].copy_from_slice(&other_key);
    assert_eq!(
        read(Some(&moving), ml, &key),
        WalletAccount::Moved { now: Some(ml) }
    );
    assert!(!VectorAccount::finishes_with(
        &PROGRAM_ID,
        &moving,
        ml,
        &key
    ));
    // Part way through a move to another scheme's key, ML-DSA-44's being
    // the only identity too long to finish in one call.
    let ed = SchemeId::Ed25519;
    let ed_key = key_of(ed);
    let mut moving_away = partial.clone();
    moving_away.data[32..64].copy_from_slice(&account(ed, &ed_key).data[32..64]);
    assert_eq!(
        read(Some(&moving_away), ed, &ed_key),
        WalletAccount::Moved { now: Some(ml) }
    );
    assert!(!VectorAccount::finishes_with(
        &PROGRAM_ID,
        &moving_away,
        ed,
        &ed_key
    ));
    // Moved and finished, to another key of the scheme or another scheme.
    let mut moved_key = account(ml, &other_key);
    moved_key.data[32..64].copy_from_slice(&complete.data[32..64]);
    assert_eq!(
        read(Some(&moved_key), ml, &key),
        WalletAccount::Moved { now: Some(ml) }
    );
    let mut moved_scheme = account(SchemeId::Xmss, &key_of(SchemeId::Xmss));
    moved_scheme.data[32..64].copy_from_slice(&account(ed, &ed_key).data[32..64]);
    assert_eq!(
        read(Some(&moved_scheme), ed, &ed_key),
        WalletAccount::Moved {
            now: Some(SchemeId::Xmss)
        }
    );
    // To a verifier this build does not know.
    let mut unknown = account(ed, &ed_key);
    unknown.data[64..96].copy_from_slice(pk(8).as_ref());
    assert_eq!(
        read(Some(&unknown), ed, &ed_key),
        WalletAccount::Moved { now: None }
    );
    assert_eq!(
        moved(ed, None).to_string(),
        "This account was made as an Ed25519 account and now uses another scheme, one this build does not know: it was moved to another key, which this wallet does not hold. This wallet can no longer act for it."
    );
    // "a MAYO-2", as it is read aloud.
    assert!(moved(SchemeId::Mayo2, Some(ed))
        .to_string()
        .contains("made as a MAYO-2 account"));
    assert_eq!(SchemeId::Mayo2.key_after(ed), "a MAYO-2 key");

    // An XMSS account that rotated to another key is still the wallet's.
    let xmss = SchemeId::Xmss;
    let first = key_of(xmss);
    let mut rotated = account(xmss, &first);
    rotated.data[HEADER_LEN..].copy_from_slice(&xmss_next_key(&[4; 41], 0).unwrap());
    assert!(matches!(
        read(Some(&rotated), xmss, &first),
        WalletAccount::Ready(_)
    ));
}

/// A wallet restored from its recovery phrase knows its first key, and the
/// account may hold any key of its tree after rotations made elsewhere:
/// it reads as the wallet's, and the device finds its key by scanning. An
/// XMSS account `Migrate` gave an unrelated XMSS key reads the same way:
/// the account alone cannot tell it from a rotation, and an online device
/// that does not hold the key does not know where it rotated to. Signing
/// refuses it as not the current key (`NotCurrentKey`).
#[test]
fn a_restored_xmss_wallets_account_reads_as_its_own_whatever_key_it_rotated_to() {
    let phrase = [["abandon"; 23].join(" ").as_str(), "art"].join(" ");
    let xmss = SchemeId::Xmss;
    let (first, _) = phrase_key(&phrase, xmss, 0).unwrap();
    let (later, _) = phrase_key(&phrase, xmss, 3).unwrap();
    let complete = account(xmss, &first);
    let read = |raw: &RawAccount| WalletAccount::read(&PROGRAM_ID, Some(raw), xmss, &first);

    // Before any rotation, and after rotations to a later key of its tree.
    assert!(matches!(read(&complete), WalletAccount::Ready(_)));
    let mut rotated = complete.clone();
    rotated.data[HEADER_LEN..].copy_from_slice(&xmss_next_key(&later, 7).unwrap());
    match read(&rotated) {
        WalletAccount::Ready(held) => {
            assert!(held.holds(&later));
            assert_eq!(held.next_leaf(), Some(7));
        }
        other => panic!("{other:?}"),
    }
    // Moved by `Migrate` to an XMSS key of no tree of this wallet.
    let mut moved = complete.clone();
    moved.data[HEADER_LEN..].copy_from_slice(&xmss_next_key(&[9; 41], 0).unwrap());
    assert!(matches!(read(&moved), WalletAccount::Ready(_)));
    // Part way through any such move, it is told apart.
    let mut moving = moved.clone();
    moving.data[..32].copy_from_slice(&[0; 32]);
    assert_eq!(read(&moving), WalletAccount::Moved { now: Some(xmss) });
}

/// An ML-DSA-44 or MAYO-2 identity is made once for its key and shared:
/// the same bytes [`stored_identity`] makes, the same allocation when asked
/// again, and only the last few kept. Other tests ask for identities at the
/// same time, so the second ask is tried more than once before the shared
/// one is required.
#[test]
fn an_identity_that_takes_a_moment_is_made_once_and_shared() {
    for scheme in [SchemeId::MlDsa44, SchemeId::Mayo2] {
        let (key, _) = new_held_key(scheme);
        let first = stored_identity_shared(scheme, &key).unwrap();
        assert_eq!(&first[..], &stored_identity(scheme, &key).unwrap()[..]);
        let shared = (0..3).any(|_| {
            let again = stored_identity_shared(scheme, &key).unwrap();
            std::sync::Arc::ptr_eq(&first, &again)
        });
        assert!(shared, "{scheme:?} was made again");
    }
    // Many keys later, the first is made again, the same bytes.
    let (key, _) = new_held_key(SchemeId::MlDsa44);
    let first = stored_identity_shared(SchemeId::MlDsa44, &key).unwrap();
    for _ in 0..12 {
        let (other, _) = new_held_key(SchemeId::MlDsa44);
        stored_identity_shared(SchemeId::MlDsa44, &other).unwrap();
    }
    let again = stored_identity_shared(SchemeId::MlDsa44, &key).unwrap();
    assert!(!std::sync::Arc::ptr_eq(&first, &again));
    assert_eq!(first, again);
}
